//! Plates: the shape an icon's glyph sits on and what fills it.
//!
//! A plate's edge is drawn from its signed distance: each pixel is
//! covered as far as the shape reaches into it, so the edge is smooth at
//! any size without a fringe of another colour.

use serde::{Deserialize, Serialize};
use vanta_ui::tokens::glass::{
    Edge, Highlight, Recipe, CLEAR, FROSTED, LENS_BAND, LENS_LIGHT, LIQUID, SATIN, SMOKED,
};
use vanta_ui::tokens::Color;

use super::canvas::{linear_rgb, over, to_linear, valid, Canvas, Px};

/// The plate leaves this much of the side clear on each side, as
/// Windows' own icons do.
pub const MARGIN: f32 = 0.03;

/// A rounded square's corner radius, as a part of the plate's side.
pub const ROUNDED: f32 = 0.2;

/// The shape under the glyph.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plate {
    /// No plate: the glyph stands free.
    None,
    /// A superellipse, as a phone's icons.
    Squircle,
    /// A square with round corners ([`ROUNDED`]).
    Rounded,
    Circle,
    /// A hexagon with slightly rounded corners.
    Hex,
    /// A square with corners of this radius, as a part of the plate's
    /// side: 0 square, 0.5 a circle.
    Radius(f32),
}

/// What fills a plate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// Nothing: only the border, if any, shows the plate.
    None,
    /// One colour, sRGB.
    Solid([u8; 3]),
    /// From the first colour at the top to the second at the bottom, sRGB.
    Gradient([u8; 3], [u8; 3]),
    /// One of the five glass looks, drawn as a still picture.
    Glass(Glass),
    /// The colour the glyph is mostly painted in.
    Auto,
}

/// The five glass looks (`02` §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Glass {
    Clear,
    Frosted,
    Liquid,
    Satin,
    Smoked,
}

impl Glass {
    pub const ALL: [Glass; 5] = [
        Glass::Clear,
        Glass::Frosted,
        Glass::Liquid,
        Glass::Satin,
        Glass::Smoked,
    ];

    /// The look's material as the toolkit draws it.
    #[must_use]
    pub fn recipe(self) -> &'static Recipe {
        match self {
            Glass::Clear => &CLEAR,
            Glass::Frosted => &FROSTED,
            Glass::Liquid => &LIQUID,
            Glass::Satin => &SATIN,
            Glass::Smoked => &SMOKED,
        }
    }
}

/// A line along the inside of the plate's edge.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Border {
    /// As a part of the side, 0.005–0.06.
    pub width: f32,
    /// sRGB and alpha.
    pub colour: [u8; 4],
}

/// The signed distance of a rounded box: `(x, y)` from its centre (both
/// ≥ 0), `half` its half side, `r` its corners' radius.
fn rounded_box(x: f32, y: f32, half: f32, r: f32) -> f32 {
    let (qx, qy) = (x - (half - r), y - (half - r));
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// The signed distance of a hexagon with flat top and bottom `r` from
/// its centre (after Inigo Quilez's).
fn hexagon(x: f32, y: f32, r: f32) -> f32 {
    const K: (f32, f32, f32) = (-0.866_025_4, 0.5, 0.577_350_3);
    let (mut x, mut y) = (x.abs(), y.abs());
    let d = 2.0 * (K.0 * x + K.1 * y).min(0.0);
    x -= d * K.0;
    y -= d * K.1;
    let x = x - x.clamp(-K.2 * r, K.2 * r);
    let y = y - r;
    x.hypot(y) * y.signum()
}

impl Plate {
    /// The signed distance, pixels, from the plate's edge (negative
    /// inside) at the point (`x`, `y`) of a `side`-pixel square; far
    /// outside for no plate.
    #[must_use]
    pub fn distance(self, x: f32, y: f32, side: f32) -> f32 {
        let half = side * (0.5 - MARGIN);
        let (px, py) = ((x - side / 2.0).abs(), (y - side / 2.0).abs());
        match self {
            Plate::None => f32::MAX,
            Plate::Circle => px.hypot(py) - half,
            Plate::Squircle => {
                let (u, v) = (px / half, py / half);
                let f = (u.powi(5) + v.powi(5)).powf(0.2);
                if f < 1e-6 {
                    return -half;
                }
                // Divided by the slope, so the edge is as soft all round.
                let slope = (u.powi(8) + v.powi(8)).sqrt() / f.powi(4);
                (f - 1.0) * half / slope.max(0.5)
            }
            Plate::Rounded => rounded_box(px, py, half, half * 2.0 * ROUNDED),
            Plate::Radius(r) => rounded_box(px, py, half, half * 2.0 * r.clamp(0.0, 0.5)),
            Plate::Hex => {
                // Corners to the sides reach the margin; corners rounded.
                let round = half * 0.08;
                hexagon(px, py, half * 0.866_025_4 - round) - round
            }
        }
    }

    /// How much of the pixel at (`x`, `y`) the plate covers, 0–1.
    #[must_use]
    pub fn coverage(self, x: u32, y: u32, side: f32) -> f32 {
        cover(self.distance(x as f32 + 0.5, y as f32 + 0.5, side))
    }
}

/// How much a pixel whose centre lies `d` pixels from an edge (negative
/// inside) is covered.
fn cover(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// A colour of the toolkit (sRGB and alpha) as a premultiplied pixel.
fn token_px(c: Color) -> Px {
    let a = c.a.clamp(0.0, 1.0);
    [
        to_linear(c.r.clamp(0.0, 1.0)) * a,
        to_linear(c.g.clamp(0.0, 1.0)) * a,
        to_linear(c.b.clamp(0.0, 1.0)) * a,
        a,
    ]
}

/// `p` with its alpha (and colours) times `k`.
fn scaled(p: Px, k: f32) -> Px {
    [p[0] * k, p[1] * k, p[2] * k, p[3] * k]
}

/// A steady grain, -1–1, for the pixel at (`x`, `y`).
fn grain(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 32_767.5 - 1.0
}

/// How the plate is painted.
#[derive(Clone, Copy, Debug)]
pub struct Paint {
    pub plate: Plate,
    pub fill: Fill,
    /// The colour [`Fill::Auto`] stands for, linear light.
    pub auto: [f32; 3],
    /// Inner shadow, 0–1.
    pub shadow: f32,
}

/// The plate drawn on a clear `side`-pixel square: the fill (a glass
/// look with its edge and highlight) and the inner shadow. `None` when
/// nothing is drawn.
#[must_use]
pub fn paint(p: &Paint, side: u32) -> Option<Canvas> {
    if p.plate == Plate::None || p.fill == Fill::None {
        return None;
    }
    let s = side as f32;
    let half = s * (0.5 - MARGIN);
    let (top, height) = (s / 2.0 - half, 2.0 * half);
    let recipe = match p.fill {
        Fill::Glass(g) => Some(g.recipe()),
        _ => None,
    };
    // An edge of the material is this wide, the shadow falls this far.
    let edge = s / 40.0;
    let (drop, blur) = (s * 0.02, s * 0.06);
    let mut out = Canvas::new(side, side);
    for y in 0..side {
        let fy = y as f32 + 0.5;
        let t = ((fy - top) / height).clamp(0.0, 1.0);
        for x in 0..side {
            let fx = x as f32 + 0.5;
            let d = p.plate.distance(fx, fy, s);
            let c = cover(d);
            if c <= 0.0 {
                continue;
            }
            let mut px = match (p.fill, recipe) {
                (Fill::Solid(rgb), _) => {
                    let l = linear_rgb(rgb);
                    [l[0], l[1], l[2], 1.0]
                }
                (Fill::Gradient(a, b), _) => {
                    let (a, b) = (linear_rgb(a), linear_rgb(b));
                    let m = |i: usize| a[i] + (b[i] - a[i]) * t;
                    [m(0), m(1), m(2), 1.0]
                }
                (Fill::Auto, _) => [p.auto[0], p.auto[1], p.auto[2], 1.0],
                (Fill::Glass(_), Some(r)) => glass(r, x, y, fx, fy, d, t, s, edge),
                _ => [0.0; 4],
            };
            if p.shadow > 0.0 {
                // The plate moved down: what it no longer covers, softly,
                // is in shadow.
                let inside = -p.plate.distance(fx, fy - drop, s);
                let k = 1.0 - (inside / blur).clamp(0.0, 1.0);
                let shade = [0.0, 0.0, 0.0, 0.45 * p.shadow * k * k];
                px = over(shade, px);
            }
            out.px[(y * side + x) as usize] = valid(scaled(px, c));
        }
    }
    Some(out)
}

/// A pixel of a glass plate: the tint with its grain, the edge and the
/// highlight. `d` is the pixel's distance from the edge, `t` how far down
/// the plate it is (0–1).
#[allow(clippy::too_many_arguments)]
fn glass(r: &Recipe, x: u32, y: u32, fx: f32, fy: f32, d: f32, t: f32, s: f32, edge: f32) -> Px {
    // The dark theme's tint: icons sit on the desktop, under white names.
    let mut px = token_px(r.tint.dark);
    if r.noise > 0.0 && px[3] > 0.0 {
        let n = grain(x, y) * r.noise * px[3];
        px[0] = (px[0] + n).clamp(0.0, px[3]);
        px[1] = (px[1] + n).clamp(0.0, px[3]);
        px[2] = (px[2] + n).clamp(0.0, px[3]);
    }
    // Bands inside the edge: 0–1 how far a pixel lies in [from, to]
    // pixels inside it.
    let band = |from: f32, to: f32| (cover(d + from) - cover(d + to)).clamp(0.0, 1.0);
    match r.edge {
        Edge::Gradient { top, bottom } => {
            let mix = |a: f32, b: f32| a + (b - a) * t;
            let c = Color {
                r: mix(top.r, bottom.r),
                g: mix(top.g, bottom.g),
                b: mix(top.b, bottom.b),
                a: mix(top.a, bottom.a),
            };
            px = over(scaled(token_px(c), band(0.0, edge)), px);
        }
        Edge::Even(c) => px = over(scaled(token_px(c), band(0.0, edge)), px),
        Edge::Double { outer, inner } => {
            px = over(scaled(token_px(outer), band(0.0, edge)), px);
            px = over(scaled(token_px(inner), band(edge, 2.0 * edge)), px);
        }
    }
    let (nx, ny) = {
        let (dx, dy) = (fx - s / 2.0, fy - s / 2.0);
        let l = dx.hypot(dy).max(1e-3);
        (dx / l, dy / l)
    };
    match r.highlight {
        Highlight::None => {}
        Highlight::Arc(c) => {
            // Brightest where the edge faces up and to the left.
            let facing = ((-nx - ny) / std::f32::consts::SQRT_2).max(0.0).powi(6);
            px = over(
                scaled(token_px(c), band(edge * 0.5, edge * 2.0) * facing),
                px,
            );
        }
        Highlight::Glow(c) => {
            let k = (1.0 - t / 0.25).clamp(0.0, 1.0);
            px = over(scaled(token_px(c), k * k), px);
        }
        Highlight::Line(c) => {
            let up = (-ny).max(0.0).powi(4);
            px = over(scaled(token_px(c), band(edge, 2.0 * edge) * up), px);
        }
        Highlight::Lens => {
            let width = s * LENS_BAND / 48.0;
            // White at this alpha, premultiplied.
            px = over(scaled([LENS_LIGHT; 4], band(0.0, width)), px);
        }
    }
    px
}

/// The border drawn on a clear `side`-pixel square, `None` without one.
#[must_use]
pub fn border(plate: Plate, b: &Border, side: u32) -> Option<Canvas> {
    if plate == Plate::None || b.colour[3] == 0 {
        return None;
    }
    let s = side as f32;
    let w = (b.width.clamp(0.005, 0.06) * s).max(1.0);
    let a = f32::from(b.colour[3]) / 255.0;
    let l = linear_rgb([b.colour[0], b.colour[1], b.colour[2]]);
    let mut out = Canvas::new(side, side);
    for y in 0..side {
        for x in 0..side {
            let d = plate.distance(x as f32 + 0.5, y as f32 + 0.5, s);
            let k = (cover(d) - cover(d + w)).clamp(0.0, 1.0) * a;
            if k > 0.0 {
                out.px[(y * side + x) as usize] = [l[0] * k, l[1] * k, l[2] * k, k];
            }
        }
    }
    Some(out)
}
