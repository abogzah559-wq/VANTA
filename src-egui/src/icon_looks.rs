//! The looks an app's icon can take on the desktop, after the ones a phone's
//! home screen offers: Dark (a dark tile, the symbol in the app's colour),
//! Clear (silver glass, light or dark) and Tinted (one colour for every
//! icon). Pure picture work, so it is tested anywhere; `desktop_icons` puts
//! the results on the shortcuts.

use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};

/// The kind of look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// The app's own icon.
    #[default]
    Original,
    Dark,
    Clear,
    /// Clear on a dark tile: smoked glass.
    ClearDark,
    Tinted,
}

impl Mode {
    pub const ALL: [Mode; 5] = [
        Mode::Original,
        Mode::Dark,
        Mode::Clear,
        Mode::ClearDark,
        Mode::Tinted,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Original => "Original",
            Mode::Dark => "Dark",
            Mode::Clear => "Clear",
            Mode::ClearDark => "Smoked",
            Mode::Tinted => "Tinted",
        }
    }
}

/// A look: its kind and, for Tinted, the colour (hue 0..1) and how strong
/// it is (0..1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub mode: Mode,
    pub hue: f32,
    pub strength: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            mode: Mode::Original,
            hue: 0.58,
            strength: 0.8,
        }
    }
}

impl Look {
    /// A short stamp of the look, for the names of the files made with it.
    pub fn stamp(&self) -> String {
        match self.mode {
            Mode::Tinted => format!(
                "t{:03}{:03}",
                (self.hue * 999.0).round() as u32,
                (self.strength * 999.0).round() as u32
            ),
            m => format!("{m:?}").to_lowercase(),
        }
    }
}

fn hls_to_rgb(h: f32, l: f32, s: f32) -> [f32; 3] {
    if s <= 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let ch = |mut t: f32| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [ch(h + 1.0 / 3.0), ch(h), ch(h - 1.0 / 3.0)]
}

fn rgb_to_hls(c: [f32; 3]) -> (f32, f32, f32) {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let l = (mx + mn) / 2.0;
    if mx - mn < 1e-6 {
        return (0.0, l, 0.0);
    }
    let d = mx - mn;
    let s = if l > 0.5 {
        d / (2.0 - mx - mn)
    } else {
        d / (mx + mn)
    };
    let h = if mx == c[0] {
        (c[1] - c[2]) / d + if c[1] < c[2] { 6.0 } else { 0.0 }
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } / 6.0;
    (h, l, s)
}

/// The colour on an icon's rim, when the icon is a tile of one colour (most
/// apps' icons are): its border band is mostly that colour and the shape
/// fills most of its box. `None` for a free-standing symbol.
fn tile_colour(img: &RgbaImage) -> Option<[f32; 3]> {
    let (w, h) = img.dimensions();
    let solid = |x: u32, y: u32| img.get_pixel(x, y)[3] > 200;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let mut count = 0u32;
    for y in 0..h {
        for x in 0..w {
            if solid(x, y) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
                count += 1;
            }
        }
    }
    if count < 50 || x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
    if (count as f32) < 0.8 * (bw * bh) as f32 {
        return None;
    }
    let (bx, by) = (bw * 12 / 100, bh * 12 / 100);
    let mut band = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let inner = x >= x0 + bx && x <= x1 - bx && y >= y0 + by && y <= y1 - by;
            if !inner && solid(x, y) {
                let p = img.get_pixel(x, y);
                band.push([f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]);
            }
        }
    }
    if band.len() < 30 {
        return None;
    }
    let median = |i: usize| {
        let mut v: Vec<f32> = band.iter().map(|c| c[i]).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    let m = [median(0), median(1), median(2)];
    let near = band.iter().filter(|c| dist(**c, m) < 40.0).count();
    (near as f32 >= 0.7 * band.len() as f32).then_some(m)
}

/// Whether a tile of colour `tile` carries a symbol: enough of it is in
/// another colour. A plain shape of one colour (a disc, a square) has
/// nothing to show on a redrawn tile and would come out blank, so it is
/// treated as a free-standing symbol instead.
fn has_symbol(img: &RgbaImage, tile: [f32; 3]) -> bool {
    let (mut solid, mut other) = (0u32, 0u32);
    for p in img.pixels().filter(|p| p[3] > 200) {
        solid += 1;
        if dist([f32::from(p[0]), f32::from(p[1]), f32::from(p[2])], tile) >= 50.0 {
            other += 1;
        }
    }
    other * 50 >= solid.max(1)
}

/// The colour an icon is mostly in: its tile's when it is a tile, else the
/// average of its coloured parts. `None` for an icon with no colour to
/// speak of (black, white or grey).
pub fn main_colour(img: &RgbaImage) -> Option<[u8; 3]> {
    let round = |c: [f32; 3]| [c[0].round() as u8, c[1].round() as u8, c[2].round() as u8];
    let coloured = |c: [u8; 3]| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0) >= 40;
    if let Some(tile) = tile_colour(img).map(round) {
        if coloured(tile) {
            return Some(tile);
        }
    }
    let (mut sum, mut n) = ([0f64; 3], 0u32);
    for p in img.pixels() {
        if p[3] > 200 && coloured([p[0], p[1], p[2]]) {
            for i in 0..3 {
                sum[i] += f64::from(p[i]);
            }
            n += 1;
        }
    }
    (n >= 50).then(|| {
        [
            (sum[0] / f64::from(n)).round() as u8,
            (sum[1] / f64::from(n)).round() as u8,
            (sum[2] / f64::from(n)).round() as u8,
        ]
    })
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn luma(p: &Rgba<u8>) -> f32 {
    (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0
}

/// Every pixel's brightness, stretched so the icon's darkest and lightest
/// parts span the whole range.
fn stretched_luma(img: &RgbaImage) -> Vec<f32> {
    let l: Vec<f32> = img.pixels().map(luma).collect();
    let mut seen: Vec<f32> = img
        .pixels()
        .zip(&l)
        .filter(|(p, _)| p[3] > 128)
        .map(|(_, v)| *v)
        .collect();
    if seen.len() < 10 {
        return l;
    }
    seen.sort_by(f32::total_cmp);
    let mut lo = seen[seen.len() * 3 / 100];
    let mut hi = seen[seen.len() * 97 / 100];
    if hi - lo < 0.08 {
        lo = lo.min(0.3);
        hi = hi.max(0.8);
    }
    l.iter()
        .map(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0))
        .collect()
}

/// A vertical blend from `top` to `bottom` at row `y` of `h`.
fn ramp(top: [f32; 3], bottom: [f32; 3], y: u32, h: u32) -> [f32; 3] {
    let t = y as f32 / (h.max(2) - 1) as f32;
    [
        top[0] + (bottom[0] - top[0]) * t,
        top[1] + (bottom[1] - top[1]) * t,
        top[2] + (bottom[2] - top[2]) * t,
    ]
}

fn scale(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// The app's colour made bright, for its symbol on a dark tile.
fn vivid(c: [f32; 3]) -> [f32; 3] {
    let (h, l, s) = rgb_to_hls(scale(c, 1.0 / 255.0));
    if s < 0.15 {
        return [235.0, 235.0, 240.0];
    }
    scale(hls_to_rgb(h, l.max(0.55), s.max(0.75)), 255.0)
}

/// A symbol's own colour, made no darker than can be read on a dark tile:
/// a dark red stays red but is no longer lost in the black.
fn lifted(c: [f32; 3]) -> [f32; 3] {
    let (h, l, s) = rgb_to_hls(scale(c, 1.0 / 255.0));
    if l >= 0.5 {
        return c;
    }
    scale(hls_to_rgb(h, 0.5, s), 255.0)
}

/// How much lighter one colour must be than the other to be told from it
/// at a glance: the least the accessibility guidelines ask of a symbol
/// against what is behind it (WCAG 2.1, 1.4.11).
pub const MIN_CONTRAST: f32 = 3.0;

/// The desktop the dark looks (Dark, Smoked, Tinted) are made for: an icon
/// with no tile of its own must still be seen on it.
const DARK_DESKTOP: [f32; 3] = [30.0, 30.0, 34.0];

/// Of an icon with no tile, how much must be readable on the desktop for
/// the whole to be recognised: its outline, not every shadow in it.
const READABLE_SHARE: f32 = 0.35;

/// How light a colour (0..255 each) looks, 0 black to 1 white, as the eye
/// weighs red, green and blue (WCAG's relative luminance).
pub fn luminance(c: [f32; 3]) -> f32 {
    let lin = |v: f32| {
        let v = (v / 255.0).clamp(0.0, 1.0);
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// How far apart two colours are in lightness: 1 (the same) to 21 (black
/// on white).
pub fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `fg` made readable on `bg`: when the two are too close it is moved away
/// from `bg` (lighter on a dark ground, darker on a light one), keeping its
/// colour, only as far as needed.
fn readable(fg: [f32; 3], bg: [f32; 3]) -> [f32; 3] {
    if contrast(fg, bg) >= MIN_CONTRAST {
        return fg;
    }
    let (h, l, s) = rgb_to_hls(scale(fg, 1.0 / 255.0));
    // The end of the lightness scale that is furthest from the ground.
    let end = if luminance(bg) < 0.18 { 1.0 } else { 0.0 };
    let at = |t: f32| scale(hls_to_rgb(h, l + (end - l) * t, s), 255.0);
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..10 {
        let mid = (lo + hi) / 2.0;
        if contrast(at(mid), bg) >= MIN_CONTRAST {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    at(hi)
}

/// Whether enough of a free-standing icon can be read on the dark desktop.
fn reads_on_dark(colours: &[[f32; 3]]) -> bool {
    let need = (colours.len() as f32 * READABLE_SHARE).ceil() as usize;
    colours
        .iter()
        .filter(|c| contrast(**c, DARK_DESKTOP) >= MIN_CONTRAST)
        .count()
        >= need.max(1)
}

/// A free-standing icon in a dark look that came out too dark to be seen
/// on a dark desktop (a black logo made darker still) is lightened as a
/// whole, keeping its colours and its light and shade, only as far as
/// needed. One that already reads is not touched.
fn keep_seen_on_dark(img: &mut RgbaImage) {
    let solid: Vec<(u32, u32)> = img
        .enumerate_pixels()
        .filter(|(_, _, p)| p[3] > 128)
        .map(|(x, y, _)| (x, y))
        .collect();
    if solid.is_empty() {
        return;
    }
    let own: Vec<[f32; 3]> = solid
        .iter()
        .map(|&(x, y)| {
            let p = img.get_pixel(x, y);
            [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
        })
        .collect();
    if reads_on_dark(&own) {
        return;
    }
    let hls: Vec<(f32, f32, f32)> = own
        .iter()
        .map(|c| rgb_to_hls(scale(*c, 1.0 / 255.0)))
        .collect();
    let lifted = |t: f32| -> Vec<[f32; 3]> {
        hls.iter()
            .map(|&(h, l, s)| scale(hls_to_rgb(h, l + (1.0 - l) * t, s), 255.0))
            .collect()
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..7 {
        let mid = (lo + hi) / 2.0;
        if reads_on_dark(&lifted(mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    // Every part takes the same lift, so its light and shade stay.
    for p in img.pixels_mut() {
        if p[3] == 0 {
            continue;
        }
        let (h, l, s) = rgb_to_hls([
            f32::from(p[0]) / 255.0,
            f32::from(p[1]) / 255.0,
            f32::from(p[2]) / 255.0,
        ]);
        let c = scale(hls_to_rgb(h, l + (1.0 - l) * hi, s), 255.0);
        for i in 0..3 {
            p[i] = c[i].round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// The colour of a Tinted look, as the sliders show it.
pub fn tint_colour(hue: f32, strength: f32) -> [u8; 3] {
    let c = scale(hls_to_rgb(hue, 0.6, strength), 255.0);
    [c[0] as u8, c[1] as u8, c[2] as u8]
}

/// The icon `img` in `look`.
pub fn restyle(img: &RgbaImage, look: &Look) -> RgbaImage {
    if look.mode == Mode::Original {
        return img.clone();
    }
    let (w, h) = img.dimensions();
    let mut out = RgbaImage::new(w, h);
    let tint = |l: f32| scale(hls_to_rgb(look.hue, l, look.strength), 255.0);
    if let Some(tile) = tile_colour(img).filter(|t| has_symbol(img, *t)) {
        // A tile: the tile and its symbol are told apart by how far each
        // pixel is from the tile's colour, with a soft edge between them.
        // Every symbol colour is kept readable on the lightest part of its
        // tile (`readable`): a deep blue on the dark tile is lightened just
        // enough to be seen.
        const DARK_TOP: [f32; 3] = [44.0, 44.0, 48.0];
        let symbol_vivid = readable(vivid(tile), DARK_TOP);
        let tint_tile = scale(hls_to_rgb(look.hue, 0.10, look.strength * 0.7), 255.0);
        let tint_symbol = readable(tint(0.62), tint_tile);
        for (x, y, p) in img.enumerate_pixels() {
            let c = [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])];
            let g = ((dist(c, tile) - 25.0) / 50.0).clamp(0.0, 1.0);
            let neutral = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]) < 40.0;
            let mut alpha = f32::from(p[3]);
            let (bg, fg) = match look.mode {
                Mode::Dark => (
                    ramp(DARK_TOP, [22.0, 22.0, 24.0], y, h),
                    if neutral {
                        symbol_vivid
                    } else if g > 0.0 {
                        readable(lifted(c), DARK_TOP)
                    } else {
                        c
                    },
                ),
                Mode::Clear => {
                    if g < 0.5 {
                        alpha *= 0.78;
                    }
                    (
                        ramp([136.0, 136.0, 144.0], [95.0, 95.0, 102.0], y, h),
                        [245.0, 245.0, 247.0],
                    )
                }
                Mode::ClearDark => (
                    ramp([58.0, 58.0, 62.0], [30.0, 30.0, 33.0], y, h),
                    [212.0, 212.0, 216.0],
                ),
                _ => (tint_tile, tint_symbol),
            };
            let mix = |i: usize| (bg[i] * (1.0 - g) + fg[i] * g).round().clamp(0.0, 255.0) as u8;
            out.put_pixel(x, y, Rgba([mix(0), mix(1), mix(2), alpha.round() as u8]));
        }
    } else {
        // A free-standing symbol: drawn again from its light and shade.
        let l = stretched_luma(img);
        for (x, y, p) in img.enumerate_pixels() {
            let v = l[(y * w + x) as usize];
            let c = match look.mode {
                Mode::Dark => {
                    // Darker and a little richer.
                    let (hh, ll, ss) = rgb_to_hls([
                        f32::from(p[0]) / 255.0,
                        f32::from(p[1]) / 255.0,
                        f32::from(p[2]) / 255.0,
                    ]);
                    scale(hls_to_rgb(hh, ll * 0.68, (ss * 1.15).min(1.0)), 255.0)
                }
                Mode::Clear => scale(
                    ramp([250.0, 250.0, 252.0], [165.0, 165.0, 170.0], y, h),
                    0.45 + 0.55 * v,
                ),
                Mode::ClearDark => scale(
                    ramp([200.0, 200.0, 205.0], [105.0, 105.0, 110.0], y, h),
                    0.15 + 0.75 * v,
                ),
                _ => tint(0.15 + 0.75 * v),
            };
            let b = |i: usize| c[i].round().clamp(0.0, 255.0) as u8;
            out.put_pixel(x, y, Rgba([b(0), b(1), b(2), p[3]]));
        }
        if look.mode != Mode::Clear {
            keep_seen_on_dark(&mut out);
        }
    }
    out
}

/// The sizes an icon file is written at: every size Windows asks an app's
/// icon for (the taskbar's 24, the desktop's 48, the lists' 16 and 32, each
/// at the usual screen scales, up to 256), so Windows never has to stretch
/// one size into another and the look is as sharp as the app's own icon.
pub const ICO_SIZES: [u32; 10] = [256, 128, 96, 64, 48, 40, 32, 24, 20, 16];

/// Where the drawing of `img` lies: left, top, right, bottom (the last two
/// one past it). `None` for an empty picture.
pub fn drawn(img: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// `new` drawn as big as `own` and in the same place: its drawing is scaled
/// (never stretched) so its longer side is as long as the longer side of
/// `own`'s drawing, about the same middle. A shape or picture put on an app
/// then sits among the other icons exactly as the app's own icon did.
pub fn same_extent(new: &RgbaImage, own: &RgbaImage) -> RgbaImage {
    let (Some(n), Some(o)) = (drawn(new), drawn(own)) else {
        return new.clone();
    };
    let (w, h) = own.dimensions();
    let (nw, nh) = (n.2 - n.0, n.3 - n.1);
    let want = (o.2 - o.0).max(o.3 - o.1) as f32;
    let k = want / nw.max(nh) as f32;
    let (tw, th) = (
        ((nw as f32 * k).round() as u32).clamp(1, w),
        ((nh as f32 * k).round() as u32).clamp(1, h),
    );
    if (tw, th) == (nw, nh)
        && new.dimensions() == (w, h)
        && n.0 + n.2 == o.0 + o.2
        && n.1 + n.3 == o.1 + o.3
    {
        return new.clone();
    }
    let part = image::imageops::crop_imm(new, n.0, n.1, nw, nh).to_image();
    let part = image::imageops::resize(&part, tw, th, image::imageops::FilterType::Lanczos3);
    // About the middle of the app's own drawing, kept inside the picture.
    let place = |lo: u32, hi: u32, size: u32, room: u32| {
        (i64::from(lo + hi) - i64::from(size))
            .div_euclid(2)
            .clamp(0, i64::from(room - size))
    };
    let mut out = RgbaImage::new(w, h);
    image::imageops::overlay(
        &mut out,
        &part,
        place(o.0, o.2, tw, w),
        place(o.1, o.3, th, h),
    );
    out
}

/// An `.ico` file holding `img` (square, any size) at each of `ICO_SIZES`,
/// each as PNG (Windows reads PNG entries since Vista).
pub fn ico_bytes(img: &RgbaImage) -> Vec<u8> {
    let sizes = ICO_SIZES;
    let pngs: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&s| {
            let small = image::imageops::resize(img, s, s, image::imageops::FilterType::Lanczos3);
            let mut buf = std::io::Cursor::new(Vec::new());
            let _ = small.write_to(&mut buf, image::ImageFormat::Png);
            buf.into_inner()
        })
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, png) in sizes.iter().zip(&pngs) {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[b, b, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for png in &pngs {
        out.extend_from_slice(png);
    }
    out
}

/// A picture the user chose (`.ico`, `.png`, ...) as a square 256-pixel
/// icon, centred on a clear square when it isn't square.
pub fn load_picture(path: &std::path::Path) -> Option<RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    let img = if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
    {
        largest_ico_entry(&bytes)?
    } else {
        image::load_from_memory(&bytes).ok()?.to_rgba8()
    };
    Some(square(&img, 256))
}

/// `img` fitted into a clear `size`-square.
pub fn square(img: &RgbaImage, size: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let k = size as f32 / w.max(h).max(1) as f32;
    let (nw, nh) = (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    );
    let small = image::imageops::resize(img, nw, nh, image::imageops::FilterType::Lanczos3);
    let mut out = RgbaImage::new(size, size);
    image::imageops::overlay(
        &mut out,
        &small,
        i64::from((size - nw) / 2),
        i64::from((size - nh) / 2),
    );
    out
}

/// The biggest picture in an `.ico` file: a PNG entry, or a 32-bit bitmap.
fn largest_ico_entry(bytes: &[u8]) -> Option<RgbaImage> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(bytes.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    let n = usize::from(u16_at(4)?);
    let mut best: Option<(u32, usize, usize)> = None;
    for k in 0..n {
        let e = 6 + 16 * k;
        let side = match *bytes.get(e)? {
            0 => 256,
            s => u32::from(s),
        };
        let (len, off) = (u32_at(e + 8)? as usize, u32_at(e + 12)? as usize);
        if best.is_none_or(|b| side > b.0) {
            best = Some((side, off, len));
        }
    }
    let (_, off, len) = best?;
    let data = bytes.get(off..off.checked_add(len)?)?;
    if data.starts_with(b"\x89PNG") {
        return image::load_from_memory(data).ok().map(|i| i.to_rgba8());
    }
    // A bitmap: its header, then the pixels bottom-up (BGRA at 32 bits).
    let w = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    let h2 = u32::from_le_bytes(data.get(8..12)?.try_into().ok()?);
    let bits = u16::from_le_bytes(data.get(14..16)?.try_into().ok()?);
    let head = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?) as usize;
    let h = h2 / 2;
    if bits != 32 || w == 0 || h == 0 || w > 1024 || h > 1024 {
        return None;
    }
    let px = data.get(head..head + (w * h * 4) as usize)?;
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = (((h - 1 - y) * w + x) * 4) as usize;
            img.put_pixel(x, y, Rgba([px[i + 2], px[i + 1], px[i], px[i + 3]]));
        }
    }
    Some(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A blue rounded-ish tile with a white dot.
    fn tile() -> RgbaImage {
        RgbaImage::from_fn(64, 64, |x, y| {
            let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
            if dx * dx + dy * dy < 100.0 {
                Rgba([255, 255, 255, 255])
            } else {
                Rgba([88, 101, 242, 255])
            }
        })
    }

    #[test]
    fn a_tile_is_seen_as_a_tile() {
        assert!(tile_colour(&tile()).is_some());
        let dot = RgbaImage::from_fn(64, 64, |x, y| {
            let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
            Rgba([255, 0, 0, if dx * dx + dy * dy < 200.0 { 255 } else { 0 }])
        });
        assert!(tile_colour(&dot).is_none());
    }

    #[test]
    fn dark_makes_the_tile_dark_and_the_symbol_the_app_colour() {
        let out = restyle(
            &tile(),
            &Look {
                mode: Mode::Dark,
                ..Look::default()
            },
        );
        let rim = out.get_pixel(2, 32);
        assert!(rim[0] < 60 && rim[2] < 60, "{rim:?}");
        let mid = out.get_pixel(32, 32);
        assert!(mid[2] > mid[0] + 40, "the symbol is blue: {mid:?}");
    }

    #[test]
    fn an_icons_main_colour_is_its_tiles_or_its_coloured_parts() {
        let got = main_colour(&tile()).unwrap();
        let rim = tile().get_pixel(32, 4).0;
        for i in 0..3 {
            assert!(got[i].abs_diff(rim[i]) <= 3, "{got:?} vs {rim:?}");
        }
        // A grey icon has none.
        let grey = RgbaImage::from_pixel(64, 64, Rgba([120, 120, 120, 255]));
        assert_eq!(main_colour(&grey), None);
        // A free-standing red mark on nothing: red.
        let mut mark = RgbaImage::new(64, 64);
        for y in 20..44 {
            for x in 28..36 {
                mark.put_pixel(x, y, Rgba([220, 30, 30, 255]));
            }
        }
        assert_eq!(main_colour(&mark), Some([220, 30, 30]));
    }

    #[test]
    fn clear_is_grey() {
        let out = restyle(
            &tile(),
            &Look {
                mode: Mode::Clear,
                ..Look::default()
            },
        );
        for p in out.pixels() {
            assert!(p[0].abs_diff(p[1]) < 12 && p[1].abs_diff(p[2]) < 12);
        }
    }

    #[test]
    fn an_ico_round_trips() {
        let img = square(&tile(), 256);
        let ico = ico_bytes(&img);
        let back = largest_ico_entry(&ico).expect("reads back");
        assert_eq!(back.dimensions(), (256, 256));
    }

    #[test]
    fn an_ico_holds_every_size_windows_asks_for() {
        let ico = ico_bytes(&square(&tile(), 256));
        let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
        assert_eq!(count, ICO_SIZES.len());
        for (k, want) in ICO_SIZES.iter().enumerate() {
            let e = 6 + 16 * k;
            let side = if ico[e] == 0 { 256 } else { u32::from(ico[e]) };
            assert_eq!(side, *want);
            let len = u32::from_le_bytes(ico[e + 8..e + 12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(ico[e + 12..e + 16].try_into().unwrap()) as usize;
            let png = image::load_from_memory(&ico[off..off + len]).expect("a picture");
            assert_eq!((png.width(), png.height()), (*want, *want));
        }
        // The taskbar's and the desktop's sizes at the usual screen scales.
        for s in [16, 20, 24, 32, 40, 48, 64, 256] {
            assert!(ICO_SIZES.contains(&s), "{s}");
        }
    }

    /// A clear picture with a solid block from (x0, y0) to (x1, y1).
    fn block(size: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> RgbaImage {
        RgbaImage::from_fn(size, size, |x, y| {
            if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                Rgba([200, 40, 40, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        })
    }

    #[test]
    fn a_new_picture_takes_the_room_the_own_icon_took() {
        // The app's own icon leaves 32 pixels around it; the new picture
        // fills its frame: it is drawn where and as big as the own one.
        let own = block(256, 32, 32, 224, 224);
        let out = same_extent(&block(256, 0, 0, 256, 256), &own);
        assert_eq!(drawn(&out), drawn(&own));
        // A small new picture grows to it.
        let out = same_extent(&block(256, 100, 100, 156, 156), &own);
        assert_eq!(drawn(&out), drawn(&own));
        // A wide one keeps its shape: as wide as the own icon, in its middle.
        let out = same_extent(&block(256, 0, 96, 256, 160), &own);
        let (x0, y0, x1, y1) = drawn(&out).unwrap();
        assert_eq!((x0, x1), (32, 224));
        assert_eq!(y1 - y0, 48);
        assert_eq!(y0 + y1, 256);
        // Already the same: handed back untouched.
        assert_eq!(same_extent(&own, &own), own);
        // Nothing to go by: left as it is.
        let empty = RgbaImage::new(256, 256);
        assert_eq!(same_extent(&own, &empty), own);
        assert_eq!(same_extent(&empty, &own), empty);
    }

    proptest::proptest! {
        /// Whatever the two pictures, the new one's longer side ends as long
        /// as the own icon's (to a pixel), inside the frame, never stretched.
        #[test]
        fn the_new_picture_is_as_big_as_the_own_icon(
            n in (0u32..200, 0u32..200, 8u32..56, 8u32..56),
            o in (0u32..200, 0u32..200, 8u32..56, 8u32..56),
        ) {
            let new = block(256, n.0, n.1, n.0 + n.2, n.1 + n.3);
            let own = block(256, o.0, o.1, o.0 + o.2, o.1 + o.3);
            let out = same_extent(&new, &own);
            proptest::prop_assert_eq!(out.dimensions(), (256, 256));
            let (x0, y0, x1, y1) = drawn(&out).unwrap();
            let want = o.2.max(o.3);
            proptest::prop_assert!((x1 - x0).max(y1 - y0).abs_diff(want) <= 1);
            // The shape is kept: the shorter side is what the new picture's
            // shape asks for, to a pixel (a side of two or three pixels
            // cannot be nearer than that).
            let long = (x1 - x0).max(y1 - y0) as f32;
            let short = (x1 - x0).min(y1 - y0) as f32;
            let asked = long * n.2.min(n.3) as f32 / n.2.max(n.3) as f32;
            proptest::prop_assert!((short - asked).abs() <= 1.0, "{short} against {asked}");
            // And it lies the same way round.
            if n.2.abs_diff(n.3) > 2 {
                proptest::prop_assert_eq!(x1 - x0 > y1 - y0, n.2 > n.3);
            }
        }
    }

    /// A tile of one colour with a round symbol of another in its middle.
    fn tile_of(tile: [u8; 3], symbol: [u8; 3], size: u32) -> RgbaImage {
        let mid = (size as f32 - 1.0) / 2.0;
        let r2 = (size as f32 / 6.0).powi(2);
        RgbaImage::from_fn(size, size, |x, y| {
            let (dx, dy) = (x as f32 - mid, y as f32 - mid);
            let c = if dx * dx + dy * dy < r2 { symbol } else { tile };
            Rgba([c[0], c[1], c[2], 255])
        })
    }

    fn rgb(p: &Rgba<u8>) -> [f32; 3] {
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    }

    fn any_look() -> impl proptest::strategy::Strategy<Value = Look> {
        use proptest::prelude::*;
        (
            proptest::sample::select(Mode::ALL.to_vec()),
            0.0f32..=1.0,
            0.0f32..=1.0,
        )
            .prop_map(|(mode, hue, strength)| Look {
                mode,
                hue,
                strength,
            })
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(200))]

        /// Whatever the tile's and the symbol's colours and whatever the
        /// look, the icon keeps its size, and a symbol that stood out on
        /// its tile still stands out.
        #[test]
        fn a_symbol_stays_readable_on_its_tile_in_every_look(
            tile in proptest::array::uniform3(0u8..=255),
            symbol in proptest::array::uniform3(0u8..=255),
            size in proptest::sample::select(vec![32u32, 48, 64]),
            look in any_look(),
        ) {
            let t = [f32::from(tile[0]), f32::from(tile[1]), f32::from(tile[2])];
            let s = [f32::from(symbol[0]), f32::from(symbol[1]), f32::from(symbol[2])];
            proptest::prop_assume!(dist(t, s) >= 150.0);
            let img = tile_of(tile, symbol, size);
            let out = restyle(&img, &look);
            proptest::prop_assert_eq!(out.dimensions(), img.dimensions());
            let rim = rgb(out.get_pixel(1, size / 2));
            let mid = rgb(out.get_pixel(size / 2, size / 2));
            proptest::prop_assert!(
                dist(rim, mid) >= 90.0,
                "{:?}: tile {:?} symbol {:?} came out {:?} on {:?}", look, tile, symbol, mid, rim
            );
        }

        /// A free-standing symbol keeps its size and its shape (nothing
        /// clear becomes solid or the other way), and its light and dark
        /// parts stay apart, in every look.
        #[test]
        fn a_free_standing_symbol_keeps_its_shape_in_every_look(
            light in proptest::array::uniform3(170u8..=255),
            dark in proptest::array::uniform3(0u8..=70),
            size in proptest::sample::select(vec![32u32, 48, 64]),
            look in any_look(),
        ) {
            // A bar, light above and dark below, on nothing.
            let img = RgbaImage::from_fn(size, size, |x, y| {
                let inside = x >= size * 3 / 8 && x < size * 5 / 8 && y >= size / 4 && y < size * 3 / 4;
                let c = if y < size / 2 { light } else { dark };
                Rgba([c[0], c[1], c[2], if inside { 255 } else { 0 }])
            });
            let out = restyle(&img, &look);
            proptest::prop_assert_eq!(out.dimensions(), img.dimensions());
            for (a, b) in img.pixels().zip(out.pixels()) {
                proptest::prop_assert_eq!(a[3], b[3]);
            }
            let top = rgb(out.get_pixel(size / 2, size / 4 + 2));
            let bottom = rgb(out.get_pixel(size / 2, size * 3 / 4 - 3));
            proptest::prop_assert!(
                dist(top, bottom) >= 40.0,
                "{:?}: {:?} and {:?} came out {:?} and {:?}", look, light, dark, top, bottom
            );
        }

        /// A look's stamp, used in file names, is short, plain and the
        /// same for the same look.
        #[test]
        fn a_looks_stamp_is_a_plain_short_name(look in any_look()) {
            let stamp = look.stamp();
            proptest::prop_assert!(!stamp.is_empty() && stamp.len() <= 12);
            proptest::prop_assert!(stamp.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
            proptest::prop_assert_eq!(stamp, look.stamp());
        }

        /// Colours survive the trip to hue, lightness, saturation and back.
        #[test]
        fn any_colour_converts_both_ways(c in proptest::array::uniform3(0.0f32..=1.0)) {
            let (h, l, s) = rgb_to_hls(c);
            let back = hls_to_rgb(h, l, s);
            for i in 0..3 {
                proptest::prop_assert!((c[i] - back[i]).abs() < 2e-3, "{:?} came back {:?}", c, back);
            }
        }
    }

    /// A shape on nothing: a disc, `ring` pixels of `edge` round `body`.
    fn free(body: [u8; 3], edge: [u8; 3], ring: f32, size: u32) -> RgbaImage {
        let mid = (size as f32 - 1.0) / 2.0;
        let r = size as f32 * 0.4;
        RgbaImage::from_fn(size, size, |x, y| {
            let d = (x as f32 - mid).hypot(y as f32 - mid);
            let c = if d > r - ring { edge } else { body };
            Rgba([c[0], c[1], c[2], if d <= r { 255 } else { 0 }])
        })
    }

    /// The share of an icon's solid pixels that can be read on the dark
    /// desktop.
    fn seen_share(img: &RgbaImage) -> f32 {
        let solid: Vec<[f32; 3]> = img.pixels().filter(|p| p[3] > 128).map(rgb).collect();
        let seen = solid
            .iter()
            .filter(|c| contrast(**c, DARK_DESKTOP) >= MIN_CONTRAST - 0.05)
            .count();
        seen as f32 / solid.len().max(1) as f32
    }

    const DARK_LOOKS: [Mode; 3] = [Mode::Dark, Mode::ClearDark, Mode::Tinted];

    #[test]
    fn contrast_is_measured_as_the_guidelines_do() {
        let (black, white) = ([0.0; 3], [255.0; 3]);
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, white) - 1.0).abs() < 1e-6);
        assert!((contrast(white, black) - contrast(black, white)).abs() < 1e-6);
        // Pure blue is far darker to the eye than pure green.
        assert!(luminance([0.0, 0.0, 255.0]) < 0.1);
        assert!(luminance([0.0, 255.0, 0.0]) > 0.7);
        // #767676 on white is the well-known 4.5 to 1.
        assert!((contrast([118.0; 3], white) - 4.54).abs() < 0.05);
    }

    #[test]
    fn a_colour_is_moved_only_as_far_as_reading_needs() {
        let dark = [44.0, 44.0, 48.0];
        // Already readable: untouched.
        assert_eq!(readable([240.0, 200.0, 40.0], dark), [240.0, 200.0, 40.0]);
        // A deep blue: lighter, still blue, just past the line.
        let blue = readable([10.0, 10.0, 160.0], dark);
        assert!(contrast(blue, dark) >= MIN_CONTRAST);
        assert!(
            contrast(blue, dark) < MIN_CONTRAST + 0.3,
            "no further than needed"
        );
        assert!(
            blue[2] > blue[0] + 60.0 && blue[2] > blue[1] + 60.0,
            "{blue:?}"
        );
        // On a light ground the same rule darkens.
        let light = [230.0, 230.0, 235.0];
        let yellow = readable([250.0, 240.0, 120.0], light);
        assert!(contrast(yellow, light) >= MIN_CONTRAST);
        assert!(luminance(yellow) < luminance([250.0, 240.0, 120.0]));
        // Black on black still ends readable (it has no colour to keep).
        assert!(contrast(readable([0.0; 3], dark), dark) >= MIN_CONTRAST);
    }

    /// The icons that used to come out unreadable, and ones that must not
    /// be touched: a varied set drawn here (no app's own logo is kept in
    /// the project).
    #[test]
    fn hard_icons_stay_readable_in_every_dark_look() {
        let hard: [(&str, RgbaImage); 6] = [
            ("a black logo", free([0, 0, 0], [0, 0, 0], 0.0, 64)),
            (
                "a dark grey logo",
                free([38, 38, 40], [38, 38, 40], 0.0, 64),
            ),
            ("a navy logo", free([8, 12, 70], [8, 12, 70], 0.0, 64)),
            (
                "a black logo with a thin white edge",
                free([0, 0, 0], [255, 255, 255], 2.0, 64),
            ),
            (
                "a deep blue symbol on a black tile",
                tile_of([0, 0, 0], [0, 0, 150], 64),
            ),
            (
                "a deep purple symbol on a white tile",
                tile_of([255, 255, 255], [60, 0, 110], 64),
            ),
        ];
        for (name, img) in &hard {
            for mode in DARK_LOOKS {
                for (hue, strength) in [(0.0, 1.0), (0.66, 1.0), (0.66, 0.2), (0.3, 0.0)] {
                    let look = Look {
                        mode,
                        hue,
                        strength,
                    };
                    let out = restyle(img, &look);
                    if tile_colour(img).is_some() {
                        let (rim, mid) = (rgb(out.get_pixel(1, 32)), rgb(out.get_pixel(32, 32)));
                        assert!(
                            contrast(rim, mid) >= MIN_CONTRAST - 0.05,
                            "{name} in {look:?}: {mid:?} on {rim:?}"
                        );
                    } else {
                        assert!(
                            seen_share(&out) >= READABLE_SHARE,
                            "{name} in {look:?}: only {} can be read",
                            seen_share(&out)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_icon_that_reads_already_is_only_restyled() {
        // A bright picture with a dark corner: Dark darkens it and nothing
        // lifts it back, shadows included.
        let art = RgbaImage::from_fn(64, 64, |x, y| {
            if x < 12 && y < 12 {
                Rgba([10, 10, 10, 255])
            } else {
                Rgba([
                    200,
                    (x * 3) as u8,
                    (y * 3) as u8,
                    if (x + y) % 9 == 0 { 0 } else { 255 },
                ])
            }
        });
        assert!(tile_colour(&art).is_none());
        let out = restyle(
            &art,
            &Look {
                mode: Mode::Dark,
                ..Look::default()
            },
        );
        for (a, b) in art.pixels().zip(out.pixels()) {
            assert!(
                luminance(rgb(b)) <= luminance(rgb(a)) + 0.01,
                "{a:?} became {b:?}"
            );
        }
        // A lift keeps light and shade apart: the white edge of a black
        // logo stays lighter than its body.
        let out = restyle(
            &free([0, 0, 0], [255, 255, 255], 2.0, 64),
            &Look {
                mode: Mode::Tinted,
                hue: 0.6,
                strength: 0.9,
            },
        );
        let (body, edge) = (rgb(out.get_pixel(32, 32)), rgb(out.get_pixel(32, 7)));
        assert!(contrast(edge, body) >= 1.5, "{edge:?} against {body:?}");
    }

    /// Run by hand on a real PC: every icon VANTA has kept from this PC's
    /// apps, in every dark look. Prints the ones that are hard to read.
    #[test]
    #[ignore = "reads the icons kept on this PC"]
    fn this_pcs_icons_stay_readable() {
        let dir = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA"))
            .join("com.vanta.app")
            .join("app-icons-4");
        let (mut seen, mut weak) = (0, 0);
        for entry in std::fs::read_dir(dir).expect("the kept icons").flatten() {
            let Ok(img) = image::open(entry.path()) else {
                continue;
            };
            let img = image::imageops::resize(
                &img.to_rgba8(),
                96,
                96,
                image::imageops::FilterType::Triangle,
            );
            seen += 1;
            for mode in DARK_LOOKS {
                let out = restyle(
                    &img,
                    &Look {
                        mode,
                        hue: 0.66,
                        strength: 0.9,
                    },
                );
                if tile_colour(&img).is_none() && seen_share(&out) < READABLE_SHARE {
                    weak += 1;
                    println!(
                        "{} in {mode:?}: {:.2}",
                        entry.path().display(),
                        seen_share(&out)
                    );
                }
            }
        }
        println!("{seen} icons, {weak} hard to read");
        assert!(seen > 0);
        assert_eq!(weak, 0);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(200))]

        /// Whatever the app's colours, in every look VANTA draws the tile
        /// for, the symbol is at least as far from its tile as the
        /// guidelines ask.
        #[test]
        fn a_symbol_meets_the_contrast_line_on_its_tile(
            tile in proptest::array::uniform3(0u8..=255),
            symbol in proptest::array::uniform3(0u8..=255),
            look in any_look(),
        ) {
            proptest::prop_assume!(look.mode != Mode::Original);
            let t = [f32::from(tile[0]), f32::from(tile[1]), f32::from(tile[2])];
            let s = [f32::from(symbol[0]), f32::from(symbol[1]), f32::from(symbol[2])];
            proptest::prop_assume!(dist(t, s) >= 150.0);
            let out = restyle(&tile_of(tile, symbol, 48), &look);
            let (rim, mid) = (rgb(out.get_pixel(1, 24)), rgb(out.get_pixel(24, 24)));
            proptest::prop_assert!(
                contrast(rim, mid) >= MIN_CONTRAST - 0.05,
                "{:?}: tile {:?} symbol {:?} came out {:?} on {:?} ({})",
                look, tile, symbol, mid, rim, contrast(rim, mid)
            );
        }

        /// A free-standing symbol of any one colour, however dark, can be
        /// read on a dark desktop in every dark look.
        #[test]
        fn a_flat_symbol_of_any_colour_is_seen_on_a_dark_desktop(
            colour in proptest::array::uniform3(0u8..=255),
            mode in proptest::sample::select(DARK_LOOKS.to_vec()),
            hue in 0.0f32..=1.0,
            strength in 0.0f32..=1.0,
        ) {
            let out = restyle(&free(colour, colour, 0.0, 48), &Look { mode, hue, strength });
            proptest::prop_assert!(
                seen_share(&out) >= READABLE_SHARE,
                "{:?} in {:?}: {}", colour, mode, seen_share(&out)
            );
        }
    }

    #[test]
    fn a_dark_symbol_is_not_lost_on_the_dark_tile() {
        // Was: a dark red symbol on a green tile came out dark red on black.
        let out = restyle(
            &tile_of([0, 137, 0], [76, 0, 0], 32),
            &Look {
                mode: Mode::Dark,
                hue: 0.0,
                strength: 0.0,
            },
        );
        let (rim, mid) = (rgb(out.get_pixel(1, 16)), rgb(out.get_pixel(16, 16)));
        assert!(dist(rim, mid) >= 90.0, "{mid:?} on {rim:?}");
        assert!(mid[0] > mid[1] + 60.0, "still red: {mid:?}");
    }

    #[test]
    fn colours_convert_both_ways() {
        let c = [0.2, 0.5, 0.8];
        let (h, l, s) = rgb_to_hls(c);
        let back = hls_to_rgb(h, l, s);
        for i in 0..3 {
            assert!((c[i] - back[i]).abs() < 1e-4);
        }
    }
}
