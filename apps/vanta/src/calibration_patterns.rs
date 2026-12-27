//! The calibration's test pictures (`07` P4), drawn in the screen's own
//! pixels: a pattern of single-pixel lines only works one to one. They are
//! 0.1.0's Lagom-style patterns: squares just above black and just below
//! white, the gamma chart, colour steps, fine lines, smooth ramps and
//! neutral greys.
//!
//! For each test there are two small examples, "right" and "wrong": the
//! same pattern as a screen set right and as one with the fault the test
//! looks for, each with a mark round the place to look at (`02`'s OK and
//! danger colours). Numbers are drawn with a 5 × 7 pixel figure set, as
//! a test chart has them.

use crate::calibration::Test;

/// An opaque picture, rows of blue, green, red, alpha bytes (what the
/// toolkit's `Pixels` takes: opaque, so premultiplied as it is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Where the pattern goes on the screen: the part the wizard's card leaves
/// (left, top, width, height in pixels).
pub type Area = (u32, u32, u32, u32);

/// `02`'s OK and danger colours, for the examples' marks.
const OK: [u8; 3] = [0x3D, 0xD6, 0x8C];
const DANGER: [u8; 3] = [0xF2, 0x55, 0x5A];

impl Canvas {
    pub fn new(width: u32, height: u32, rgb: [u8; 3]) -> Self {
        let px = [rgb[2], rgb[1], rgb[0], 255];
        Self {
            width,
            height,
            bgra: px.repeat((width * height) as usize),
        }
    }

    /// The colour at `(x, y)`, red, green, blue.
    pub fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.bgra[i + 2], self.bgra[i + 1], self.bgra[i]]
    }

    /// Fills the rectangle, clipped to the picture.
    pub fn fill(&mut self, x: i64, y: i64, w: i64, h: i64, rgb: [u8; 3]) {
        let (x0, y0) = (x.max(0), y.max(0));
        let x1 = (x + w).min(i64::from(self.width));
        let y1 = (y + h).min(i64::from(self.height));
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = ((yy as u32 * self.width + xx as u32) * 4) as usize;
                self.bgra[i] = rgb[2];
                self.bgra[i + 1] = rgb[1];
                self.bgra[i + 2] = rgb[0];
                self.bgra[i + 3] = 255;
            }
        }
    }

    /// A frame `t` pixels thick round the rectangle.
    fn frame(&mut self, x: i64, y: i64, w: i64, h: i64, t: i64, rgb: [u8; 3]) {
        self.fill(x - t, y - t, w + 2 * t, t, rgb);
        self.fill(x - t, y + h, w + 2 * t, t, rgb);
        self.fill(x - t, y, t, h, rgb);
        self.fill(x + w, y, t, h, rgb);
    }

    /// `text` (figures, `.`, `+`, `-`) centred on `cx` with its top at `y`,
    /// each font pixel `s` pixels.
    fn figures(&mut self, cx: i64, y: i64, text: &str, s: i64, rgb: [u8; 3]) {
        let glyphs: Vec<[u8; 7]> = text.chars().filter_map(glyph).collect();
        let n = glyphs.len() as i64;
        if n == 0 {
            return;
        }
        let width = n * 6 * s - s;
        let mut x = cx - width / 2;
        for g in glyphs {
            for (row, bits) in g.iter().enumerate() {
                for col in 0..5 {
                    if bits & (0b10000 >> col) != 0 {
                        self.fill(x + col * s, y + row as i64 * s, s, s, rgb);
                    }
                }
            }
            x += 6 * s;
        }
    }
}

/// A figure of the 5 × 7 set: each row's five pixels, the first the
/// highest bit.
fn glyph(c: char) -> Option<[u8; 7]> {
    Some(match c {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        _ => return None,
    })
}

fn grey(v: u8) -> [u8; 3] {
    [v, v, v]
}

/// The grey that fine black and white lines match at gamma `g`.
pub fn gamma_grey(g: f32) -> u8 {
    (255.0 * 0.5f32.powf(1.0 / g)).round() as u8
}

/// The gammas of the chart, 2.2 the target (sRGB's).
pub const GAMMAS: [f32; 7] = [1.6, 1.8, 2.0, 2.2, 2.4, 2.6, 2.8];

/// A row of numbered squares of `values` across the middle of `area`.
/// Returns each square's rectangle.
fn squares(
    c: &mut Canvas,
    area: Area,
    values: &[u8],
    label: [u8; 3],
    numbers: &[u32],
) -> Vec<(i64, i64, i64)> {
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let n = values.len() as i64;
    let gap = (aw / 160).max(2);
    let side = ((aw * 8 / 10) / n - gap).clamp(4, 72);
    let total = n * (side + gap) - gap;
    let x0 = ax + (aw - total) / 2;
    let y = ay + (ah - side) / 2;
    let s = (side / 18).clamp(1, 3);
    let mut out = Vec::new();
    for (i, v) in values.iter().enumerate() {
        let x = x0 + i as i64 * (side + gap);
        c.fill(x, y, side, side, grey(*v));
        if let Some(number) = numbers.get(i) {
            c.figures(
                x + side / 2,
                y + side + 4 * s,
                &number.to_string(),
                s,
                label,
            );
        }
        out.push((x, y, side));
    }
    out
}

/// The test's pattern over a whole screen `width` by `height` pixels, its
/// content in `area`.
pub fn pattern(test: Test, width: u32, height: u32, area: Area) -> Canvas {
    match test {
        Test::BlackLevel | Test::HdrBlack => {
            let mut c = Canvas::new(width, height, grey(0));
            let values: Vec<u8> = (1..=20).collect();
            let numbers: Vec<u32> = (1..=20).collect();
            squares(&mut c, area, &values, grey(110), &numbers);
            c
        }
        Test::WhiteSaturation => {
            let mut c = Canvas::new(width, height, grey(255));
            let values: Vec<u8> = (235..=254).collect();
            let numbers: Vec<u32> = (1..=20).rev().collect();
            squares(&mut c, area, &values, grey(120), &numbers);
            c
        }
        Test::Gamma => gamma_chart(width, height, area, None),
        Test::Contrast => steps_chart(width, height, area, |v| v),
        Test::Sharpness => lines_chart(width, height, area, false),
        Test::Banding => ramps_chart(width, height, area, None),
        Test::Temperature | Test::HdrSaturation => greys_chart(width, height, area, [0, 0, 0]),
        Test::HdrPeak | Test::HdrFull => {
            let mut c = Canvas::new(width, height, grey(0));
            let (ax, ay, aw, ah) = area;
            c.fill(
                i64::from(ax + aw / 3),
                i64::from(ay + ah / 6),
                i64::from(aw / 3),
                i64::from(ah * 2 / 3),
                grey(255),
            );
            c
        }
    }
}

/// Lagom's gamma chart: a field of single-pixel black and white lines with
/// a solid patch for each gamma; the screen's gamma is where a patch melts
/// into the lines. `field`: the lines drawn as this grey (the small
/// examples, where single lines cannot show).
fn gamma_chart(width: u32, height: u32, area: Area, field: Option<u8>) -> Canvas {
    let mut c = Canvas::new(width, height, grey(0));
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let fw = aw * 8 / 10;
    let fh = ah * 6 / 10;
    let fx = ax + (aw - fw) / 2;
    let fy = ay + (ah - fh) / 3;
    match field {
        Some(v) => c.fill(fx, fy, fw, fh, grey(v)),
        None => {
            for y in (fy..fy + fh).step_by(2) {
                c.fill(fx, y, fw, 1, grey(255));
            }
        }
    }
    let cell = fw / GAMMAS.len() as i64;
    let s = (fh / 60).clamp(1, 3);
    for (i, g) in GAMMAS.iter().enumerate() {
        let cx = fx + cell * i as i64 + cell / 2;
        c.fill(
            cx - cell / 4,
            fy + fh / 4,
            cell / 2,
            fh / 2,
            grey(gamma_grey(*g)),
        );
        let label = if (*g - 2.2).abs() < 0.01 { 255 } else { 130 };
        c.figures(cx, fy + fh + 6 * s, &format!("{g:.1}"), s, grey(label));
    }
    c
}

/// Lagom's contrast chart: grey, red, green and blue, each in 32 steps
/// from black to full; `look` is how the screen shows a level.
fn steps_chart(width: u32, height: u32, area: Area, look: impl Fn(u8) -> u8) -> Canvas {
    let mut c = Canvas::new(width, height, grey(0));
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let rows: [[u8; 3]; 4] = [[1, 1, 1], [1, 0, 0], [0, 1, 0], [0, 0, 1]];
    let w = aw * 9 / 10;
    let x0 = ax + (aw - w) / 2;
    let row_h = ah * 8 / 10 / 4;
    let y0 = ay + (ah - row_h * 4) / 2;
    for (r, mask) in rows.iter().enumerate() {
        for i in 0..32i64 {
            let level = look((i * 255 / 31) as u8);
            let rgb = [mask[0] * level, mask[1] * level, mask[2] * level];
            let x = x0 + w * i / 32;
            let next = x0 + w * (i + 1) / 32;
            c.fill(x, y0 + r as i64 * row_h, next - x, row_h - row_h / 8, rgb);
        }
    }
    c
}

/// Fine lines on mid-grey: single-pixel stripes both ways, a pixel
/// checkerboard and thin frames. `halos`: drawn as an over-sharpened screen
/// shows them, each edge with a light and a dark fringe.
fn lines_chart(width: u32, height: u32, area: Area, halos: bool) -> Canvas {
    let mut c = Canvas::new(width, height, grey(128));
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let side = (aw / 5).min(ah * 7 / 10);
    let gap = side / 6;
    let x0 = ax + (aw - 4 * side - 3 * gap) / 2;
    let y0 = ay + (ah - side) / 2;
    for block in 0..4i64 {
        let bx = x0 + block * (side + gap);
        for y in 0..side {
            for x in 0..side {
                let on = match block {
                    0 => x % 2 == 0,
                    1 => y % 2 == 0,
                    2 => (x + y) % 2 == 0,
                    _ => {
                        let d = x.min(y).min(side - 1 - x).min(side - 1 - y);
                        d % 8 == 0
                    }
                };
                if on {
                    c.fill(bx + x, y0 + y, 1, 1, grey(0));
                } else if block < 3 {
                    c.fill(bx + x, y0 + y, 1, 1, grey(255));
                }
            }
        }
        if halos {
            // A light fringe outside each block's edge, a dark one inside.
            c.frame(bx, y0, side, side, 2, grey(230));
            c.frame(bx + 2, y0 + 2, side - 4, side - 4, 2, grey(20));
        }
    }
    c
}

/// Smooth ramps: grey from black to white, the darkest quarter stretched
/// across, then red, green and blue. `levels`: drawn in this many steps (a
/// screen that bands).
fn ramps_chart(width: u32, height: u32, area: Area, levels: Option<u32>) -> Canvas {
    let mut c = Canvas::new(width, height, grey(0));
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let rows: [([f32; 3], f32); 5] = [
        ([1.0, 1.0, 1.0], 1.0),
        ([1.0, 1.0, 1.0], 0.25),
        ([1.0, 0.0, 0.0], 1.0),
        ([0.0, 1.0, 0.0], 1.0),
        ([0.0, 0.0, 1.0], 1.0),
    ];
    let w = aw * 9 / 10;
    let x0 = ax + (aw - w) / 2;
    let row_h = ah * 8 / 10 / rows.len() as i64;
    let y0 = ay + (ah - row_h * rows.len() as i64) / 2;
    for (r, (mask, top)) in rows.iter().enumerate() {
        for x in 0..w {
            let mut t = x as f32 / (w - 1).max(1) as f32 * top;
            if let Some(n) = levels {
                let n = n as f32 * top;
                t = (t * n).floor() / n.max(1.0);
            }
            let rgb = mask.map(|m| (m * t * 255.0).round() as u8);
            c.fill(x0 + x, y0 + r as i64 * row_h, 1, row_h - row_h / 8, rgb);
        }
    }
    c
}

/// Neutral greys from dark to light on a dark ground; `cast` is added to
/// each (a screen whose whites are tinted).
fn greys_chart(width: u32, height: u32, area: Area, cast: [i16; 3]) -> Canvas {
    let mut c = Canvas::new(width, height, grey(18));
    let (ax, ay, aw, ah) = (
        i64::from(area.0),
        i64::from(area.1),
        i64::from(area.2),
        i64::from(area.3),
    );
    let w = aw * 7 / 10;
    let h = ah * 7 / 10;
    let x0 = ax + (aw - w) / 2;
    let y0 = ay + (ah - h) / 2;
    let n = 9;
    for i in 0..n {
        let v = 40 + i * 215 / (n - 1);
        let rgb = [0, 1, 2].map(|k| (v as i16 + cast[k]).clamp(0, 255) as u8);
        let x = x0 + w * i / n;
        let next = x0 + w * (i + 1) / n;
        c.fill(x, y0, next - x, h, rgb);
    }
    c
}

/// The test's two small examples, `width` by `height` pixels: as a screen
/// set right shows it, and as one with the fault the test looks for, each
/// with a mark round the place to look at.
pub fn examples(test: Test, width: u32, height: u32) -> (Canvas, Canvas) {
    let all = (0, 0, width, height);
    let t = i64::from((width / 120).max(2));
    match test {
        Test::HdrBlack => {
            // Right: the squares just gone into the black; wrong: still
            // lifted out of it.
            let pair = [0u8, 28].map(|lift| {
                let mut c = Canvas::new(width, height, grey(0));
                let at = squares(&mut c, all, &[lift; 6], grey(110), &[]);
                let (x, y, side) = at[0];
                let end = at[at.len() - 1].0 + side;
                let mark = if lift == 0 { OK } else { DANGER };
                c.frame(x, y, end - x, side, t, mark);
                c
            });
            let [right, wrong] = pair;
            (right, wrong)
        }
        Test::BlackLevel | Test::WhiteSaturation => {
            // Ten squares, lifted so that the small picture shows them:
            // each apart, the first only just (right), or the first four
            // lost in the ground (wrong).
            let white = test == Test::WhiteSaturation;
            let ground = if white { 255 } else { 0 };
            let pair = [0u8, 4].map(|lost| {
                let mut c = Canvas::new(width, height, grey(ground));
                let values: Vec<u8> = (1..=10u8)
                    .map(|i| {
                        let seen = i.saturating_sub(lost) * 9;
                        if white {
                            255 - seen
                        } else {
                            seen
                        }
                    })
                    .collect();
                // White's faint end is at the right, as on the screen.
                let values: Vec<u8> = if white {
                    values.into_iter().rev().collect()
                } else {
                    values
                };
                let at = squares(&mut c, all, &values, grey(110), &[]);
                let step = at[1].0 - at[0].0;
                let side = at[0].2;
                let n = i64::from(lost.max(1));
                let span = side + (n - 1) * step;
                let (x, y) = if white {
                    (at[at.len() - 1].0 + side - span, at[0].1)
                } else {
                    (at[0].0, at[0].1)
                };
                let mark = if lost == 0 { OK } else { DANGER };
                c.frame(x - t, y - t, span + 2 * t, side + 2 * t, t, mark);
                c
            });
            let [right, wrong] = pair;
            (right, wrong)
        }
        Test::Gamma => {
            let right = gamma_chart(width, height, all, Some(gamma_grey(2.2)));
            let wrong = gamma_chart(width, height, all, Some(gamma_grey(1.8)));
            let mark = |c: &mut Canvas, i: usize, rgb| {
                let fw = i64::from(width) * 8 / 10;
                let cell = fw / GAMMAS.len() as i64;
                let fx = (i64::from(width) - fw) / 2;
                let fh = i64::from(height) * 6 / 10;
                let fy = (i64::from(height) - fh) / 3;
                c.frame(
                    fx + cell * i as i64 + cell / 4,
                    fy + fh / 4,
                    cell / 2,
                    fh / 2,
                    t,
                    rgb,
                );
            };
            let (mut right, mut wrong) = (right, wrong);
            mark(&mut right, 3, OK);
            mark(&mut wrong, 1, DANGER);
            (right, wrong)
        }
        Test::Contrast => {
            let mut right = steps_chart(width, height, all, |v| v);
            // Lost at both ends: the darkest and lightest steps merge.
            let mut wrong = steps_chart(width, height, all, |v| {
                ((f32::from(v) - 40.0) * 255.0 / 175.0).clamp(0.0, 255.0) as u8
            });
            let (w, h) = (i64::from(width), i64::from(height));
            let x0 = (w - w * 9 / 10) / 2;
            let rows = h * 8 / 10;
            let y0 = (h - rows) / 2;
            right.frame(x0, y0, w * 9 / 10 / 8, rows, t, OK);
            wrong.frame(x0, y0, w * 9 / 10 / 8, rows, t, DANGER);
            (right, wrong)
        }
        Test::Sharpness => {
            let right = lines_chart(width, height, all, false);
            let wrong = lines_chart(width, height, all, true);
            (right, wrong)
        }
        Test::Banding => {
            let mut right = ramps_chart(width, height, all, None);
            let mut wrong = ramps_chart(width, height, all, Some(12));
            let (w, h) = (i64::from(width), i64::from(height));
            let rows = h * 8 / 10;
            let row_h = rows / 5;
            let y0 = (h - row_h * 5) / 2;
            let x0 = (w - w * 9 / 10) / 2;
            right.frame(x0, y0 + row_h, w * 9 / 10, row_h - row_h / 8, t, OK);
            wrong.frame(x0, y0 + row_h, w * 9 / 10, row_h - row_h / 8, t, DANGER);
            (right, wrong)
        }
        Test::Temperature | Test::HdrSaturation => {
            let right = greys_chart(width, height, all, [0, 0, 0]);
            let wrong = if test == Test::Temperature {
                greys_chart(width, height, all, [-14, 0, 22])
            } else {
                greys_chart(width, height, all, [30, -20, -20])
            };
            (right, wrong)
        }
        Test::HdrPeak | Test::HdrFull => {
            // Right: the pattern gone into the white; wrong: still there.
            let mut right = Canvas::new(width, height, grey(0));
            let mut wrong = Canvas::new(width, height, grey(0));
            let (w, h) = (i64::from(width), i64::from(height));
            for c in [&mut right, &mut wrong] {
                c.fill(w / 3, h / 6, w / 3, h * 2 / 3, grey(255));
            }
            for y in (h / 3..h * 2 / 3).step_by(4) {
                wrong.fill(w * 5 / 12, y, w / 6, 2, grey(200));
            }
            right.frame(w * 5 / 12, h / 3, w / 6, h / 3, t, OK);
            wrong.frame(w * 5 / 12, h / 3, w / 6, h / 3, t, DANGER);
            (right, wrong)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_black_squares_are_one_to_twenty_above_black() {
        let c = pattern(Test::BlackLevel, 1920, 1080, (0, 0, 1920, 700));
        assert_eq!(c.at(5, 5), [0, 0, 0]);
        // The middle row crosses every square: 1 to 20 in order.
        let y = 350;
        let mut seen: Vec<u8> = Vec::new();
        for x in 0..1920 {
            let v = c.at(x, y)[0];
            if v != 0 && seen.last() != Some(&v) {
                seen.push(v);
            }
        }
        assert_eq!(seen, (1..=20).collect::<Vec<u8>>());
    }

    #[test]
    fn the_white_squares_are_twenty_to_one_below_white() {
        let c = pattern(Test::WhiteSaturation, 1280, 720, (0, 0, 1280, 500));
        let mut seen: Vec<u8> = Vec::new();
        for x in 0..1280 {
            let v = c.at(x, 250)[0];
            if v != 255 && seen.last() != Some(&v) {
                seen.push(v);
            }
        }
        assert_eq!(seen, (235..=254).collect::<Vec<u8>>());
    }

    #[test]
    fn the_gamma_chart_has_single_pixel_lines_and_its_2_2_patch_matches_them() {
        assert_eq!(gamma_grey(2.2), 186);
        assert_eq!(gamma_grey(1.0), 128);
        let c = pattern(Test::Gamma, 1920, 1080, (0, 0, 1920, 700));
        let (fx, fy) = (1920 / 10 + 2, (700 - 420) / 3);
        // Line by line, black then white, outside the patches.
        let column: Vec<u8> = (fy..fy + 6).map(|y| c.at(fx, y)[0]).collect();
        assert_eq!(column, [255, 0, 255, 0, 255, 0]);
        // The patch of 2.2 (the fourth) is its grey.
        let cell = 1920 * 8 / 10 / 7;
        let x = 1920 / 10 + cell * 3 + cell / 2;
        assert_eq!(c.at(x as u32, fy + 210), [186, 186, 186]);
    }

    #[test]
    fn the_ramps_are_smooth_and_the_wrong_example_bands() {
        let smooth = ramps_chart(1000, 500, (0, 0, 1000, 500), None);
        let banded = ramps_chart(1000, 500, (0, 0, 1000, 500), Some(12));
        let levels = |c: &Canvas| {
            let mut v: Vec<u8> = (60..940).map(|x| c.at(x, 60)[0]).collect();
            v.dedup();
            v.len()
        };
        assert!(levels(&smooth) > 200, "every level shows");
        assert!(levels(&banded) <= 13, "a few steps");
    }

    #[test]
    fn each_test_has_a_right_and_a_wrong_example_that_differ() {
        for test in [
            Test::BlackLevel,
            Test::WhiteSaturation,
            Test::Gamma,
            Test::Contrast,
            Test::Sharpness,
            Test::Banding,
            Test::Temperature,
            Test::HdrBlack,
            Test::HdrPeak,
            Test::HdrFull,
            Test::HdrSaturation,
        ] {
            let (right, wrong) = examples(test, 320, 180);
            assert_eq!((right.width, right.height), (320, 180));
            assert_ne!(right, wrong, "{test:?}");
            // Every pixel opaque.
            assert!(right.bgra.chunks(4).all(|p| p[3] == 255));
        }
    }

    #[test]
    fn figures_are_drawn_from_the_five_by_seven_set() {
        let mut c = Canvas::new(20, 10, grey(0));
        c.figures(10, 1, "1", 1, grey(255));
        // The 1's stem: column 2 of its five, rows 1 to 7.
        let x = 10 - 5 / 2 + 2;
        assert_eq!(c.at(x as u32, 2), [255, 255, 255]);
        assert_eq!(c.at(x as u32, 7), [255, 255, 255]);
        assert!(glyph('x').is_none());
    }
}
