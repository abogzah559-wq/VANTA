//! The looks of every app's icon (`07` P1.6), drawn by the pipeline: each
//! look is a [`Style`] made for the icon it is put on.
//!
//! An app's icon is either a tile of one colour carrying a symbol (most
//! apps' icons are) or a free-standing symbol (0.1.0's measures tell
//! which). Only a tile's symbol is set on the look's plate: each pixel of
//! its edge, part tile and part symbol, is taken apart in linear light,
//! its share of the symbol by how far it is from the tile's colour, so no
//! edge keeps the tile's colour (0.1.0's rim).
//!
//! - Dark, Light: the symbol on a dark or a light plate in its own
//!   colours; a white or grey symbol takes its tile's colour (the app's).
//! - Clear glass, Smoked glass: the symbol drawn again from its light and
//!   shade in a light grey, on the glass; while Windows is light, in a grey
//!   that is seen on its light taskbar.
//! - Tinted: the same in the tint, on a deep plate of its hue.
//!
//! Every plate keeps the symbol readable ([`super::style::MIN_CONTRAST`]).
//! The page shows each look on [`SAMPLES`]: Lucide symbols on tiles of
//! the toolkit's accent colours, as apps' own icons.

use vanta_core::app_look::{hsl, AppLook, Look, Tint};
use vanta_ui::icon::Icon;

use super::canvas::{linear_rgb, srgb8, straight, Canvas, Px};
use super::colour::luminance;
use super::plate::{Fill, Glass, Plate};
use super::style::{render, render_over, GlyphColour, Style, DARK_DESKTOP, LIGHT_DESKTOP};

/// The symbol's longer side as a part of the plate's room, in every look.
pub const SCALE: f32 = 0.6;

/// A card's samples, this many to a row.
pub const ACROSS: u32 = 4;

/// The dark plate, top to bottom: 0.1.0's dark tile.
const DARK_PLATE: ([u8; 3], [u8; 3]) = ([44, 44, 48], [22, 22, 24]);
/// The light plate, top to bottom: the dark one's mirror in the light
/// theme's surfaces (`02` §1: raised white over inset grey).
const LIGHT_PLATE: ([u8; 3], [u8; 3]) = ([0xFF, 0xFF, 0xFF], [0xED, 0xED, 0xEF]);
/// A symbol's light parts on clear and on smoked glass (0.1.0's).
const CLEAR_SYMBOL: [u8; 3] = [245, 245, 247];
const SMOKED_SYMBOL: [u8; 3] = [212, 212, 216];
/// A symbol drawn again keeps its shade: its darkest parts at this share
/// of its light parts' colour (0.1.0's Clear).
const SHADE: f32 = 0.45;
/// Tinted's plate: its hue at this lightness, at this share of the
/// tint's strength (0.1.0's).
const TINT_PLATE_LIGHT: f32 = 0.10;
const TINT_PLATE_STRENGTH: f32 = 0.7;

/// The page's sample apps: a browser, music, chat, mail, a camera, a game,
/// files and settings, each a white Lucide symbol on a tile of one of the
/// toolkit's accent colours (`tokens::ACCENT_PRESETS`) and its grey
/// (`text.tertiary`): no brand's. White reads on each at 3:1 but on the
/// teal, which is 12 % darker for it (as `tokens::status` darkens).
pub const SAMPLES: [(Icon, [u8; 3]); 8] = [
    (Icon::Globe, [0x4C, 0x8D, 0xFF]),
    (Icon::EighthNotes, [0xD9, 0x4C, 0x86]),
    (Icon::MessageCircle, [0x2E, 0x9E, 0x62]),
    (Icon::Mail, [0x1B, 0x92, 0xA8]),
    (Icon::Camera, [0xE0, 0x60, 0x3A]),
    (Icon::Gamepad2, [0x7C, 0x6C, 0xFF]),
    (Icon::Folder, [0xC7, 0x7F, 0x12]),
    (Icon::Settings, [0x6B, 0x6B, 0x73]),
];

/// A sample app's own icon, `side` pixels: its symbol in white on its
/// tile.
#[must_use]
pub fn sample(i: usize, side: u32) -> Option<Canvas> {
    let (icon, colour) = *SAMPLES.get(i)?;
    let glyph = super::svg(icon.svg(), 256)?;
    let own = Style {
        plate: Plate::Squircle,
        fill: Fill::Solid(colour),
        scale: SCALE,
        colour: GlyphColour::Mono([0xFF, 0xFF, 0xFF]),
        ..Style::default()
    };
    Some(render(&glyph, &own, side))
}

/// An icon as its symbol and, when it is a tile, the tile's colour.
pub struct Split {
    pub symbol: Canvas,
    /// sRGB; `None` for a free-standing symbol.
    pub tile: Option<[u8; 3]>,
}

/// `icon`'s symbol: its tile taken away when it is a tile.
#[must_use]
pub fn split(icon: &Canvas) -> Split {
    let Some(tile) = tile_colour(icon).filter(|t| has_symbol(icon, *t)) else {
        return Split {
            symbol: icon.clone(),
            tile: None,
        };
    };
    let under = linear_rgb(tile);
    let far = |p: &Px| dist_linear(straight(*p), under);
    // How far the symbol's own colours are from the tile: its pixels' far
    // end (a few may be farther: noise, highlights).
    let mut reach: Vec<f32> = icon
        .px
        .iter()
        .filter(|p| p[3] > SOLID && dist(srgb(straight(**p)), tile) >= SYMBOL)
        .map(far)
        .collect();
    reach.sort_unstable_by(f32::total_cmp);
    let reach = reach
        .get(reach.len() * 9 / 10)
        .copied()
        .unwrap_or(0.0)
        .max(1e-3);
    let mut symbol = icon.clone();
    for p in &mut symbol.px {
        if p[3] <= 0.0 {
            continue;
        }
        // The tile's own pixels, its grain and gloss included (0.1.0's
        // threshold), are not the symbol.
        let share = if dist(srgb(straight(*p)), tile) < TILE {
            0.0
        } else {
            (far(p) / reach).min(1.0)
        };
        let a = p[3];
        let rgb = [0, 1, 2].map(|i| (p[i] - under[i] * (1.0 - share) * a).clamp(0.0, share * a));
        *p = [rgb[0], rgb[1], rgb[2], share * a];
    }
    Split {
        symbol,
        tile: Some(tile),
    }
}

/// How `look` sets `split`'s symbol; `None` for the app's own icon.
#[must_use]
pub fn style(look: Look, tint: Tint, split: &Split) -> Option<Style> {
    let plate = |fill, colour| Style {
        plate: Plate::Squircle,
        fill,
        scale: SCALE,
        colour,
        ..Style::default()
    };
    // A tile's white or grey symbol: the app's colour is its tile's.
    let app_colour = split
        .tile
        .filter(|_| symbol_colour(&split.symbol).is_none_or(neutral));
    // A symbol of one colour, whatever its own, is drawn in the light one.
    let one = flat(&split.symbol);
    let redrawn = |light: [u8; 3]| {
        if one {
            GlyphColour::Mono(light)
        } else {
            GlyphColour::Duotone(scaled(light, SHADE), light)
        }
    };
    Some(match look {
        Look::Original | Look::Auto => return None,
        Look::Dark => plate(
            Fill::Gradient(DARK_PLATE.0, DARK_PLATE.1),
            app_colour.map_or(GlyphColour::Original, |c| GlyphColour::Mono(vivid(c))),
        ),
        Look::Light => plate(
            Fill::Gradient(LIGHT_PLATE.0, LIGHT_PLATE.1),
            app_colour.map_or(GlyphColour::Original, GlyphColour::Mono),
        ),
        Look::Clear => plate(Fill::Glass(Glass::Clear), redrawn(CLEAR_SYMBOL)),
        Look::Smoked => plate(Fill::Glass(Glass::Smoked), redrawn(SMOKED_SYMBOL)),
        Look::Tinted => {
            let t = tint.clamped();
            let deep = hsl(
                t.hue / 360.0,
                t.strength * TINT_PLATE_STRENGTH,
                TINT_PLATE_LIGHT,
            );
            plate(Fill::Solid(deep), redrawn(t.at(t.brightness)))
        }
    })
}

/// `icon` in `look` (Auto as Windows is, `dark`), `side` pixels; `None`
/// for the app's own icon.
#[must_use]
pub fn draw(icon: &Canvas, look: AppLook, dark: bool, side: u32) -> Option<Canvas> {
    let look = look.clamped();
    let parts = split(icon);
    let style = style(look.look.resolved(dark), look.tint, &parts)?;
    let desktop = if dark { DARK_DESKTOP } else { LIGHT_DESKTOP };
    Some(render_over(&parts.symbol, &style, side, desktop))
}

/// How a look's card lays its samples out, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    /// A sample's side.
    pub side: u32,
    /// Between two samples.
    pub gap: u32,
    /// Around them.
    pub pad: u32,
    /// The desktop's corners.
    pub radius: f32,
    /// From the right, as a row runs in Arabic.
    pub rtl: bool,
}

/// The size of [`sheet`]'s picture of `n` samples, in pixels.
#[must_use]
pub fn size(n: u32, at: Sheet) -> (u32, u32) {
    let across = ACROSS.min(n.max(1));
    let rows = n.div_ceil(across).max(1);
    let long = |count: u32| 2 * at.pad + count * at.side + (count - 1) * at.gap;
    (long(across), long(rows))
}

/// The samples' own icons (`samples`, as [`sample`] draws them) in `look`,
/// `ACROSS` to a row, over the desktop the contrast guard measures against
/// ([`DARK_DESKTOP`]): a look's card. Glass is see-through: over a card's
/// light face it would show nothing.
#[must_use]
pub fn sheet(samples: &[Canvas], look: AppLook, dark: bool, at: Sheet) -> Canvas {
    let Sheet {
        side,
        gap,
        pad,
        radius,
        rtl,
    } = at;
    let n = samples.len() as u32;
    let across = ACROSS.min(n.max(1));
    let (width, height) = size(n, at);
    let [r, g, b] = DARK_DESKTOP;
    let desk = [r, g, b, 0xFF].repeat(width as usize * height as usize);
    let mut out =
        Canvas::from_rgba8(width, height, &desk).unwrap_or_else(|| Canvas::new(width, height));
    for (i, own) in samples.iter().enumerate() {
        let i = i as u32;
        let drawn = draw(own, look, dark, side).unwrap_or_else(|| own.resized(side, side));
        let column = if rtl {
            across - 1 - i % across
        } else {
            i % across
        };
        let x = pad + column * (side + gap);
        let y = pad + (i / across) * (side + gap);
        out.place(&drawn, x as i32, y as i32);
    }
    out.round_corners(radius);
    out
}

/// The `.ico` of `icon` in `look`, through the master (`07` P1.2); `None`
/// for the app's own icon.
#[must_use]
pub fn ico(icon: &Canvas, look: AppLook, dark: bool) -> Option<Vec<u8>> {
    let master = draw(&super::master(icon), look, dark, super::MASTER)?;
    Some(super::ico::ico(&super::ico::ladder(&master)))
}

fn srgb(c: [f32; 3]) -> [u8; 3] {
    [srgb8(c[0]), srgb8(c[1]), srgb8(c[2])]
}

fn dist_linear(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = |i: usize| a[i] - b[i];
    (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt()
}

fn dist(a: [u8; 3], b: [u8; 3]) -> f32 {
    let d = |i: usize| f32::from(a[i]) - f32::from(b[i]);
    (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt()
}

fn scaled(c: [u8; 3], k: f32) -> [u8; 3] {
    c.map(|v| (f32::from(v) * k).round().clamp(0.0, 255.0) as u8)
}

/// White, black or grey: no colour to speak of (0.1.0's measure).
fn neutral(c: [u8; 3]) -> bool {
    let (hi, lo) = (c.iter().max().unwrap_or(&0), c.iter().min().unwrap_or(&0));
    hi - lo < 40
}

/// Mostly opaque: counted as the icon's drawing.
const SOLID: f32 = 200.0 / 255.0;
/// Colours this close to a tile's (sRGB) are the tile's; this far, a
/// symbol's (0.1.0's).
const TILE: f32 = 25.0;
const SYMBOL: f32 = 50.0;

/// The colour on an icon's rim, when the icon is a tile of one colour: its
/// border band is mostly that colour and the shape fills most of its box.
/// `None` for a free-standing symbol (0.1.0's measure).
fn tile_colour(icon: &Canvas) -> Option<[u8; 3]> {
    let (w, h) = (icon.width, icon.height);
    let solid = |x: u32, y: u32| icon.at(x, y)[3] > SOLID;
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
                band.push(srgb(straight(icon.at(x, y))));
            }
        }
    }
    if band.len() < 30 {
        return None;
    }
    let median = |i: usize| {
        let mut v: Vec<u8> = band.iter().map(|c| c[i]).collect();
        v.sort_unstable();
        v[v.len() / 2]
    };
    let m = [median(0), median(1), median(2)];
    let near = band.iter().filter(|c| dist(**c, m) < 40.0).count();
    (near as f32 >= 0.7 * band.len() as f32).then_some(m)
}

/// Whether a tile of colour `tile` carries a symbol: enough of it is in
/// another colour. A plain shape of one colour (a disc, a square) has
/// nothing to show once its tile is gone, so it stays whole.
fn has_symbol(icon: &Canvas, tile: [u8; 3]) -> bool {
    let (mut solid, mut other) = (0u32, 0u32);
    for p in icon.px.iter().filter(|p| p[3] > SOLID) {
        solid += 1;
        if dist(srgb(straight(*p)), tile) >= SYMBOL {
            other += 1;
        }
    }
    other * 50 >= solid.max(1)
}

/// A symbol all of about one lightness (as `style::coloured` measures).
fn flat(symbol: &Canvas) -> bool {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in symbol.px.iter().filter(|p| p[3] > 0.5) {
        let y = luminance(straight(*p));
        lo = lo.min(y);
        hi = hi.max(y);
    }
    hi - lo <= 0.05
}

/// The mean colour of a symbol's mostly opaque parts, sRGB.
fn symbol_colour(symbol: &Canvas) -> Option<[u8; 3]> {
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for p in symbol.px.iter().filter(|p| p[3] > SOLID) {
        let c = straight(*p);
        for i in 0..3 {
            sum[i] += c[i];
        }
        n += 1.0;
    }
    (n > 0.0).then(|| srgb(sum.map(|s| s / n)))
}

/// The app's colour made bright, for its symbol on the dark plate
/// (0.1.0's): a grey tile's symbol is near white.
fn vivid(c: [u8; 3]) -> [u8; 3] {
    let (h, s, l) = to_hsl(c);
    if s < 0.15 {
        return [235, 235, 240];
    }
    hsl(h, s.max(0.75), l.max(0.55))
}

/// Hue (0–1 of the circle), saturation and lightness of an sRGB colour.
fn to_hsl(c: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let l = (hi + lo) / 2.0;
    let d = hi - lo;
    if d <= 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if hi == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

#[cfg(test)]
mod tests;
