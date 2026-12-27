//! A style: how a glyph is coloured, sized and set on its plate.

use serde::{Deserialize, Serialize};

use super::canvas::{linear_rgb, over, straight, Canvas};
use super::colour::{contrast, dominant, lighter, luminance, mean};
use super::plate::{self, Border, Fill, Paint, Plate, MARGIN};

/// The glyph's colours.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlyphColour {
    /// Its own.
    Original,
    /// One colour, sRGB: the glyph's shape alone.
    Mono([u8; 3]),
    /// Its dark parts in the first colour, its light parts in the second,
    /// sRGB.
    Duotone([u8; 3], [u8; 3]),
}

/// How a glyph is set on its plate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub plate: Plate,
    pub fill: Fill,
    pub border: Option<Border>,
    /// Inner shadow, 0–1.
    pub shadow: f32,
    /// The glyph's longer side as a part of the plate's side, 0.4–1.
    pub scale: f32,
    /// How far the glyph is moved from the middle, as parts of the side,
    /// each −0.25–0.25.
    pub offset: [f32; 2],
    /// Degrees, clockwise.
    pub rotation: f32,
    pub colour: GlyphColour,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            plate: Plate::None,
            fill: Fill::None,
            border: None,
            shadow: 0.0,
            scale: 1.0,
            offset: [0.0, 0.0],
            rotation: 0.0,
            colour: GlyphColour::Original,
        }
    }
}

/// A glyph reads on its plate at this contrast (WCAG, for shapes);
/// below it, the glyph is made lighter or darker.
pub const MIN_CONTRAST: f32 = 3.0;

/// Two lightnesses this close are about the same: neither is the darker.
const SAME: f32 = 1.25;

/// The desktop taken when its colour is not known: Windows' dark
/// background (icons sit under white names). Glass is drawn with its dark
/// tint ([`super::plate`]).
pub const DARK_DESKTOP: [u8; 3] = [0x20, 0x20, 0x20];
/// The same while Windows is light: its light taskbar.
pub const LIGHT_DESKTOP: [u8; 3] = [0xEE, 0xEE, 0xEE];

/// A desktop darker than this lifts a glyph on glass.
const DARK: f32 = 0.18;

impl Style {
    /// This style with every value inside its range.
    #[must_use]
    pub fn clamped(mut self) -> Self {
        self.shadow = self.shadow.clamp(0.0, 1.0);
        self.scale = if self.scale.is_finite() {
            self.scale.clamp(0.4, 1.0)
        } else {
            1.0
        };
        for o in &mut self.offset {
            *o = if o.is_finite() {
                o.clamp(-0.25, 0.25)
            } else {
                0.0
            };
        }
        self.rotation = if self.rotation.is_finite() {
            self.rotation.rem_euclid(360.0)
        } else {
            0.0
        };
        if let Plate::Radius(r) = &mut self.plate {
            *r = if r.is_finite() {
                r.clamp(0.0, 0.5)
            } else {
                0.0
            };
        }
        if let Some(b) = &mut self.border {
            b.width = if b.width.is_finite() {
                b.width.clamp(0.005, 0.06)
            } else {
                0.02
            };
        }
        self
    }
}

/// `glyph` in `colour`.
#[must_use]
pub fn coloured(glyph: &Canvas, colour: GlyphColour) -> Canvas {
    let mut out = glyph.clone();
    match colour {
        GlyphColour::Original => {}
        GlyphColour::Mono(c) => {
            let l = linear_rgb(c);
            for p in &mut out.px {
                *p = [l[0] * p[3], l[1] * p[3], l[2] * p[3], p[3]];
            }
        }
        GlyphColour::Duotone(dark, light) => {
            let (d, l) = (linear_rgb(dark), linear_rgb(light));
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for &p in &glyph.px {
                if p[3] > 0.5 {
                    let y = luminance(straight(p));
                    lo = lo.min(y);
                    hi = hi.max(y);
                }
            }
            let flat = hi - lo <= 0.05;
            for p in &mut out.px {
                if p[3] <= 0.0 {
                    continue;
                }
                let y = luminance(straight(*p));
                let t = if flat {
                    if y >= 0.18 {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    ((y - lo) / (hi - lo)).clamp(0.0, 1.0)
                };
                let a = p[3];
                *p = [
                    (d[0] + (l[0] - d[0]) * t) * a,
                    (d[1] + (l[1] - d[1]) * t) * a,
                    (d[2] + (l[2] - d[2]) * t) * a,
                    a,
                ];
            }
        }
    }
    out
}

/// The colour a plate shows over all its inside, laid over the desktop
/// (`desk`, linear light).
fn plate_colour(layer: &Canvas, shape: Plate, desk: [f32; 3]) -> Option<[f32; 3]> {
    let g = desk;
    let back = [g[0], g[1], g[2], 1.0];
    let side = layer.width as f32;
    let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
    for y in 0..layer.height {
        for x in 0..layer.width {
            if shape.coverage(x, y, side) >= 1.0 {
                let c = over(layer.at(x, y), back);
                sum[0] += c[0];
                sum[1] += c[1];
                sum[2] += c[2];
                n += 1.0;
            }
        }
    }
    (n > 0.0).then(|| [sum[0] / n, sum[1] / n, sum[2] / n])
}

/// How much lighter (or, below zero, darker) `glyph` must be made to
/// read at [`MIN_CONTRAST`] on `plate`: 0 when it reads already. It moves
/// further the way it already differs from the plate (lighter on glass
/// over a dark desktop, `lift`), the other way only
/// when that way cannot read; when the two are about as light, lighter
/// (a light glyph on a coloured plate, as app icons are).
#[must_use]
pub fn needed_shift(glyph: [f32; 3], plate: [f32; 3], lift: bool) -> f32 {
    let (yg, yp) = (luminance(glyph), luminance(plate));
    if contrast(yg, yp) >= MIN_CONTRAST {
        return 0.0;
    }
    let reach = |dir: f32| {
        let mut shift = 0.0;
        while shift < 1.0 {
            shift += 0.01;
            if contrast(luminance(lighter(glyph, dir * shift)), yp) >= MIN_CONTRAST {
                return Some(dir * shift);
            }
        }
        None
    };
    let first = if lift || contrast(yg, yp) < SAME || yg >= yp {
        1.0
    } else {
        -1.0
    };
    reach(first).or_else(|| reach(-first)).unwrap_or_else(|| {
        // Neither reads: the whole way to the end that reads better.
        if contrast(1.0, yp) >= contrast(0.0, yp) {
            1.0
        } else {
            -1.0
        }
    })
}

/// `glyph` made lighter or darker by `shift` (Oklab lightness), each
/// pixel's hue and alpha kept.
#[must_use]
pub fn shifted(glyph: &Canvas, shift: f32) -> Canvas {
    let mut out = glyph.clone();
    if shift == 0.0 {
        return out;
    }
    for p in &mut out.px {
        if p[3] > 0.0 {
            let c = lighter(straight(*p), shift);
            *p = [c[0] * p[3], c[1] * p[3], c[2] * p[3], p[3]];
        }
    }
    out
}

/// [`render_over`] the dark desktop.
#[must_use]
pub fn render(glyph: &Canvas, style: &Style, side: u32) -> Canvas {
    render_over(glyph, style, side, DARK_DESKTOP)
}

/// `glyph` set by `style` on a `side`-pixel square: coloured, made
/// readable on its plate as it shows over a desktop of colour `desktop`
/// (sRGB; it matters for glass), sized, turned and moved, then the border.
#[must_use]
pub fn render_over(glyph: &Canvas, style: &Style, side: u32, desktop: [u8; 3]) -> Canvas {
    let desk = linear_rgb(desktop);
    let style = style.clamped();
    let s = side as f32;
    let source = glyph
        .bounds(1.0 / 255.0)
        .map(|b| coloured(&glyph.crop(b), style.colour));
    let auto = source
        .as_ref()
        .and_then(dominant)
        .unwrap_or([0.214, 0.214, 0.214]);
    let paint = Paint {
        plate: style.plate,
        fill: style.fill,
        auto,
        shadow: style.shadow,
    };
    let plate_layer = plate::paint(&paint, side);
    let mut out = plate_layer
        .clone()
        .unwrap_or_else(|| Canvas::new(side, side));
    if let Some(mut g) = source {
        let plate_seen = plate_layer
            .as_ref()
            .and_then(|l| plate_colour(l, style.plate, desk));
        if let (Some(p), Some(gm)) = (plate_seen, mean(&g)) {
            let lift = matches!(style.fill, Fill::Glass(_)) && luminance(desk) < DARK;
            g = shifted(&g, needed_shift(gm, p, lift));
        }
        let room = s * (1.0 - 2.0 * MARGIN);
        let k = style.scale * room / g.width.max(g.height).max(1) as f32;
        let w = ((g.width as f32 * k).round() as u32).max(1);
        let h = ((g.height as f32 * k).round() as u32).max(1);
        let mut sized = g.resized(w, h);
        if style.rotation != 0.0 {
            let d = (w as f32).hypot(h as f32).ceil() as u32 + 2;
            let mut square = Canvas::new(d, d);
            square.place(&sized, ((d - w) / 2) as i32, ((d - h) / 2) as i32);
            sized = square.turned(style.rotation);
        }
        let cx = s / 2.0 + style.offset[0] * s;
        let cy = s / 2.0 + style.offset[1] * s;
        out.place(
            &sized,
            (cx - sized.width as f32 / 2.0).round() as i32,
            (cy - sized.height as f32 / 2.0).round() as i32,
        );
    }
    if let Some(b) = style
        .border
        .and_then(|b| plate::border(style.plate, &b, side))
    {
        out.place(&b, 0, 0);
    }
    out
}
