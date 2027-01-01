//! Draws what is over a recording ([`crate::over`]) into the encoder's own
//! picture, on the graphics card: only where there is something, so a whole
//! picture never makes another way for it.

use super::hands::Hands;
use super::shade::{compiled, constants, target};
use super::webcam::{Picture, Webcam, Which};
use super::{fail, samples, Bell};
use crate::light::{between, Light, BT2020, BT709};
use crate::over::{self, Corner, Over};
use crate::source::Area;
use std::sync::Arc;
use windows::core::{s, w, Interface, Result, PCWSTR};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows_numerics::Vector2;

const SOURCE: &str = "
Texture2D<float4> picture : register(t0);
SamplerState even : register(s0);
cbuffer What : register(b0) {
    float4 part;            // of the picture, 0 to 1: from where, how far
    float4 wide[3];         // BT.709 to BT.2020
    float2 size;            // in the video, pixels
    float round;            // its corners; of a ring: how large it is
    float seen;
    float line_;            // how thick a ring is
    float white;            // of an HDR video, nits
    float px;               // the video's pixels for one drawn here
    int what;               // 0: a picture, 1: one with holes, 2: a ring
    int chroma; int deep; int2 spare;
};

struct Spot { float4 pos : SV_Position; float2 at : TEXCOORD; };

Spot corner(uint i : SV_VertexID) {
    Spot s;
    s.at = float2(i & 1, i >> 1);
    s.pos = float4(s.at.x * 2 - 1, 1 - s.at.y * 2, 0, 1);
    return s;
}

static const float M1 = 2610.0 / 16384.0;
static const float M2 = 2523.0 / 4096.0 * 128.0;
static const float C1 = 3424.0 / 4096.0;
static const float C2 = 2413.0 / 4096.0 * 32.0;
static const float C3 = 2392.0 / 4096.0 * 32.0;

float3 pq(float3 nits) {
    float3 y = pow(saturate(nits / 10000.0), M1);
    return pow((C1 + C2 * y) / (1 + C3 * y), M2);
}

// How much of a pixel is inside of an edge that is this far away.
float inside(float off) { return saturate(0.5 - off / px); }

float4 colour(float2 at) {
    float2 p = (at - 0.5) * size;
    if (what == 2) {
        // White with a dark edge: seen on anything.
        float off = abs(length(p) - round) - line_ / 2;
        float light = inside(off), dark = inside(off - line_ / 2) * 0.5;
        float a = light + dark * (1 - light);
        return float4((light / max(a, 0.001)).xxx, a);
    }
    float4 c = picture.Sample(even, part.xy + part.zw * at);
    if (what == 1)
        return float4(c.rgb / max(c.a, 0.001), c.a);
    float2 d = abs(p) - size / 2 + round;
    float off = length(max(d, 0)) + min(max(d.x, d.y), 0) - round;
    return float4(c.rgb, inside(off));
}

float4 draw(Spot s) : SV_Target {
    float4 c = colour(s.at);
    float3 rgb = c.rgb;
    float3 share = float3(0.2126, 0.7152, 0.0722);
    float2 far = float2(1.8556, 1.5748);
    if (deep) {
        rgb = rgb <= 0.04045 ? rgb / 12.92 : pow(abs(rgb + 0.055) / 1.055, 2.4);
        rgb *= white;
        rgb = pq(float3(dot(wide[0].xyz, rgb), dot(wide[1].xyz, rgb), dot(wide[2].xyz, rgb)));
        share = float3(0.2627, 0.6780, 0.0593);
        far = float2(1.8814, 1.4746);
    }
    float y = dot(rgb, share);
    // Studio range, in eight bits or at the top of sixteen.
    float2 code = chroma ? 128 + 224 * (rgb.br - y) / far : (16 + 219 * y).xx;
    code = deep ? code * 256 / 65535 : code / 255;
    return float4(code, 0, c.a * seen);
}
";

/// `What` in the programs.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct What {
    part: [f32; 4],
    wide: [[f32; 4]; 3],
    size: [f32; 2],
    round: f32,
    seen: f32,
    line: f32,
    white: f32,
    px: f32,
    what: i32,
    chroma: i32,
    deep: i32,
    spare: [i32; 2],
}

const PICTURE: i32 = 0;
const HOLES: i32 = 1;
const RING: i32 = 2;

/// Where something is drawn, the video's pixels.
type Place = (f32, f32, f32, f32);

fn place(a: Area) -> Place {
    (a.x as f32, a.y as f32, a.w as f32, a.h as f32)
}

/// The two halves of an encoder's picture; the first of the three is the
/// picture they are of, which they keep alive.
struct Planes(usize, ID3D11RenderTargetView, ID3D11RenderTargetView);

/// Draws with a mixture of what is there and what comes.
struct Brush {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    corner: ID3D11VertexShader,
    draw: ID3D11PixelShader,
    what: ID3D11Buffer,
    even: ID3D11SamplerState,
    mix: ID3D11BlendState,
    planes: Vec<Planes>,
}

impl Brush {
    fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self> {
        let (mut corner, mut draw, mut even, mut mix) = (None, None, None, None);
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_SRC_ALPHA,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_ONE,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        // SAFETY: compiled code, valid descriptions and out pointers.
        unsafe {
            let code = compiled(SOURCE, s!("corner"), s!("vs_5_0"))?;
            device.CreateVertexShader(&code, None, Some(&mut corner))?;
            let code = compiled(SOURCE, s!("draw"), s!("ps_5_0"))?;
            device.CreatePixelShader(&code, None, Some(&mut draw))?;
            device.CreateSamplerState(&sampler, Some(&mut even))?;
            device.CreateBlendState(&blend, Some(&mut mix))?;
        }
        let none = || fail("no shader");
        Ok(Self {
            device: device.clone(),
            ctx: ctx.clone(),
            corner: corner.ok_or_else(none)?,
            draw: draw.ok_or_else(none)?,
            what: constants(device, size_of::<What>())?,
            even: even.ok_or_else(none)?,
            mix: mix.ok_or_else(none)?,
            planes: Vec::new(),
        })
    }

    fn planes(&mut self, onto: &ID3D11Texture2D, deep: bool) -> Result<usize> {
        let key = onto.as_raw() as usize;
        if let Some(i) = self.planes.iter().position(|p| p.0 == key) {
            return Ok(i);
        }
        let (luma, chroma) = if deep {
            (DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM)
        } else {
            (DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM)
        };
        let (luma, chroma) = (
            target(&self.device, onto, luma)?,
            target(&self.device, onto, chroma)?,
        );
        // More than the encoder's textures are never in use.
        if self.planes.len() >= super::convert::POOL {
            self.planes.clear();
        }
        self.planes.push(Planes(key, luma, chroma));
        Ok(self.planes.len() - 1)
    }

    /// Draws `what` at `to` into both halves of a picture.
    fn draw(
        &mut self,
        onto: &ID3D11Texture2D,
        picture: Option<&ID3D11ShaderResourceView>,
        to: Place,
        what: What,
    ) -> Result<()> {
        let i = self.planes(onto, what.deep != 0)?;
        let Planes(_, luma, chroma) = &self.planes[i];
        let c = &self.ctx;
        // SAFETY: resources of one device; what is bound is unbound before
        // the picture goes to the encoder.
        unsafe {
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.corner, None);
            c.PSSetShader(&self.draw, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.what.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.even.clone())]));
            c.PSSetShaderResources(0, Some(&[picture.cloned()]));
            c.OMSetBlendState(&self.mix, None, u32::MAX);
            for (half, plane) in [(1.0, luma), (2.0, chroma)] {
                let what = What {
                    size: [to.2, to.3],
                    px: half,
                    chroma: (half > 1.0).into(),
                    ..what
                };
                c.UpdateSubresource(&self.what, 0, None, (&raw const what).cast(), 0, 0);
                c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: to.0 / half,
                    TopLeftY: to.1 / half,
                    Width: to.2 / half,
                    Height: to.3 / half,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                c.OMSetRenderTargets(Some(&[Some(plane.clone())]), None);
                c.Draw(4, 0);
            }
            c.OMSetRenderTargets(Some(&[None]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}

/// The webcam's picture where it is drawn from: with smaller ones of it, so
/// that a large one is not coarse in its corner.
struct Seen {
    size: (u32, u32),
    format: DXGI_FORMAT,
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

impl Seen {
    fn new(device: &ID3D11Device, size: (u32, u32), format: DXGI_FORMAT) -> Result<Self> {
        let bind = D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 0,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
        };
        let (mut texture, mut view) = (None, None);
        // SAFETY: a valid description and out pointers.
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.ok_or_else(|| fail("no texture"))?;
            device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            Ok(Self {
                size,
                format,
                texture,
                view: view.ok_or_else(|| fail("no view"))?,
            })
        }
    }

    /// Takes a picture that came.
    fn take(
        slot: &mut Option<Self>,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        picture: &Picture,
    ) -> Result<()> {
        let (w, h) = picture.size;
        let card = samples::on_card(&picture.sample)?;
        let mut format = DXGI_FORMAT_B8G8R8A8_UNORM;
        if let Some((from, _)) = &card {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: a live texture, a valid out pointer.
            unsafe { from.GetDesc(&mut desc) };
            format = desc.Format;
        }
        if slot
            .as_ref()
            .is_none_or(|s| (s.size, s.format) != (picture.size, format))
        {
            *slot = Some(Self::new(device, picture.size, format)?);
        }
        let Some(own) = slot else {
            return Ok(());
        };
        // SAFETY: textures of one device, and a box in both; as many bytes
        // as the picture has.
        unsafe {
            let all = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: w,
                bottom: h,
                back: 1,
            };
            if let Some((from, i)) = card {
                ctx.CopySubresourceRegion(&own.texture, 0, 0, 0, 0, &from, i, Some(&all));
            } else {
                let long = (w as usize * 4, h as usize);
                let px = samples::lines(&picture.sample, picture.pitch, long, |y| y)?;
                ctx.UpdateSubresource(&own.texture, 0, Some(&all), px.as_ptr().cast(), w * 4, 0);
            }
            ctx.GenerateMips(&own.view);
        }
        Ok(())
    }
}

/// The caps of the keys, against a video 1080 lines high.
const CAP: f32 = 44.0;
const SIDES: f32 = 14.0;
const ROUND: f32 = 10.0;
const LETTERS: f32 = 20.0;
/// Between keys held together, and between one and the next.
const CLOSE: f32 = 6.0;
const APART: f32 = 20.0;
/// How far from the picture's lower edge they are.
const UP: f32 = 56.0;

/// A line of key caps, drawn once for each key pressed.
struct Caps {
    d2d: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    dark: ID2D1SolidColorBrush,
    edge: ID2D1SolidColorBrush,
    white: ID2D1SolidColorBrush,
    drawn: Option<Drawn>,
}

struct Drawn {
    count: u64,
    /// The room there was, and how large it was drawn.
    room: (f32, f32),
    size: (f32, f32),
    view: ID3D11ShaderResourceView,
}

impl Caps {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let grey = |v: f32, a: f32| D2D1_COLOR_F {
            r: v,
            g: v,
            b: v,
            a,
        };
        // SAFETY: Direct2D and DirectWrite objects made here.
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let own = factory.CreateDevice(&device.cast::<IDXGIDevice>()?)?;
            let d2d = own.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self {
                dark: d2d.CreateSolidColorBrush(&grey(0.09, 0.88), None)?,
                edge: d2d.CreateSolidColorBrush(&grey(1.0, 0.2), None)?,
                white: d2d.CreateSolidColorBrush(&grey(1.0, 1.0), None)?,
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                d2d,
                drawn: None,
            })
        }
    }

    /// The keys as a picture no wider than `room`, all `scale` as large:
    /// the ones before go where they are too many. `count` says which.
    fn picture(
        &mut self,
        device: &ID3D11Device,
        keys: &[Vec<String>],
        (count, room, scale): (u64, f32, f32),
    ) -> Result<Option<&Drawn>> {
        let same = |d: &Drawn| (d.count, d.room) == (count, (room, scale));
        if !self.drawn.as_ref().is_some_and(same) {
            self.drawn = self.draw(device, keys, (count, room, scale))?;
        }
        Ok(self.drawn.as_ref())
    }

    fn draw(
        &self,
        device: &ID3D11Device,
        keys: &[Vec<String>],
        (count, room, scale): (u64, f32, f32),
    ) -> Result<Option<Drawn>> {
        let cap = (CAP * scale).round();
        // SAFETY: objects of one device; the text outlives the calls.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                LETTERS * scale,
                PCWSTR(w!("en-US").0),
            )?;
            format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let text = |word: &str| -> Result<(IDWriteTextLayout, f32)> {
                let word: Vec<u16> = word.encode_utf16().collect();
                let own = self.dwrite.CreateTextLayout(&word, &format, 0.0, cap)?;
                let mut long = DWRITE_TEXT_METRICS::default();
                own.GetMetrics(&mut long)?;
                let wide = (long.width + 2.0 * SIDES * scale).max(cap).round();
                own.SetMaxWidth(wide)?;
                Ok((own, wide))
            };
            // From the last one back, as many as there is room for.
            let mut all: Vec<Vec<(IDWriteTextLayout, f32)>> = Vec::new();
            let mut wide = 0.0;
            for one in keys.iter().rev() {
                let caps = one.iter().map(|k| text(k)).collect::<Result<Vec<_>>>()?;
                let own: f32 = caps.iter().map(|c| c.1).sum();
                let own = own + CLOSE * scale * (caps.len().max(1) - 1) as f32;
                let gap = if all.is_empty() { 0.0 } else { APART * scale };
                if !all.is_empty() && wide + gap + own > room {
                    break;
                }
                wide += gap + own;
                all.insert(0, caps);
            }
            if all.is_empty() {
                return Ok(None);
            }
            // A pixel of room round it.
            let size = (wide.ceil() + 2.0, cap + 2.0);
            let bind = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0;
            let texture = super::texture(
                device,
                size.0 as u32,
                size.1 as u32,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                bind as u32,
            )?;
            let onto = self.d2d.CreateBitmapFromDxgiSurface(
                &texture.cast::<IDXGISurface>()?,
                Some(&D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..Default::default()
                }),
            )?;
            self.d2d.SetTarget(&onto);
            self.d2d.BeginDraw();
            self.d2d.Clear(None);
            let mut x = 1.0;
            for caps in &all {
                for (word, own) in caps {
                    let shape = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x + 0.5,
                            top: 1.5,
                            right: x + own - 0.5,
                            bottom: cap + 0.5,
                        },
                        radiusX: ROUND * scale,
                        radiusY: ROUND * scale,
                    };
                    self.d2d.FillRoundedRectangle(&shape, &self.dark);
                    self.d2d
                        .DrawRoundedRectangle(&shape, &self.edge, scale.max(1.0), None);
                    let at = Vector2 { X: x, Y: 1.0 };
                    self.d2d
                        .DrawTextLayout(at, word, &self.white, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    x += own + CLOSE * scale;
                }
                x += (APART - CLOSE) * scale;
            }
            let done = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None);
            done?;
            let mut view = None;
            device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            Ok(Some(Drawn {
                count,
                room: (room, scale),
                size,
                view: view.ok_or_else(|| fail("no view"))?,
            }))
        }
    }
}

/// Where a video is of: the part of the desktop captured (without one,
/// clicks are nowhere), and where in the video it is.
#[derive(Debug, Clone, Copy)]
pub struct Where {
    pub desktop: Option<Area>,
    pub shown: Area,
}

/// What was drawn last: rings, how often something had been pressed, how
/// much of the keys was seen.
type Look = (usize, u64, u32);

pub struct Drawer {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    ask: Over,
    brush: Brush,
    webcam: Option<Webcam>,
    seen: Option<Seen>,
    hands: Option<Hands>,
    caps: Option<Caps>,
    last: Look,
    /// Why something is not there, until that is told.
    failed: Option<String>,
}

impl Drawer {
    /// Begins with what is asked for. What of it cannot be had is told
    /// ([`Self::failed`]), and the rest is drawn all the same.
    pub fn new(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        bell: &Arc<Bell>,
        ask: &Over,
    ) -> Result<Self> {
        let mut new = Self {
            device: device.clone(),
            ctx: ctx.clone(),
            ask: Over::default(),
            brush: Brush::new(device, ctx)?,
            webcam: None,
            seen: None,
            hands: None,
            caps: None,
            last: Look::default(),
            failed: None,
        };
        new.turn_to(ask, bell);
        Ok(new)
    }

    /// Goes on with this. What stays is not begun anew: a webcam takes a
    /// second to open.
    pub fn turn_to(&mut self, ask: &Over, bell: &Arc<Bell>) {
        let before = std::mem::replace(&mut self.ask, ask.clone());
        let link = |of: &Over| of.webcam.as_ref().map(|w| w.link.clone());
        let new = link(ask);
        if new != link(&before) {
            (self.webcam, self.seen) = (None, None);
            self.webcam = new.map(|l| Webcam::open(Which::Link(l), &self.device, bell));
        }
        if (ask.clicks, ask.keys) != (before.clicks, before.keys) {
            // Nobody follows them from here on, whatever comes of it.
            self.hands = None;
            if ask.clicks || ask.keys {
                match Hands::open(ask.clicks, ask.keys, bell) {
                    Ok(h) => self.hands = Some(h),
                    Err(e) => self.failed = Some(format!("mouse and keys: {e}")),
                }
            }
        }
    }

    /// What cannot be had, and why; told once.
    pub fn failed(&mut self) -> Option<String> {
        let webcam = self.webcam.as_ref().and_then(Webcam::failed);
        let webcam = webcam.map(|why| format!("webcam: {why}"));
        if webcam.is_some() {
            // Its last picture does not stand still in the corner.
            (self.webcam, self.seen) = (None, None);
        }
        webcam.or_else(|| self.failed.take())
    }

    fn look(&self, now: i64) -> Look {
        let Some(hands) = &self.hands else {
            return Look::default();
        };
        let seen = hands.seen();
        let rings = seen
            .clicks
            .iter()
            .filter(|c| over::ring(now - c.0).is_some());
        let keys = seen.keys.seen(now).map_or(0, |s| (s.1 * 1000.0) as u32);
        (rings.count(), seen.count, keys)
    }

    /// Whether it looks otherwise now than when it was drawn last.
    pub fn changed(&self, now: i64) -> bool {
        let look = self.look(now);
        // A ring moves until it is gone.
        let new = self.webcam.as_ref().is_some_and(Webcam::has_new);
        new || look != self.last || look.0 > 0
    }

    /// When it does next, if nothing happens.
    pub fn turns(&self, now: i64) -> Option<i64> {
        self.hands.as_ref()?.seen().keys.turns(now)
    }

    /// Draws all of it into a picture on its way to the encoder; `deep`: an
    /// HDR video's, in this light.
    pub fn draw(
        &mut self,
        onto: &ID3D11Texture2D,
        deep: Option<&Light>,
        at: Where,
        now: i64,
    ) -> Result<()> {
        self.last = self.look(now);
        let wide = between(&BT709, &BT2020);
        let plain = What {
            part: [0.0, 0.0, 1.0, 1.0],
            wide: wide.map(|r| [r[0] as f32, r[1] as f32, r[2] as f32, 0.0]),
            seen: 1.0,
            white: deep.map_or(0.0, |l| l.white as f32),
            deep: deep.is_some().into(),
            ..What::default()
        };
        let mut beside = 0.0;
        if let (Some(cam), Some(ask)) = (&self.webcam, &self.ask.webcam) {
            if let Some(picture) = cam.take() {
                Seen::take(&mut self.seen, &self.device, &self.ctx, &picture)?;
            }
            if let Some(seen) = &self.seen {
                let (to, part, round) = over::webcam(ask, seen.size, at.shown);
                let (w, h) = (seen.size.0 as f32, seen.size.1 as f32);
                let (x, y, pw, ph) = place(part);
                let (from, far) = if ask.mirror { (x + pw, -pw) } else { (x, pw) };
                let what = What {
                    part: [from / w, y / h, far / w, ph / h],
                    round: round as f32,
                    what: PICTURE,
                    ..plain
                };
                self.brush.draw(onto, Some(&seen.view), place(to), what)?;
                if matches!(ask.corner, Corner::BottomLeft | Corner::BottomRight) {
                    beside = to.w as f32 + 48.0 * over::scale(at.shown) as f32;
                }
            }
        }
        let Some(hands) = &self.hands else {
            return Ok(());
        };
        let scale = over::scale(at.shown) as f32;
        let (clicks, keys, count) = {
            let seen = hands.seen();
            let keys = seen.keys.seen(now).map(|(k, much)| (k.to_vec(), much));
            (seen.clicks.clone(), keys, seen.count)
        };
        for (when, x, y) in clicks {
            let (Some((radius, much)), Some(d)) = (over::ring(now - when), at.desktop) else {
                continue;
            };
            let (x, y) = (x - d.x, y - d.y);
            if !(0..d.w as i32).contains(&x) || !(0..d.h as i32).contains(&y) {
                continue;
            }
            let (x, y) = (
                at.shown.x as f32 + (x as f32 + 0.5) * at.shown.w as f32 / d.w as f32,
                at.shown.y as f32 + (y as f32 + 0.5) * at.shown.h as f32 / d.h as f32,
            );
            let (radius, line) = (radius as f32 * scale, 4.0 * scale);
            let half = radius + 2.0 * line;
            let what = What {
                round: radius,
                line,
                seen: much as f32,
                what: RING,
                ..plain
            };
            let to = (x - half, y - half, 2.0 * half, 2.0 * half);
            self.brush.draw(onto, None, to, what)?;
        }
        if let Some((keys, much)) = keys {
            let caps = match &mut self.caps {
                Some(c) => c,
                none => none.insert(Caps::new(&self.device)?),
            };
            let room = (at.shown.w as f32 - 2.0 * beside.max(24.0 * scale)).max(1.0);
            if let Some(drawn) = caps.picture(&self.device, &keys, (count, room, scale))? {
                let (w, h) = drawn.size;
                let (left, low) = (
                    at.shown.x as f32 + (at.shown.w as f32 - w) / 2.0,
                    at.shown.y as f32 + at.shown.h as f32 - UP * scale - h,
                );
                let what = What {
                    seen: much as f32,
                    what: HOLES,
                    ..plain
                };
                // On whole pixels: letters stay sharp.
                let to = (left.round(), low.round(), w, h);
                self.brush.draw(onto, Some(&drawn.view), to, what)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::encoder::tests::start;
    use super::super::hands::Seen as Pressed;
    use super::super::shots::{self, Shot};
    use super::super::trim::tests::{film, Files, SIZE as FILM};
    use super::super::{clock, on_the_processor, screens, texture};
    use super::*;
    use crate::film::Form;
    use crate::light::luma_chroma;
    use crate::over::{Keys, Large, Webcam as Asked};
    use crate::shot::Kind;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::MediaFoundation::*;

    const SIZE: (u32, u32) = (1280, 720);
    const GREY: u8 = 100;
    const NOW: i64 = 1_000_000_000;

    /// The processor's renderer, and the graphics card's if there is one.
    fn devices() -> Vec<(ID3D11Device, ID3D11DeviceContext)> {
        let card = screens::named("").and_then(|s| s.device());
        std::iter::once(on_the_processor()).chain(card).collect()
    }

    /// An encoder's picture, even and grey.
    fn grey(d: &ID3D11Device, c: &ID3D11DeviceContext) -> ID3D11Texture2D {
        let (w, h) = SIZE;
        let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
        let t = texture(d, w, h, DXGI_FORMAT_NV12, bind).unwrap();
        let mut px = vec![GREY; (w * h) as usize];
        px.resize((w * h * 3 / 2) as usize, 128);
        // SAFETY: the pixels are exactly the texture's.
        unsafe { c.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), w, 0) };
        t
    }

    /// The lines of both halves of an encoder's picture.
    struct Lines(Vec<Vec<u8>>);

    impl Lines {
        fn of(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Self {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            // SAFETY: a staging copy of the same size and format, read while
            // it is mapped.
            unsafe {
                t.GetDesc(&mut desc);
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.MiscFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut s = None;
                d.CreateTexture2D(&desc, None, Some(&mut s)).unwrap();
                let s = s.unwrap();
                c.CopyResource(&s, t);
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
                let deep = desc.Format == DXGI_FORMAT_P010;
                let long = desc.Width as usize * if deep { 2 } else { 1 };
                let rows = (0..desc.Height as usize * 3 / 2).map(|y| {
                    let row = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                    std::slice::from_raw_parts(row, long).to_vec()
                });
                let rows = rows.collect();
                c.Unmap(&s, 0);
                Self(rows)
            }
        }

        fn luma(&self, x: usize, y: usize) -> u8 {
            self.0[y][x]
        }

        fn colour(&self, x: usize, y: usize) -> [u8; 3] {
            let row = &self.0[SIZE.1 as usize + y / 2];
            [self.luma(x, y), row[x / 2 * 2], row[x / 2 * 2 + 1]]
        }

        /// Nothing outside of these places is other than it was.
        fn untouched_but(&self, places: &[Area]) {
            for y in 0..SIZE.1 as usize {
                for x in 0..SIZE.0 as usize {
                    let within = |a: &Area| {
                        // The colours of two lines are one.
                        let (x, y) = (x as i32 + 2, y as i32 + 2);
                        (a.x..a.x + a.w as i32 + 4).contains(&x)
                            && (a.y..a.y + a.h as i32 + 4).contains(&y)
                    };
                    if !places.iter().any(within) {
                        assert_eq!(self.colour(x, y), [GREY, 128, 128], "{x} {y}");
                    }
                }
            }
        }
    }

    fn drawer(d: &ID3D11Device, c: &ID3D11DeviceContext) -> Drawer {
        let bell = Arc::new(Bell::new().unwrap());
        Drawer::new(d, c, &bell, &Over::default()).unwrap()
    }

    const ALL: Where = Where {
        desktop: Some(Area {
            x: -100,
            y: 50,
            w: 2560,
            h: 1440,
        }),
        shown: Area {
            x: 0,
            y: 0,
            w: SIZE.0,
            h: SIZE.1,
        },
    };

    #[test]
    fn clicks_and_keys_are_drawn_where_they_belong_and_go() {
        const AGE: i64 = 2_000_000;
        for (d, c) in devices() {
            let mut keys = Keys::default();
            for key in [0x11, 0x43] {
                keys.press(key, true, NOW);
            }
            let mut over = drawer(&d, &c);
            over.hands = Some(Hands::still(Pressed {
                clicks: vec![
                    (NOW - AGE, 900, 650),
                    // On a screen that isn't in the video, and long ago.
                    (NOW, -500, 700),
                    (NOW - 50 * AGE, 100, 700),
                ],
                keys,
                count: 3,
            }));
            assert!(over.changed(NOW));
            assert_eq!(over.turns(NOW), Some(NOW + 15_000_000));
            let t = grey(&d, &c);
            over.draw(&t, None, ALL, NOW).unwrap();
            let got = Lines::of(&d, &c, &t);
            // The desktop's 2560 × 1440 are half as large here.
            let ring = Area::new(500 - 32, 300 - 32, 64, 64);
            let caps = Area::new(560, 640, 160, 50);
            got.untouched_but(&[ring, caps]);
            let across: Vec<u8> = (500..532).map(|x| got.luma(x, 300)).collect();
            let at = |want: fn(&u8) -> bool| across.iter().position(want);
            assert_eq!(across[0], GREY, "its middle is free: {across:?}");
            let light = at(|v| *v > 180).unwrap();
            assert!((20..27).contains(&light), "{across:?}");
            assert!(at(|v| *v < 85).is_some(), "a dark edge: {across:?}");
            let row: Vec<u8> = (560..720).map(|x| got.luma(x, 667)).collect();
            assert!(row.iter().filter(|v| **v < 50).count() > 30, "{row:?}");
            let letters = (652..683).flat_map(|y| (560..720).map(move |x| (x, y)));
            let letters = letters.filter(|(x, y)| got.luma(*x, *y) > 190);
            assert!(letters.count() > 40);

            // And then they are gone.
            let later = NOW + 100_000_000;
            assert!(over.changed(later));
            let t = grey(&d, &c);
            over.draw(&t, None, ALL, later).unwrap();
            Lines::of(&d, &c, &t).untouched_but(&[]);
            assert!(!over.changed(later) && over.turns(later).is_none());
        }
    }

    /// Red on its left, blue on its right, in memory as some webcams give
    /// them.
    fn halves((w, h): (u32, u32)) -> Picture {
        let long = w * h * 4;
        // SAFETY: a buffer of so many bytes, written while it is locked.
        unsafe {
            let buffer = MFCreateMemoryBuffer(long).unwrap();
            let mut at = std::ptr::null_mut();
            buffer.Lock(&mut at, None, None).unwrap();
            for (i, px) in std::slice::from_raw_parts_mut(at, long as usize)
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let left = (i as u32 % w) < w / 2;
                *px = if left {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                };
            }
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(long).unwrap();
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(&buffer).unwrap();
            Picture {
                sample,
                size: (w, h),
                pitch: w as isize * 4,
            }
        }
    }

    #[test]
    fn the_webcam_is_seen_in_its_corner_and_as_in_a_mirror() {
        start();
        let near = |got: [u8; 3], right: [i32; 3]| {
            let all = got.iter().zip(right);
            assert!(
                all.clone().all(|(a, b)| (i32::from(*a) - b).abs() <= 3),
                "{got:?} {right:?}"
            );
        };
        // As BT.709 has them.
        let (red, blue) = ([63, 102, 240], [32, 240, 118]);
        for (d, c) in devices() {
            for (mirror, circle) in [(false, false), (true, false), (false, true)] {
                let mut over = drawer(&d, &c);
                let ask = Asked {
                    corner: Corner::TopLeft,
                    large: Large::Large,
                    mirror,
                    circle,
                    ..Asked::default()
                };
                let (to, ..) = over::webcam(&ask, (320, 180), ALL.shown);
                over.ask.webcam = Some(ask);
                Seen::take(&mut over.seen, &d, &c, &halves((320, 180))).unwrap();
                let t = grey(&d, &c);
                over.webcam = Some(Webcam::open(
                    Which::Link("there is no such one".into()),
                    &d,
                    &Arc::new(Bell::new().unwrap()),
                ));
                over.draw(&t, None, ALL, NOW).unwrap();
                let got = Lines::of(&d, &c, &t);
                got.untouched_but(&[to]);
                let (x, y) = (to.x as usize, to.y as usize);
                let (w, h) = (to.w as usize, to.h as usize);
                let (left, right) = if mirror { (blue, red) } else { (red, blue) };
                near(got.colour(x + w / 4, y + h / 2), left);
                near(got.colour(x + w * 3 / 4, y + h / 2), right);
                // Its corners are round.
                assert_eq!(got.luma(x, y), GREY);
                assert_eq!(got.luma(x + w - 1, y + h - 1), GREY);
                let inside = got.luma(x + 12, y + 12);
                assert_eq!(inside == GREY, circle, "{inside}");
            }
        }
    }

    /// All of it over a made-up scene, light above and dark below; the
    /// webcam's picture is made up too.
    #[test]
    #[ignore = "pictures for the design gate"]
    fn over_shots() {
        let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
        start();
        let (d, c) = on_the_processor();
        let (w, h) = (SIZE.0 as usize, SIZE.1 as usize);
        for (name, circle, pressed) in [
            ("over-circle", true, vec![0x11, 0x10, 0x53]),
            ("over-rounded", false, vec![0x57, 0x44, 0x20, 0x57, 0x25]),
        ] {
            let mut keys = Keys::default();
            for key in pressed {
                keys.press(key, true, NOW);
            }
            let mut over = drawer(&d, &c);
            let clicks = [
                (0, 500, 500),
                (1_000_000, 800, 640),
                (2_500_000, 1100, 1000),
            ];
            over.hands = Some(Hands::still(Pressed {
                clicks: clicks.map(|(age, x, y)| (NOW - age, x, y)).into(),
                keys,
                count: 3,
            }));
            over.ask.webcam = Some(Asked {
                circle,
                ..Asked::default()
            });
            Seen::take(&mut over.seen, &d, &c, &halves((640, 360))).unwrap();
            let none = Which::Link("there is no such one".into());
            let bell = Arc::new(Bell::new().unwrap());
            over.webcam = Some(Webcam::open(none, &d, &bell));
            let t = grey(&d, &c);
            let mut px: Vec<u8> = (0..w * h)
                .map(|i| (220 - 180 * (i / w) / h) as u8)
                .collect();
            px.extend((0..w * h / 2).map(|i| if i % 2 == 0 { 140 } else { 116 }));
            // SAFETY: the pixels are exactly the texture's.
            unsafe { c.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), w as u32, 0) };
            over.draw(&t, None, ALL, NOW).unwrap();
            let got = Lines::of(&d, &c, &t);
            let all = (0..w * h).flat_map(|i| {
                let [l, u, v] = got.colour(i % w, i / w).map(f32::from);
                let (l, u, v) = ((l - 16.0) * 1.164, u - 128.0, v - 128.0);
                let green = l - 0.213 * u - 0.533 * v;
                [l + 2.112 * u, green, l + 1.793 * v, 255.0].map(|c| c as u8)
            });
            let shot = Shot {
                width: SIZE.0,
                height: SIZE.1,
                bgra: all.collect(),
                light: None,
            };
            let to = std::path::PathBuf::from(format!("{dir}/{name}.png"));
            shots::write(&to, Kind::Png, &shot).unwrap();
        }
    }

    #[test]
    fn what_is_drawn_has_the_light_of_white_in_hdr() {
        let light = Light::hdr(200.0, 1000.0);
        for (d, c) in devices() {
            let (w, h) = SIZE;
            let bind = D3D11_BIND_RENDER_TARGET.0 as u32;
            let Ok(t) = texture(&d, w, h, DXGI_FORMAT_P010, bind) else {
                eprintln!("this renderer has no ten bit video");
                continue;
            };
            // Black first: a new texture may hold what was left in memory.
            let mut px = vec![64u16 << 6; (w * h) as usize];
            px.resize((w * h * 3 / 2) as usize, 512 << 6);
            // SAFETY: the pixels are exactly the texture's.
            unsafe { c.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), w * 2, 0) };
            let mut over = drawer(&d, &c);
            // One that has just begun: all of it is seen.
            over.hands = Some(Hands::still(Pressed {
                clicks: vec![(NOW, 900, 650)],
                keys: Keys::default(),
                count: 1,
            }));
            over.draw(&t, Some(&light), ALL, NOW).unwrap();
            let got = Lines::of(&d, &c, &t);
            let ten = |x: usize| {
                let row = &got.0[300];
                u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) >> 6
            };
            let most = (490..530).map(ten).max().unwrap();
            let white = light.white / crate::light::UNIT;
            let right = luma_chroma(light.deep([white; 3]))[0];
            assert!((f64::from(most) - right).abs() < 6.0, "{most} {right}");
        }
    }

    /// A made-up video in the webcam's place: never the real one.
    #[test]
    fn the_webcams_pictures_come_until_it_is_let_go() {
        start();
        let files = Files::new("webcam");
        let film_of = files.at("webcam.mp4");
        let Some(()) = film(&film_of, Form::Mp4, 30, true) else {
            return;
        };
        for (d, c) in devices() {
            its_pictures_come(&film_of, &d, &c);
        }
    }

    fn its_pictures_come(film_of: &Path, d: &ID3D11Device, c: &ID3D11DeviceContext) {
        let bell = Arc::new(Bell::new().unwrap());
        let mut over = Drawer::new(d, c, &bell, &Over::default()).unwrap();
        let ask = Asked::default();
        let (to, ..) = over::webcam(&ask, FILM, ALL.shown);
        over.ask.webcam = Some(ask);
        over.webcam = Some(Webcam::open(Which::File(film_of.into()), d, &bell));
        let mut shades = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while shades.len() < 40 {
            assert!(Instant::now() < end, "{shades:?}: {:?}", over.failed());
            bell.wait(Duration::from_millis(50));
            assert_eq!(over.failed(), None);
            if !over.changed(clock::now()) {
                continue;
            }
            let t = grey(d, c);
            over.draw(&t, None, ALL, clock::now()).unwrap();
            let got = Lines::of(d, c, &t);
            let middle = (to.x as u32 + to.w / 2, to.y as u32 + to.h / 2);
            let [y, cb, cr] = got.colour(middle.0 as usize, middle.1 as usize);
            assert!(cb.abs_diff(128) < 4 && cr.abs_diff(128) < 4, "{cb} {cr}");
            shades.push(y);
        }
        // Its pictures are brighter one after the other, and it begins anew.
        assert!(shades.windows(2).any(|s| s[1] > s[0]), "{shades:?}");
        assert!(shades.windows(2).any(|s| s[1] < s[0]), "{shades:?}");
        assert!(shades.iter().any(|s| *s > 100), "{shades:?}");
    }

    /// The same webcam stays open; the keys are not followed any more.
    #[test]
    fn a_game_that_comes_keeps_the_webcam_and_not_the_keys() {
        start();
        let (d, c) = on_the_processor();
        let bell = Arc::new(Bell::new().unwrap());
        let ask = Over {
            webcam: Some(Asked {
                link: "there is no such one".into(),
                ..Asked::default()
            }),
            clicks: true,
            keys: true,
        };
        let mut over = Drawer::new(&d, &c, &bell, &ask).unwrap();
        assert!(over.webcam.is_some() && over.hands.is_some());
        // One that is there gives pictures: they stay.
        Seen::take(&mut over.seen, &d, &c, &halves((32, 32))).unwrap();
        over.turn_to(&ask.of(false), &bell);
        assert!(over.webcam.is_some() && over.seen.is_some());
        assert!(over.hands.is_none());
        over.turn_to(&ask.of(true), &bell);
        assert!(over.seen.is_some() && over.hands.is_some());
    }

    #[test]
    fn a_webcam_that_is_not_there_is_told_once_and_the_rest_goes_on() {
        start();
        let (d, c) = on_the_processor();
        let bell = Arc::new(Bell::new().unwrap());
        let ask = Over {
            webcam: Some(Asked {
                link: "there is no such one".into(),
                ..Asked::default()
            }),
            ..Over::default()
        };
        let mut over = Drawer::new(&d, &c, &bell, &ask).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let why = loop {
            bell.wait(Duration::from_millis(100));
            if let Some(why) = over.failed() {
                break why;
            }
            assert!(Instant::now() < end);
        };
        assert!(why.starts_with("webcam: "), "{why}");
        assert_eq!(over.failed(), None);
        let t = grey(&d, &c);
        over.draw(&t, None, ALL, NOW).unwrap();
        Lines::of(&d, &c, &t).untouched_but(&[]);
    }
}
