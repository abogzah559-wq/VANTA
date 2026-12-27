//! From what is captured to what the encoder takes, on the graphics card.
//!
//! An ordinary picture that keeps its size goes through the video processor
//! alone: one pass, from where it lies into the encoder's own texture. One
//! that changes its size is made smaller first, and an HDR screen's light is
//! turned into an ordinary picture's or an HDR video's. Where there is no
//! video processor (Windows' own renderer, on a PC without a graphics card
//! it can use) an ordinary video is drawn as an HDR one is.

use super::blit::Blit;
use super::shade::{target, Canvas, From, Pass, Shades, Shares};
use super::{fail, texture};
use crate::light::Light;
use crate::source::Area;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// How many of the encoder's textures there are, used in turn: it may still
/// hold the last few.
pub const POOL: usize = 8;

/// More textures than Windows keeps ready: past this the views are of
/// pictures that will not come back.
pub const VIEWS: usize = 8;

/// A texture of the encoder's that is drawn, by its two halves.
struct Halves {
    texture: ID3D11Texture2D,
    luma: ID3D11RenderTargetView,
    chroma: ID3D11RenderTargetView,
    /// Where the picture was drawn last: round it is black.
    drawn: Option<Area>,
}

enum Out {
    /// Eight bits, BT.709.
    Plain(Box<Blit>),
    /// The same drawn; `deep`: ten bits, HDR10.
    Drawn {
        pool: Vec<Halves>,
        next: usize,
        deep: bool,
    },
    /// Nothing is encoded.
    None,
}

pub struct Converter {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    size: (u32, u32),
    out: Out,
    shades: Option<Shades>,
    /// The views of the textures pictures came in, which Windows uses in
    /// turn: by the texture, which each view keeps alive.
    views: Vec<(usize, ID3D11ShaderResourceView)>,
    /// The picture in its new light, then narrower, then lower.
    lit: Option<Canvas>,
    narrow: Option<Canvas>,
    small: Option<Canvas>,
    across: Option<Shares>,
    down: Option<Shares>,
}

/// Whether what Windows handed over is light, not an ordinary picture.
pub fn is_light(picture: &ID3D11Texture2D) -> bool {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a live texture, a valid out pointer.
    unsafe { picture.GetDesc(&mut desc) };
    desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT
}

/// The kind of picture this is.
fn format_of(picture: &ID3D11Texture2D) -> DXGI_FORMAT {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a live texture, a valid out pointer.
    unsafe { picture.GetDesc(&mut desc) };
    desc.Format
}

/// The canvas there is if it has the size and is of this kind, else a new
/// one: an HDR video's is no place for a screenshot.
fn canvas<'a>(
    slot: &'a mut Option<Canvas>,
    device: &ID3D11Device,
    size: (u32, u32),
    format: DXGI_FORMAT,
) -> Result<&'a Canvas> {
    if slot
        .as_ref()
        .is_none_or(|c| (c.size, c.format) != (size, format))
    {
        *slot = None;
    }
    match slot {
        Some(c) => Ok(c),
        None => Ok(slot.insert(Canvas::new(device, size, format)?)),
    }
}

fn shares<'a>(
    slot: &'a mut Option<Shares>,
    device: &ID3D11Device,
    from: u32,
    to: u32,
) -> Result<&'a Shares> {
    if slot.as_ref().is_none_or(|s| (s.from, s.to) != (from, to)) {
        *slot = None;
    }
    match slot {
        Some(s) => Ok(s),
        None => Ok(slot.insert(Shares::new(device, from, to)?)),
    }
}

/// Black, by its two halves: in a ten bit video, at the top of sixteen
/// bits, and in one of eight.
const BLACK_TEN: [[f32; 4]; 2] = [[64.0 * 64.0 / 65535.0; 4], [512.0 * 64.0 / 65535.0; 4]];
const BLACK_EIGHT: [[f32; 4]; 2] = [[16.0 / 255.0; 4], [128.0 / 255.0; 4]];

/// The encoder's textures, to be drawn into.
fn drawn(device: &ID3D11Device, size: (u32, u32), deep: bool) -> Result<Out> {
    let (whole, luma, chroma) = if deep {
        (
            DXGI_FORMAT_P010,
            DXGI_FORMAT_R16_UNORM,
            DXGI_FORMAT_R16G16_UNORM,
        )
    } else {
        (
            DXGI_FORMAT_NV12,
            DXGI_FORMAT_R8_UNORM,
            DXGI_FORMAT_R8G8_UNORM,
        )
    };
    let one = || -> Result<Halves> {
        let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
        let texture = texture(device, size.0, size.1, whole, bind)?;
        Ok(Halves {
            luma: target(device, &texture, luma)?,
            chroma: target(device, &texture, chroma)?,
            texture,
            drawn: None,
        })
    };
    Ok(Out::Drawn {
        pool: (0..POOL).map(|_| one()).collect::<Result<_>>()?,
        next: 0,
        deep,
    })
}

impl Converter {
    /// For a video of this size; `deep`: an HDR one.
    pub fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        size: (u32, u32),
        fps: u32,
        deep: bool,
    ) -> Result<Self> {
        let out = if deep {
            drawn(device, size, true)?
        } else {
            match Blit::new(device, ctx, size, fps) {
                Ok(blit) => Out::Plain(Box::new(blit)),
                Err(_) => drawn(device, size, false)?,
            }
        };
        Ok(Self {
            size,
            out,
            ..Self::for_no_video(device, ctx)
        })
    }

    /// For [`Self::plain`] alone.
    pub fn for_no_video(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Self {
        Self {
            device: device.clone(),
            ctx: ctx.clone(),
            size: (0, 0),
            out: Out::None,
            shades: None,
            views: Vec::new(),
            lit: None,
            narrow: None,
            small: None,
            across: None,
            down: None,
        }
    }

    fn view(&mut self, picture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        let key = picture.as_raw() as usize;
        if let Some((_, v)) = self.views.iter().find(|(k, _)| *k == key) {
            return Ok(v.clone());
        }
        let mut v = None;
        // SAFETY: a texture of this device, a valid out pointer.
        unsafe {
            self.device
                .CreateShaderResourceView(picture, None, Some(&mut v))?;
        }
        let v = v.ok_or_else(|| fail("no view"))?;
        if self.views.len() >= VIEWS {
            self.views.clear();
        }
        self.views.push((key, v.clone()));
        Ok(v)
    }

    /// A part of a picture as an ordinary one: itself, but for the light of
    /// an HDR screen.
    pub fn plain(
        &mut self,
        picture: &ID3D11Texture2D,
        area: Area,
        light: &Light,
    ) -> Result<(ID3D11Texture2D, Area)> {
        let format = format_of(picture);
        if format == DXGI_FORMAT_B8G8R8A8_UNORM {
            return Ok((picture.clone(), area));
        }
        let view = self.view(picture)?;
        if format != DXGI_FORMAT_R16G16B16A16_FLOAT {
            // A game's own order of colours, or ten bits.
            let bgra = DXGI_FORMAT_B8G8R8A8_UNORM;
            let c = self.sized(&view, area, (area.w, area.h), bgra)?;
            return Ok((c.texture.clone(), Area::whole(c.size.0, c.size.1)));
        }
        let c = self.lit(Pass::Plain, &view, area, false, light)?;
        let whole = Area::whole(c.size.0, c.size.1);
        Ok((c.texture.clone(), whole))
    }

    /// The part in another light.
    fn lit(
        &mut self,
        pass: Pass,
        view: &ID3D11ShaderResourceView,
        area: Area,
        coded: bool,
        light: &Light,
    ) -> Result<&Canvas> {
        let format = match pass {
            Pass::Deep => DXGI_FORMAT_R10G10B10A2_UNORM,
            _ => DXGI_FORMAT_B8G8R8A8_UNORM,
        };
        let shades = match &mut self.shades {
            Some(s) => s,
            none => none.insert(Shades::new(&self.device, &self.ctx)?),
        };
        shades.lit(light);
        let c = canvas(&mut self.lit, &self.device, (area.w, area.h), format)?;
        shades.onto(pass, From { view, area, coded }, None, c)?;
        Ok(c)
    }

    /// The part at another size.
    fn sized(
        &mut self,
        view: &ID3D11ShaderResourceView,
        area: Area,
        to: (u32, u32),
        format: DXGI_FORMAT,
    ) -> Result<&Canvas> {
        let shades = match &mut self.shades {
            Some(s) => s,
            none => none.insert(Shades::new(&self.device, &self.ctx)?),
        };
        let from = From {
            view,
            area,
            coded: true,
        };
        // Between the two, more than eight bits and past both ends.
        let middle = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let narrow = canvas(&mut self.narrow, &self.device, (to.0, area.h), middle)?;
        let across = shares(&mut self.across, &self.device, area.w, to.0)?;
        shades.onto(Pass::Across, from, Some(across), narrow)?;
        let from = From {
            view: &narrow.view,
            area: Area::whole(to.0, area.h),
            coded: true,
        };
        let small = canvas(&mut self.small, &self.device, to, format)?;
        let down = shares(&mut self.down, &self.device, area.h, to.1)?;
        shades.onto(Pass::Down, from, Some(down), small)?;
        Ok(small)
    }

    /// Draws `from` of the picture into the next of the encoder's textures,
    /// at `to`.
    pub fn convert(
        &mut self,
        picture: &ID3D11Texture2D,
        from: Area,
        to: Area,
        light: &Light,
    ) -> Result<ID3D11Texture2D> {
        let light_in = is_light(picture);
        let deep = matches!(self.out, Out::Drawn { deep: true, .. });
        // What the video processor does not take is made BGRA on the way.
        let known = match &mut self.out {
            Out::Plain(blit) if !light_in => blit.takes(format_of(picture)),
            _ => true,
        };
        let same = (from.w, from.h) == (to.w, to.h) && known;
        if same && !light_in {
            if let Out::Plain(blit) = &mut self.out {
                return blit.convert(picture, from, to);
            }
        }
        let mut view = self.view(picture)?;
        let mut texture = picture.clone();
        let mut area = from;
        if light_in || deep {
            let pass = if deep { Pass::Deep } else { Pass::Plain };
            let c = self.lit(pass, &view, area, !light_in, light)?;
            (view, texture) = (c.view.clone(), c.texture.clone());
            area = Area::whole(area.w, area.h);
        }
        if !same {
            let format = if deep {
                DXGI_FORMAT_R10G10B10A2_UNORM
            } else {
                DXGI_FORMAT_B8G8R8A8_UNORM
            };
            let c = self.sized(&view, area, (to.w, to.h), format)?;
            (view, texture) = (c.view.clone(), c.texture.clone());
            area = Area::whole(to.w, to.h);
        }
        match &mut self.out {
            Out::Plain(blit) => blit.convert(&texture, area, to),
            Out::Drawn { pool, next, deep } => {
                let shades = match &mut self.shades {
                    Some(s) => s,
                    none => none.insert(Shades::new(&self.device, &self.ctx)?),
                };
                let (black, luma, chroma) = if *deep {
                    (BLACK_TEN, Pass::Luma, Pass::Chroma)
                } else {
                    (BLACK_EIGHT, Pass::LumaEight, Pass::ChromaEight)
                };
                let i = *next;
                *next = (i + 1) % pool.len();
                let halves = &mut pool[i];
                if halves.drawn != Some(to) {
                    shades.clear(&halves.luma, black[0]);
                    shades.clear(&halves.chroma, black[1]);
                    halves.drawn = Some(to);
                }
                let from = From {
                    view: &view,
                    area,
                    coded: true,
                };
                shades.draw(luma, from, None, &halves.luma, to)?;
                let half = Area {
                    x: to.x / 2,
                    y: to.y / 2,
                    w: to.w / 2,
                    h: to.h / 2,
                };
                shades.draw(chroma, from, None, &halves.chroma, half)?;
                Ok(halves.texture.clone())
            }
            Out::None => Err(fail("no video")),
        }
    }

    /// The size of the video.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Lets go of the textures pictures came in, and of what was made for
    /// their size: nothing comes for a while, or what is captured changed.
    pub fn forget(&mut self) {
        self.views.clear();
        self.lit = None;
        self.narrow = None;
        self.small = None;
        self.across = None;
        self.down = None;
        if let Out::Plain(blit) = &mut self.out {
            blit.forget();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{on_the_processor, read_back, rows_of};
    use super::*;
    use crate::light::{luma_chroma, nits, pq};
    use crate::resize::Taps;

    /// The processor's renderer, and the graphics card's if there is one:
    /// drivers differ.
    fn devices() -> Vec<(ID3D11Device, ID3D11DeviceContext)> {
        let card = super::super::screens::named("").and_then(|s| s.device());
        std::iter::once(on_the_processor()).chain(card).collect()
    }

    fn filled<T>(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        (w, h): (u32, u32),
        format: DXGI_FORMAT,
        px: &[[T; 4]],
    ) -> ID3D11Texture2D {
        assert_eq!(px.len(), (w * h) as usize);
        let bind = D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0;
        let t = texture(device, w, h, format, bind as u32).unwrap();
        let row = w * size_of::<[T; 4]>() as u32;
        // SAFETY: the pixels are exactly the texture's.
        unsafe { ctx.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), row, 0) };
        t
    }

    /// A number as sixteen bits write it (enough for what is used here).
    fn half(v: f64) -> u16 {
        let sign = if v < 0.0 { 0x8000 } else { 0 };
        let v = v.abs();
        if v < 6.2e-5 {
            return sign | (v * 16_777_216.0).round() as u16;
        }
        let e = v.log2().floor();
        let bits = ((v / e.exp2() - 1.0) * 1024.0).round() as i32 + ((e as i32 + 15) << 10);
        sign | bits as u16
    }

    #[test]
    fn a_smaller_picture_is_what_the_numbers_say_it_is() {
        for (d, c) in devices() {
            // Fine stripes, an edge and a slope, in a part of a texture.
            let (w, h) = (90u32, 60u32);
            let value = |x: i64, y: i64| -> u8 {
                if y < 30 {
                    if x % 2 == 0 {
                        220
                    } else {
                        20
                    }
                } else if x < 45 {
                    (x * 4 + y) as u8
                } else {
                    250
                }
            };
            let (tw, th) = (w + 14, h + 9);
            let mut px = vec![[255u8, 0, 255, 255]; (tw * th) as usize];
            for y in 0..h {
                for x in 0..w {
                    let v = value(x.into(), y.into());
                    px[((y + 5) * tw + x + 7) as usize] = [v, 255 - v, v / 2, 255];
                }
            }
            let t = filled(&d, &c, (tw, th), DXGI_FORMAT_B8G8R8A8_UNORM, &px);
            let mut conv = Converter::new(&d, &c, (32, 32), 60, true);
            let Ok(conv) = &mut conv else {
                eprintln!("this renderer has no ten bit video: the rest is tried");
                continue;
            };
            for to in [(60u32, 40u32), (36, 20), (150, 100)] {
                let view = conv.view(&t).unwrap();
                let area = Area::new(7, 5, w, h);
                let small = conv
                    .sized(&view, area, to, DXGI_FORMAT_B8G8R8A8_UNORM)
                    .unwrap();
                let got = read_back(&d, &c, &small.texture, Area::whole(to.0, to.1))
                    .unwrap()
                    .2;
                // The same by the processor.
                let (across, down) = (Taps::new(w, to.0), Taps::new(h, to.1));
                let rows: Vec<Vec<f32>> = (0..h)
                    .map(|y| {
                        let line: Vec<f32> = (0..w)
                            .map(|x| f32::from(value(x.into(), y.into())))
                            .collect();
                        across.apply(&line)
                    })
                    .collect();
                for x in 0..to.0 as usize {
                    let line: Vec<f32> = rows.iter().map(|r| r[x]).collect();
                    for (y, v) in down.apply(&line).into_iter().enumerate() {
                        let px = got[(y * to.0 as usize + x) * 4];
                        assert!(
                            (f32::from(px) - v.clamp(0.0, 255.0)).abs() <= 1.01,
                            "{to:?} {x}, {y}: {px}, not {v}"
                        );
                    }
                }
            }
        }
    }

    /// A game's own pictures (`05` C7) come in its order of colours, or with
    /// ten bits each.
    #[test]
    fn a_picture_is_the_same_whatever_order_its_colours_are_in() {
        let (w, h) = (64u32, 32u32);
        let colour = |x: u32, y: u32| [(x * 4) as u8, (y * 8) as u8, 255 - (x * 4) as u8];
        let all = || (0..h).flat_map(move |y| (0..w).map(move |x| colour(x, y)));
        for (d, c) in devices() {
            let bgra: Vec<[u8; 4]> = all().map(|[r, g, b]| [b, g, r, 255]).collect();
            let rgba: Vec<[u8; 4]> = all().map(|[r, g, b]| [r, g, b, 255]).collect();
            let ten = |v: u8| (f64::from(v) / 255.0 * 1023.0).round() as u32;
            let tens: Vec<[u8; 4]> = all()
                .map(|[r, g, b]| (ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30).to_le_bytes())
                .collect();
            let size = (w, h);
            let known = filled(&d, &c, size, DXGI_FORMAT_B8G8R8A8_UNORM, &bgra);
            let others = [
                filled(&d, &c, size, DXGI_FORMAT_R8G8B8A8_UNORM, &rgba),
                filled(&d, &c, size, DXGI_FORMAT_R10G10B10A2_UNORM, &tens),
            ];
            let near = |a: &[u8], b: &[u8]| {
                assert_eq!(a.len(), b.len());
                let far = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 2);
                assert_eq!(far.count(), 0);
            };
            // A screenshot.
            let whole = Area::whole(w, h);
            let mut conv = Converter::for_no_video(&d, &c);
            for other in &others {
                let (t, area) = conv.plain(other, whole, &Light::PLAIN).unwrap();
                near(&read_back(&d, &c, &t, area).unwrap().2, bgra.as_flattened());
            }
            // A video, of the same size and of another.
            for out in [(w, h), (48, 24)] {
                let Ok(mut conv) = Converter::new(&d, &c, out, 60, false) else {
                    continue;
                };
                let to = Area::whole(out.0, out.1);
                let mut luma = |t: &ID3D11Texture2D| {
                    let made = conv.convert(t, whole, to, &Light::PLAIN).unwrap();
                    rows_of(&d, &c, &made, to, (DXGI_FORMAT_NV12, 1)).unwrap()
                };
                let right = luma(&known);
                assert!(right.iter().any(|y| *y > 150) && right.iter().any(|y| *y < 80));
                for other in &others {
                    near(&luma(other), &right);
                }
            }
        }
    }

    #[test]
    fn an_hdr_screens_light_becomes_what_the_arithmetic_says() {
        // Greys from black over white to the brightest, colours, one that
        // no ordinary screen has, and more than there is.
        let mut colours: Vec<[f64; 3]> = [0.0, 0.01, 0.2, 1.0, 2.5, 3.0, 6.0, 12.5, 30.0]
            .iter()
            .map(|v| [*v; 3])
            .collect();
        colours.extend([
            [2.5, 0.0, 0.0],
            [0.0, 2.5, 0.0],
            [0.0, 0.3, 8.0],
            [-0.3, 1.2, -0.05],
            [9.0, 4.0, 0.5],
        ]);
        let light = Light::hdr(200.0, 1000.0);
        let n = colours.len() as u32;
        let px: Vec<[u16; 4]> = (0..4)
            .flat_map(|_| colours.iter())
            .map(|c| [half(c[0]), half(c[1]), half(c[2]), half(1.0)])
            .collect();
        for (d, c) in devices() {
            let t = filled(&d, &c, (n, 4), DXGI_FORMAT_R16G16B16A16_FLOAT, &px);
            let mut conv = Converter::new(&d, &c, (32, 32), 60, false)
                .or_else(|_| Converter::new(&d, &c, (32, 32), 60, true));
            let Ok(conv) = &mut conv else {
                eprintln!("this renderer has no video at all");
                continue;
            };
            let area = Area::whole(n, 4);
            let (plain, whole) = conv.plain(&t, area, &light).unwrap();
            assert_eq!(whole, area);
            let got = read_back(&d, &c, &plain, area).unwrap().2;
            for (i, colour) in colours.iter().enumerate() {
                let right = light.plain(*colour).map(|v| v * 255.0);
                let px = [got[i * 4 + 2], got[i * 4 + 1], got[i * 4]];
                for (a, b) in px.iter().zip(right) {
                    assert!(
                        (f64::from(*a) - b).abs() < 1.6,
                        "{colour:?}: {px:?} {right:?}"
                    );
                }
            }
            // An ordinary picture is left alone.
            let grey = filled(
                &d,
                &c,
                (n, 4),
                DXGI_FORMAT_B8G8R8A8_UNORM,
                &vec![[9u8; 4]; px.len()],
            );
            let (same, _) = conv.plain(&grey, area, &light).unwrap();
            assert_eq!(same.as_raw(), grey.as_raw());
        }
    }

    /// The rows of an encoder's picture, `each` bytes a pixel: the luma's,
    /// then the chroma's.
    fn halves(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        t: &ID3D11Texture2D,
        (w, h): (u32, u32),
        (format, each): (DXGI_FORMAT, usize),
    ) -> Vec<Vec<u8>> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        // SAFETY: a staging copy of the same size and format, read while it
        // is mapped.
        unsafe {
            let mut s = None;
            d.CreateTexture2D(&desc, None, Some(&mut s)).unwrap();
            let s = s.unwrap();
            c.CopyResource(&s, t);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            let rows = (0..h * 3 / 2)
                .map(|y| {
                    let row = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                    std::slice::from_raw_parts(row, w as usize * each).to_vec()
                })
                .collect();
            c.Unmap(&s, 0);
            rows
        }
    }

    /// The two halves of a ten bit picture as numbers of ten bits.
    fn tens(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        t: &ID3D11Texture2D,
        size: (u32, u32),
    ) -> Vec<Vec<u16>> {
        halves(d, c, t, size, (DXGI_FORMAT_P010, 2))
            .iter()
            .map(|row| {
                let (two, _) = row.as_chunks::<2>();
                two.iter()
                    .map(|v| {
                        let v = u16::from_le_bytes(*v);
                        assert_eq!(v & 63, 0, "ten bits, at the top");
                        v >> 6
                    })
                    .collect()
            })
            .collect()
    }

    /// A PC without a graphics card Windows can use: an ordinary video is
    /// drawn, in the numbers the video processor gives it.
    #[test]
    fn an_ordinary_video_is_made_without_a_video_processor() {
        let mut on_the_card = 0;
        for (d, c) in devices() {
            for by_hand in [true, false] {
                let mut conv = Converter::new(&d, &c, (64, 48), 60, false).unwrap();
                if by_hand {
                    conv.out = drawn(&d, (64, 48), false).unwrap();
                } else if matches!(conv.out, Out::Plain(_)) {
                    on_the_card += 1;
                }
                for (bgr, right) in [
                    ([0u8, 0, 0], [16, 128, 128]),
                    ([255, 255, 255], [235, 128, 128]),
                    ([0, 0, 255], [63, 102, 240]),
                    ([255, 0, 0], [32, 240, 118]),
                    ([90, 160, 40], [127, 109, 78]),
                ] {
                    let px = vec![[bgr[0], bgr[1], bgr[2], 255]; 64 * 32];
                    let t = filled(&d, &c, (64, 32), DXGI_FORMAT_B8G8R8A8_UNORM, &px);
                    // Black above and below; then at half its size.
                    for to in [Area::new(0, 8, 64, 32), Area::new(16, 16, 32, 16)] {
                        let whole = Area::whole(64, 32);
                        let out = conv.convert(&t, whole, to, &Light::PLAIN).unwrap();
                        let rows = halves(&d, &c, &out, (64, 48), (DXGI_FORMAT_NV12, 1));
                        let near = |v: u8, r: i32| {
                            assert!((i32::from(v) - r).abs() <= 2, "{bgr:?}: {v} for {r}");
                        };
                        let (x, y) = (to.x as usize, to.y as usize);
                        let (w, h) = (to.w as usize, to.h as usize);
                        for (x, y) in [(x, y), (x + w - 1, y + h - 1), (x + 9, y + 7)] {
                            near(rows[y][x], right[0]);
                        }
                        for (x, y) in [(x, y / 2), (x + w - 2, (y + h) / 2 - 1)] {
                            near(rows[48 + y][x], right[1]);
                            near(rows[48 + y][x + 1], right[2]);
                        }
                        near(rows[y - 1][x], 16);
                        near(rows[y + h][x + w - 1], 16);
                        near(rows[48 + y / 2 - 1][x], 128);
                    }
                }
            }
        }
        eprintln!("{on_the_card} renderer(s) with a video processor");
    }

    #[test]
    fn an_hdr_video_has_the_light_of_the_screen_in_ten_bits() {
        let light = Light::hdr(200.0, 1000.0);
        let mut tried = 0;
        for (d, c) in devices() {
            let Ok(mut conv) = Converter::new(&d, &c, (64, 48), 60, true) else {
                continue;
            };
            tried += 1;
            for (colour, coded) in [
                ([12.5, 12.5, 12.5], false),
                ([2.5, 2.5, 2.5], false),
                ([0.0, 0.0, 0.0], false),
                ([5.0, 0.5, 0.1], false),
                ([1.0, 1.0, 1.0], true),
            ] {
                let t = if coded {
                    filled(
                        &d,
                        &c,
                        (64, 32),
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        &vec![[255u8; 4]; 64 * 32],
                    )
                } else {
                    let px = vec![[half(colour[0]), half(colour[1]), half(colour[2]), 0]; 64 * 32];
                    filled(&d, &c, (64, 32), DXGI_FORMAT_R16G16B16A16_FLOAT, &px)
                };
                // Black above and below.
                let to = Area::new(0, 8, 64, 32);
                let lit = if coded { Light::PLAIN } else { light };
                let out = conv.convert(&t, Area::whole(64, 32), to, &lit).unwrap();
                let rows = tens(&d, &c, &out, (64, 48));
                let right = luma_chroma(lit.deep(colour)).map(|v| v.round() as i32);
                let near = |v: u16, r: i32| (i32::from(v) - r).abs() <= 2;
                for (y, x) in [(8, 0), (39, 63), (20, 30)] {
                    assert!(
                        near(rows[y][x], right[0]),
                        "{colour:?}: {} {right:?}",
                        rows[y][x]
                    );
                }
                for (y, x) in [(48 + 4, 0), (48 + 19, 31), (48 + 10, 15)] {
                    let (cb, cr) = (rows[y][x * 2], rows[y][x * 2 + 1]);
                    assert!(
                        near(cb, right[1]) && near(cr, right[2]),
                        "{cb} {cr} {right:?}"
                    );
                }
                for (y, x) in [(7, 5), (40, 5), (0, 0), (47, 63)] {
                    assert_eq!(rows[y][x], 64);
                }
                for y in [48, 48 + 3, 48 + 20, 48 + 23] {
                    assert_eq!(rows[y][..2], [512, 512]);
                }
            }
            // White of ordinary windows is where the standards put it.
            assert!((nits(pq(203.0)) - 203.0).abs() < 1e-6);
        }
        eprintln!("{tried} renderer(s) with ten bit video");
    }
}
