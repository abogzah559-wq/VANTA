//! What the editor of one app's icon does to a picture (`07` P1.3).
//!
//! - [`without_background`]: from each corner, the pixels joined to it
//!   whose colour is within a tolerance of that corner's are cleared
//!   (Oklab distance), the kept edge beside them softened over one pixel.
//! - [`erased`]: round dabs of a brush cleared by hand.
//! - [`sized_to`]: an icon scaled about its middle so it looks as large as
//!   the icons beside it: its visual size ([`visual_size`]) made theirs.
//! - [`preview`]: the icon where it shows: on three desktops and on the
//!   taskbar.

use super::canvas::{linear_rgb, straight, Canvas};
use super::colour::oklab;

/// The Oklab distance a tolerance of 100 % reaches: black to mid grey.
const REACH: f32 = 0.6;

/// Over this much more distance a kept pixel beside a cleared one goes
/// from cleared to kept: its edge, part background, is softened.
const SOFT: f32 = 0.08;

/// A pixel this clear is background whatever its colour.
const CLEAR: f32 = 0.05;

/// `picture` with its background cleared from its corners: the pixels
/// joined to a corner whose colour is within `tolerance` (0–1) of that
/// corner's. A clear corner has no background to clear.
#[must_use]
pub fn without_background(picture: &Canvas, tolerance: f32) -> Canvas {
    let (w, h) = (picture.width as usize, picture.height as usize);
    if w == 0 || h == 0 {
        return picture.clone();
    }
    let limit = tolerance.clamp(0.0, 1.0) * REACH;
    // Each pixel's distance from the background it is joined to.
    let mut far = vec![f32::INFINITY; w * h];
    let mut cleared = vec![false; w * h];
    let corners = [0, w - 1, (h - 1) * w, h * w - 1];
    for &start in &corners {
        let p = picture.px[start];
        if p[3] < 0.5 {
            continue;
        }
        let under = oklab(straight(p));
        let distance = |i: usize| {
            let q = picture.px[i];
            if q[3] <= CLEAR {
                return 0.0;
            }
            let lab = oklab(straight(q));
            ((lab[0] - under[0]).powi(2)
                + (lab[1] - under[1]).powi(2)
                + (lab[2] - under[2]).powi(2))
            .sqrt()
        };
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            if cleared[i] {
                continue;
            }
            let d = distance(i);
            far[i] = far[i].min(d);
            if d > limit {
                continue;
            }
            cleared[i] = true;
            let (x, y) = (i % w, i / w);
            if x > 0 {
                stack.push(i - 1);
            }
            if x + 1 < w {
                stack.push(i + 1);
            }
            if y > 0 {
                stack.push(i - w);
            }
            if y + 1 < h {
                stack.push(i + w);
            }
        }
    }
    let mut out = picture.clone();
    for (i, p) in out.px.iter_mut().enumerate() {
        if cleared[i] {
            *p = [0.0; 4];
        } else if far[i].is_finite() {
            // Beside the background: as much kept as it is far from it.
            let keep = ((far[i] - limit) / SOFT).clamp(0.0, 1.0);
            *p = p.map(|c| c * keep);
        }
    }
    out
}

/// A dab of the brush: its middle and radius as parts of the picture's
/// side (its longer one), so it stays where it was at any size.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

/// `picture` with `dabs` cleared, each one's edge soft over one pixel.
#[must_use]
pub fn erased(picture: &Canvas, dabs: &[Dab]) -> Canvas {
    let mut out = picture.clone();
    let side = picture.width.max(picture.height) as f32;
    let (w, h) = (picture.width as i64, picture.height as i64);
    for d in dabs {
        let (cx, cy, r) = (d.x * side, d.y * side, (d.r * side).max(0.5));
        let x0 = ((cx - r - 1.0).floor() as i64).max(0);
        let x1 = ((cx + r + 1.0).ceil() as i64).min(w);
        let y0 = ((cy - r - 1.0).floor() as i64).max(0);
        let y1 = ((cy + r + 1.0).ceil() as i64).min(h);
        for y in y0..y1 {
            for x in x0..x1 {
                let dist = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                let cover = (r - dist + 0.5).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let i = (y * w + x) as usize;
                    out.px[i] = out.px[i].map(|c| c * (1.0 - cover));
                }
            }
        }
    }
    out
}

/// How large `icon` looks: the square root of how much of its square it
/// covers (alpha summed over its area), 0–1.
#[must_use]
pub fn visual_size(icon: &Canvas) -> f32 {
    let area = (icon.width as f32 * icon.height as f32).max(1.0);
    (icon.px.iter().map(|p| p[3]).sum::<f32>() / area).sqrt()
}

/// The middle of `icons`' visual sizes; `None` for none that covers
/// anything.
#[must_use]
pub fn median_size(icons: &[Canvas]) -> Option<f32> {
    let mut sizes: Vec<f32> = icons.iter().map(visual_size).filter(|s| *s > 0.0).collect();
    sizes.sort_unstable_by(f32::total_cmp);
    sizes.get(sizes.len() / 2).copied()
}

/// `icon` scaled about its middle so its visual size is `target`, as far
/// as its square holds it.
#[must_use]
pub fn sized_to(icon: &Canvas, target: f32) -> Canvas {
    let now = visual_size(icon);
    let Some(b) = icon.bounds(1.0 / 255.0) else {
        return icon.clone();
    };
    if now <= 0.0 || target <= 0.0 {
        return icon.clone();
    }
    let (w, h) = (icon.width as f32, icon.height as f32);
    // How far it reaches from the middle, each way.
    let reach_x = (w / 2.0 - b[0] as f32).max(b[2] as f32 - w / 2.0);
    let reach_y = (h / 2.0 - b[1] as f32).max(b[3] as f32 - h / 2.0);
    let room = (w / 2.0 / reach_x.max(1.0)).min(h / 2.0 / reach_y.max(1.0));
    let k = (target / now).min(room);
    if (k - 1.0).abs() < 0.01 {
        return icon.clone();
    }
    let (sw, sh) = (
        ((w * k).round() as u32).max(1),
        ((h * k).round() as u32).max(1),
    );
    let small = icon.resized(sw, sh);
    let mut out = Canvas::new(icon.width, icon.height);
    out.place(
        &small,
        ((w - sw as f32) / 2.0).round() as i32,
        ((h - sh as f32) / 2.0).round() as i32,
    );
    out
}

/// Windows' dark and light backgrounds (WinUI's solid background bases):
/// the first two desktops.
pub const DARK_DESK: [u8; 3] = [0x20, 0x20, 0x20];
pub const LIGHT_DESK: [u8; 3] = [0xF3, 0xF3, 0xF3];
/// The taskbar, dark and light (WinUI's secondary solid backgrounds).
pub const DARK_BAR: [u8; 3] = [0x1C, 0x1C, 0x1C];
pub const LIGHT_BAR: [u8; 3] = [0xEE, 0xEE, 0xEE];

/// The preview's parts, pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub width: u32,
    pub height: u32,
    /// The taskbar's height.
    pub bar: u32,
    /// A taskbar button's width: one icon's room.
    pub button: u32,
    /// Its corners.
    pub radius: f32,
    /// From the right, as Arabic runs: the desktops' order and the
    /// taskbar's icons.
    pub rtl: bool,
    /// The taskbar as Windows is: light.
    pub light_bar: bool,
}

impl Stage {
    /// One desktop's size.
    #[must_use]
    pub fn desk(&self) -> (u32, u32) {
        (self.width / 3, self.height.saturating_sub(self.bar))
    }
}

/// The preview: `big` (the icon at a desktop's size) in the middle of
/// three desktops side by side, dark, light and `wall` (the wallpaper's
/// middle, a desktop's size; its colour `wall_colour` when there is no
/// picture), and under them the taskbar with `small` (the icon at the
/// taskbar's size) between `beside`.
#[must_use]
pub fn preview(
    big: &Canvas,
    small: &Canvas,
    beside: [&Canvas; 2],
    wall: Option<&Canvas>,
    wall_colour: [u8; 3],
    at: Stage,
) -> Canvas {
    let mut out = Canvas::new(at.width, at.height);
    let (dw, dh) = at.desk();
    let fill = |c: &mut Canvas, x0: u32, y0: u32, x1: u32, y1: u32, rgb: [u8; 3]| {
        let l = linear_rgb(rgb);
        for y in y0..y1.min(c.height) {
            for x in x0..x1.min(c.width) {
                let i = (y * c.width + x) as usize;
                c.px[i] = [l[0], l[1], l[2], 1.0];
            }
        }
    };
    for k in 0..3u32 {
        let column = if at.rtl { 2 - k } else { k };
        let x0 = column * dw;
        // The last column takes what dividing by three leaves.
        let x1 = if column == 2 { at.width } else { x0 + dw };
        match k {
            0 => fill(&mut out, x0, 0, x1, dh, DARK_DESK),
            1 => fill(&mut out, x0, 0, x1, dh, LIGHT_DESK),
            _ => match wall {
                Some(picture) => {
                    fill(&mut out, x0, 0, x1, dh, wall_colour);
                    out.place(picture, x0 as i32, 0);
                }
                None => fill(&mut out, x0, 0, x1, dh, wall_colour),
            },
        }
        let x = x0 + (x1 - x0).saturating_sub(big.width) / 2;
        let y = dh.saturating_sub(big.height) / 2;
        out.place(big, x as i32, y as i32);
    }
    let bar = if at.light_bar { LIGHT_BAR } else { DARK_BAR };
    fill(&mut out, 0, dh, at.width, at.height, bar);
    let row = [beside[0], small, beside[1]];
    let start = at.width.saturating_sub(3 * at.button) / 2;
    for (k, icon) in row.iter().enumerate() {
        let k = k as u32;
        let slot = if at.rtl { 2 - k } else { k };
        let x = start + slot * at.button + at.button.saturating_sub(icon.width) / 2;
        let y = dh + at.bar.saturating_sub(icon.height) / 2;
        out.place(icon, x as i32, y as i32);
    }
    out.round_corners(at.radius);
    out
}

#[cfg(test)]
mod tests;

/// The squares under a picture where it is clear: light grey and white,
/// as an image editor shows them.
const CHECKS: [[u8; 3]; 2] = [[0xCC, 0xCC, 0xCC], [0xFF, 0xFF, 0xFF]];

/// A checkerboard of `cell`-pixel squares, `side` pixels: what shows
/// through where a picture is clear.
#[must_use]
pub fn checkerboard(side: u32, cell: u32) -> Canvas {
    let [a, b] = CHECKS.map(linear_rgb);
    let cell = cell.max(1);
    let mut c = Canvas::new(side, side);
    for y in 0..side {
        for x in 0..side {
            let k = if (x / cell + y / cell).is_multiple_of(2) {
                a
            } else {
                b
            };
            c.px[(y * side + x) as usize] = [k[0], k[1], k[2], 1.0];
        }
    }
    c
}
