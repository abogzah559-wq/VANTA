//! A picture in linear light with premultiplied alpha, resampled with a
//! Lanczos-3 filter.
//!
//! Every step of the icon pipeline works on a [`Canvas`]: colours are
//! decoded from sRGB into linear light and multiplied by their alpha
//! before anything is filtered or laid over anything else, so an edge
//! never takes colour from the clear pixels beside it (no dark fringe)
//! and mixing two colours gives the colour light would.

use std::sync::OnceLock;

/// One pixel: red, green and blue in linear light, each already
/// multiplied by alpha, and alpha; 0–1.
pub type Px = [f32; 4];

/// A picture in linear light with premultiplied alpha, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub px: Vec<Px>,
}

/// An sRGB value, 0–1, in linear light.
#[must_use]
pub fn to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// A linear-light value, 0–1, in sRGB.
#[must_use]
pub fn to_srgb(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// An 8-bit sRGB channel in linear light.
#[must_use]
pub fn linear(c: u8) -> f32 {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0; 256];
        for (i, v) in t.iter_mut().enumerate() {
            *v = to_linear(i as f32 / 255.0);
        }
        t
    })[usize::from(c)]
}

/// A linear-light channel as an 8-bit sRGB one.
#[must_use]
pub fn srgb8(l: f32) -> u8 {
    (to_srgb(l.clamp(0.0, 1.0)) * 255.0).round() as u8
}

/// An 8-bit sRGB colour in linear light.
#[must_use]
pub fn linear_rgb(c: [u8; 3]) -> [f32; 3] {
    [linear(c[0]), linear(c[1]), linear(c[2])]
}

/// `p` as a valid premultiplied pixel: alpha 0–1, each colour 0–alpha.
/// Where a filter pushed alpha past 1, the whole pixel is scaled back, so
/// its colour stays the colour it was.
#[must_use]
pub fn valid(p: Px) -> Px {
    let p = if p[3] > 1.0 {
        let k = 1.0 / p[3];
        [p[0] * k, p[1] * k, p[2] * k, 1.0]
    } else {
        p
    };
    let a = p[3].max(0.0);
    [
        p[0].clamp(0.0, a),
        p[1].clamp(0.0, a),
        p[2].clamp(0.0, a),
        a,
    ]
}

/// `top` laid over `under`.
#[must_use]
pub fn over(top: Px, under: Px) -> Px {
    let k = 1.0 - top[3];
    [
        top[0] + under[0] * k,
        top[1] + under[1] * k,
        top[2] + under[2] * k,
        top[3] + under[3] * k,
    ]
}

/// A pixel's colour without its alpha, linear light; black when clear.
#[must_use]
pub fn straight(p: Px) -> [f32; 3] {
    if p[3] <= 1e-6 {
        [0.0; 3]
    } else {
        [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
    }
}

/// The Lanczos-3 kernel.
fn lanczos3(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-6 {
        1.0
    } else if x >= 3.0 {
        0.0
    } else {
        let px = std::f32::consts::PI * x;
        3.0 * px.sin() * (px / 3.0).sin() / (px * px)
    }
}

/// The source pixels one output pixel takes and how much of each, and
/// those under the filter's middle lobe (`near`, as offsets from `start`).
struct Taps {
    start: usize,
    weights: Vec<f32>,
    near: (usize, usize),
}

/// `acc` kept within what the pixels `near` it hold: the filter's outer
/// lobes would otherwise ring round an edge (a faint halo outside it, a
/// brighter band inside).
fn unrung(mut acc: Px, near: &[Px]) -> Px {
    for k in 0..4 {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in near {
            lo = lo.min(p[k]);
            hi = hi.max(p[k]);
        }
        if lo <= hi {
            acc[k] = acc[k].clamp(lo, hi);
        }
    }
    acc
}

/// The taps of each of `dst` pixels made from `src`, the filter widened
/// by the scale when making smaller; weights cut at the picture's edge
/// are shared out among the rest.
fn taps(src: u32, dst: u32) -> Vec<Taps> {
    let scale = src as f32 / dst as f32;
    let widen = scale.max(1.0);
    let support = 3.0 * widen;
    (0..dst)
        .map(|i| {
            let centre = (i as f32 + 0.5) * scale;
            let lo = (centre - support).floor().max(0.0) as usize;
            let hi = ((centre + support).ceil() as usize).min(src as usize);
            let mut weights: Vec<f32> = (lo..hi)
                .map(|j| lanczos3((j as f32 + 0.5 - centre) / widen))
                .collect();
            let middle = |j: usize| ((j as f32 + 0.5 - centre) / widen).abs() < 1.0;
            let first = (lo..hi).position(middle).unwrap_or(0);
            let last = (lo..hi).rposition(middle).map_or(first, |i| i + 1);
            let sum: f32 = weights.iter().sum();
            if sum.abs() > 1e-6 {
                for w in &mut weights {
                    *w /= sum;
                }
            }
            Taps {
                start: lo,
                weights,
                near: (first, last.max(first + 1).min(hi - lo)),
            }
        })
        .collect()
}

impl Canvas {
    /// A clear picture.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            px: vec![[0.0; 4]; width as usize * height as usize],
        }
    }

    /// From 8-bit sRGB RGBA with straight alpha; `None` when the size and
    /// the bytes disagree.
    #[must_use]
    pub fn from_rgba8(width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        if rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        let px = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let a = f32::from(c[3]) / 255.0;
                [linear(c[0]) * a, linear(c[1]) * a, linear(c[2]) * a, a]
            })
            .collect();
        Some(Self { width, height, px })
    }

    /// From 8-bit sRGB BGRA with premultiplied alpha, as the shell gives an
    /// icon; `None` when the size and the bytes disagree.
    #[must_use]
    pub fn from_bgra8_premultiplied(width: u32, height: u32, bgra: &[u8]) -> Option<Self> {
        if bgra.len() != width as usize * height as usize * 4 {
            return None;
        }
        let px = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                let a8 = c[3];
                if a8 == 0 {
                    return [0.0; 4];
                }
                let a = f32::from(a8) / 255.0;
                let un = |v: u8| to_linear((f32::from(v.min(a8)) / f32::from(a8)).min(1.0)) * a;
                [un(c[2]), un(c[1]), un(c[0]), a]
            })
            .collect();
        Some(Self { width, height, px })
    }

    /// As 8-bit sRGB RGBA with straight alpha.
    #[must_use]
    pub fn to_rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for &p in &self.px {
            let a = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let c = straight(p);
            out.extend_from_slice(&[srgb8(c[0]), srgb8(c[1]), srgb8(c[2]), a]);
        }
        out
    }

    /// As 8-bit sRGB BGRA with premultiplied alpha, as the toolkit draws a
    /// picture (and the shell gives one: [`Canvas::from_bgra8_premultiplied`]).
    #[must_use]
    pub fn to_bgra8_premultiplied(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for &p in &self.px {
            let a = p[3].clamp(0.0, 1.0);
            let a8 = (a * 255.0).round() as u8;
            if a8 == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let c = straight(p).map(|v| (f32::from(srgb8(v)) * a).round().min(f32::from(a8)) as u8);
            out.extend_from_slice(&[c[2], c[1], c[0], a8]);
        }
        out
    }

    /// The pixel at (`x`, `y`).
    #[must_use]
    pub fn at(&self, x: u32, y: u32) -> Px {
        self.px[y as usize * self.width as usize + x as usize]
    }

    /// This picture at `width` × `height`, resampled with Lanczos-3 in
    /// linear light on premultiplied pixels, without ringing ([`unrung`]).
    #[must_use]
    pub fn resized(&self, width: u32, height: u32) -> Canvas {
        if width == self.width && height == self.height {
            return self.clone();
        }
        let width = width.max(1);
        let height = height.max(1);
        let (sw, sh, dw) = (self.width as usize, self.height as usize, width as usize);
        let tx = taps(self.width, width);
        let mut mid = vec![[0.0f32; 4]; dw * sh];
        for y in 0..sh {
            let row = &self.px[y * sw..(y + 1) * sw];
            for (o, t) in mid[y * dw..(y + 1) * dw].iter_mut().zip(&tx) {
                let mut acc = [0.0f32; 4];
                let taken = &row[t.start..t.start + t.weights.len()];
                for (p, &w) in taken.iter().zip(&t.weights) {
                    acc[0] += p[0] * w;
                    acc[1] += p[1] * w;
                    acc[2] += p[2] * w;
                    acc[3] += p[3] * w;
                }
                *o = unrung(acc, &taken[t.near.0..t.near.1]);
            }
        }
        let ty = taps(self.height, height);
        let mut px = vec![[0.0f32; 4]; dw * height as usize];
        let mut near = Vec::new();
        for (out, t) in px.chunks_exact_mut(dw).zip(&ty) {
            for (k, &w) in t.weights.iter().enumerate() {
                let src = &mid[(t.start + k) * dw..(t.start + k + 1) * dw];
                for (o, p) in out.iter_mut().zip(src) {
                    o[0] += p[0] * w;
                    o[1] += p[1] * w;
                    o[2] += p[2] * w;
                    o[3] += p[3] * w;
                }
            }
            for (x, o) in out.iter_mut().enumerate() {
                near.clear();
                near.extend((t.near.0..t.near.1).map(|k| mid[(t.start + k) * dw + x]));
                *o = valid(unrung(*o, &near));
            }
        }
        Canvas { width, height, px }
    }

    /// The smallest box holding every pixel whose alpha passes `min`:
    /// `[x0, y0, x1, y1]`, ends excluded; `None` when there is none.
    #[must_use]
    pub fn bounds(&self, min: f32) -> Option<[u32; 4]> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                if self.at(x, y)[3] > min {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        (x0 < x1).then_some([x0, y0, x1, y1])
    }

    /// The part `[x0, y0, x1, y1]` (ends excluded) of this picture.
    #[must_use]
    pub fn crop(&self, b: [u32; 4]) -> Canvas {
        let (w, h) = (b[2].saturating_sub(b[0]), b[3].saturating_sub(b[1]));
        let mut out = Canvas::new(w, h);
        for y in 0..h {
            let from = (b[1] + y) as usize * self.width as usize + b[0] as usize;
            out.px[(y * w) as usize..((y + 1) * w) as usize]
                .copy_from_slice(&self.px[from..from + w as usize]);
        }
        out
    }

    /// `top` laid over this picture with its corner at (`x`, `y`).
    pub fn place(&mut self, top: &Canvas, x: i32, y: i32) {
        for ty in 0..top.height as i32 {
            let dy = y + ty;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            for tx in 0..top.width as i32 {
                let dx = x + tx;
                if dx < 0 || dx >= self.width as i32 {
                    continue;
                }
                let t = top.px[(ty * top.width as i32 + tx) as usize];
                if t[3] <= 0.0 {
                    continue;
                }
                let i = (dy * self.width as i32 + dx) as usize;
                self.px[i] = over(t, self.px[i]);
            }
        }
    }

    /// Its corners rounded to `r` pixels: outside the arcs clear, on them
    /// as much as the arc covers (the pixel's middle `r` from the arc's
    /// centre is half).
    pub fn round_corners(&mut self, r: f32) {
        let r = r.clamp(0.0, self.width.min(self.height) as f32 / 2.0);
        if r <= 0.0 {
            return;
        }
        let (w, h) = (self.width as f32, self.height as f32);
        for y in 0..self.height {
            for x in 0..self.width {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let dx = (r - px).max(px - (w - r));
                let dy = (r - py).max(py - (h - r));
                if dx <= 0.0 || dy <= 0.0 {
                    continue;
                }
                let keep = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                let i = (y * self.width + x) as usize;
                self.px[i] = self.px[i].map(|c| c * keep);
            }
        }
    }

    /// This picture made to fit a `side`-pixel square, centred, its shape
    /// kept.
    #[must_use]
    pub fn fitted(&self, side: u32) -> Canvas {
        let long = self.width.max(self.height).max(1) as f32;
        let k = side as f32 / long;
        let w = ((self.width as f32 * k).round() as u32).clamp(1, side);
        let h = ((self.height as f32 * k).round() as u32).clamp(1, side);
        let small = self.resized(w, h);
        let mut out = Canvas::new(side, side);
        out.place(&small, ((side - w) / 2) as i32, ((side - h) / 2) as i32);
        out
    }

    /// This picture turned by `degrees` (clockwise) about its centre on a
    /// canvas of the same size, each pixel read through Lanczos-3.
    #[must_use]
    pub fn turned(&self, degrees: f32) -> Canvas {
        if degrees.rem_euclid(360.0) < 1e-3 {
            return self.clone();
        }
        let (s, c) = degrees.to_radians().sin_cos();
        let (w, h) = (self.width as i32, self.height as i32);
        let (cx, cy) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let mut out = Canvas::new(self.width, self.height);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Where this pixel was before the turn.
                let sx = c * dx + s * dy + cx - 0.5;
                let sy = -s * dx + c * dy + cy - 0.5;
                let (fx, fy) = (sx.floor() as i32, sy.floor() as i32);
                let mut acc = [0.0f32; 4];
                for j in fy - 2..=fy + 3 {
                    if j < 0 || j >= h {
                        continue;
                    }
                    let wy = lanczos3(sy - j as f32);
                    for i in fx - 2..=fx + 3 {
                        if i < 0 || i >= w {
                            continue;
                        }
                        let wgt = wy * lanczos3(sx - i as f32);
                        let p = self.px[(j * w + i) as usize];
                        acc[0] += p[0] * wgt;
                        acc[1] += p[1] * wgt;
                        acc[2] += p[2] * wgt;
                        acc[3] += p[3] * wgt;
                    }
                }
                // Past the source's edge the source is clear.
                let mut near = [[0.0f32; 4]; 4];
                for (k, n) in near.iter_mut().enumerate() {
                    let (i, j) = (fx + (k % 2) as i32, fy + (k / 2) as i32);
                    if (0..w).contains(&i) && (0..h).contains(&j) {
                        *n = self.px[(j * w + i) as usize];
                    }
                }
                out.px[(y * w + x) as usize] = valid(unrung(acc, &near));
            }
        }
        out
    }
}
