//! Text contrast as WCAG 2 measures it (success criterion 1.4.3; `02` §11:
//! at least 4.5:1 everywhere, checked in the Gallery).
//!
//! A window is read four times, its surfaces painted again between: as it
//! is; without its text ([`Ink::Hidden`]); with each colour of text in a
//! colour of its own that no two share ([`Ink::Probe`]); and as it is once
//! more. Where the first two differ is text, and the second is what is under
//! it; the third says which colour each piece of text (pixels that touch)
//! was drawn in (read a pixel round the piece too: a glyph painted again may
//! land a pixel apart); what differs between the first and the last moved
//! by itself and is left out. A piece's contrast is the lowest of its
//! pixels': its colour, as Direct2D blends it over what is under the pixel,
//! against that.

use std::cell::RefCell;

use crate::tokens::Color;

/// How text is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// In its colour.
    Shown,
    /// Not at all; its colour is noted.
    Hidden,
    /// In its colour's probe ([`probe`]).
    Probe,
}

thread_local! {
    /// How text is painted, and the colours noted since it was last shown.
    static INK: RefCell<(Ink, Vec<Color>)> = const { RefCell::new((Ink::Shown, Vec::new())) };
}

/// Text painted from now on is painted as `ink` says; the caller paints the
/// surfaces again ([`crate::surface::Surfaces::redraw_all`]). Gives the
/// colours noted since text was last shown, in the order of their probes.
pub fn ink(ink: Ink) -> Vec<Color> {
    INK.with(|i| {
        let mut i = i.borrow_mut();
        i.0 = ink;
        if ink == Ink::Shown {
            std::mem::take(&mut i.1)
        } else {
            i.1.clone()
        }
    })
}

/// What text drawn in `colour` is painted in now (none: it is not).
pub(crate) fn painted(colour: Color) -> Option<Color> {
    INK.with(|i| {
        let mut i = i.borrow_mut();
        if i.0 == Ink::Shown {
            return Some(colour);
        }
        let n = match i.1.iter().position(|c| *c == colour) {
            Some(n) => n,
            None => {
                i.1.push(colour);
                i.1.len() - 1
            }
        };
        (i.0 == Ink::Probe).then(|| probe(n))
    })
}

/// Hues far apart, opaque: the probes.
const PROBES: [u32; 12] = [
    0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0xFF8000, 0x80FF00, 0x00FF80,
    0x0080FF, 0x8000FF, 0xFF0080,
];

/// How many colours of text a window can be measured with.
pub const MOST: usize = PROBES.len();

/// The probe of the `n`th colour noted.
pub fn probe(n: usize) -> Color {
    Color::rgb(PROBES[n % MOST])
}

/// The relative luminance of an sRGB colour, 0 to 1.
pub fn luminance([r, g, b]: [f32; 3]) -> f32 {
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// The contrast ratio of two colours, 1 to 21.
pub fn ratio(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A window read as BGRA, top row first.
#[derive(Clone, Copy, Debug)]
pub struct Reading<'a> {
    pub width: usize,
    pub bgra: &'a [u8],
}

impl Reading<'_> {
    fn len(&self) -> usize {
        self.bgra.len() / 4
    }

    fn rgb(&self, i: usize) -> [f32; 3] {
        let p = &self.bgra[i * 4..i * 4 + 3];
        [p[2], p[1], p[0]].map(|c| f32::from(c) / 255.0)
    }

    /// The most a channel of pixel `i` differs from `other`'s (0–255).
    fn apart(&self, other: &Self, i: usize) -> u8 {
        (0..3)
            .map(|c| self.bgra[i * 4 + c].abs_diff(other.bgra[i * 4 + c]))
            .max()
            .unwrap_or(0)
    }
}

/// The four readings of a window and the colours of its text (see the
/// module).
#[derive(Clone, Copy, Debug)]
pub struct Readings<'a> {
    pub shown: Reading<'a>,
    pub hidden: Reading<'a>,
    pub probed: Reading<'a>,
    pub again: Reading<'a>,
    /// In the order of their probes, as [`ink`] gave them.
    pub colours: &'a [Color],
}

/// One piece of text in a window.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Its box, in the window's pixels.
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// The colour it was drawn in.
    pub colour: Color,
    /// How far the pixels the probes inked in it and a pixel round it are
    /// from its probe blended over what is under them (root mean square, 0
    /// to 1): near 0 for text; infinite where no probe inked it.
    pub fit: f32,
    /// Its lowest contrast with what is under it.
    pub ratio: f32,
}

/// The least a channel (0–255) differs for a pixel to be text.
const TEXT: u8 = 16;
/// The most a channel differs between two readings of what stood still.
const STILL: u8 = 4;

/// The pieces of text in a window (see the module); none when the readings
/// do not match.
pub fn measure(r: &Readings) -> Vec<Piece> {
    let n = r.shown.len();
    let width = r.shown.width;
    let same = [r.hidden, r.probed, r.again]
        .iter()
        .all(|x| x.len() == n && x.width == width);
    if width == 0 || !same || r.colours.is_empty() {
        return Vec::new();
    }
    let height = n / width;
    let text: Vec<bool> = (0..width * height)
        .map(|i| r.shown.apart(&r.hidden, i) >= TEXT && r.shown.apart(&r.again, i) <= STILL)
        .collect();

    let mut seen = vec![false; text.len()];
    let mut pieces = Vec::new();
    let mut stack = Vec::new();
    for start in 0..text.len() {
        if !text[start] || seen[start] {
            continue;
        }
        // The pixels that touch it, corners included.
        let mut pixels = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            pixels.push(i);
            let (x, y) = (i % width, i / width);
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let j = ny * width + nx;
                    if text[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        let xs = || pixels.iter().map(|&i| i % width);
        let ys = || pixels.iter().map(|&i| i / width);
        let (x0, x1) = (xs().min().unwrap_or(0), xs().max().unwrap_or(0));
        let (y0, y1) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        // What the probes inked in it and a pixel round it: a glyph drawn
        // again may land a pixel apart.
        let inked: Vec<usize> = (y0.saturating_sub(1)..=(y1 + 1).min(height - 1))
            .flat_map(|y| {
                (x0.saturating_sub(1)..=(x1 + 1).min(width - 1)).map(move |x| y * width + x)
            })
            .filter(|&i| r.probed.apart(&r.hidden, i) >= TEXT)
            .collect();
        // Its probe: each probed pixel is what is under it moved part of
        // the way (the glyph's coverage) towards the probe.
        let off = |probe: Color| -> f32 {
            let sum: f32 = inked
                .iter()
                .map(|&i| {
                    let (a, b) = (r.probed.rgb(i), r.hidden.rgb(i));
                    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                    let u = [probe.r - b[0], probe.g - b[1], probe.b - b[2]];
                    let uu = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
                    let k = if uu > 0.0 {
                        ((d[0] * u[0] + d[1] * u[1] + d[2] * u[2]) / uu).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (0..3).map(|j| (d[j] - k * u[j]).powi(2)).sum::<f32>()
                })
                .sum();
            (sum / inked.len() as f32).sqrt()
        };
        let Some((colour, fit)) = r
            .colours
            .iter()
            .take(MOST)
            .enumerate()
            .map(|(k, c)| (*c, off(probe(k))))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            continue;
        };
        // No probe near it: what changed is not text (it moved).
        let fit = if inked.is_empty() { f32::INFINITY } else { fit };
        let lowest = pixels
            .iter()
            .map(|&i| {
                let b = r.hidden.rgb(i);
                let full = [
                    colour.a * colour.r + (1.0 - colour.a) * b[0],
                    colour.a * colour.g + (1.0 - colour.a) * b[1],
                    colour.a * colour.b + (1.0 - colour.a) * b[2],
                ];
                ratio(full, b)
            })
            .fold(f32::INFINITY, f32::min);
        pieces.push(Piece {
            x: x0,
            y: y0,
            w: x1 - x0 + 1,
            h: y1 - y0 + 1,
            colour,
            fit,
            ratio: lowest,
        });
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{Theme, BG_BASE, TEXT_PRIMARY, TEXT_SECONDARY};

    #[test]
    fn ratios_are_wcags() {
        assert!((ratio([1.0; 3], [0.0; 3]) - 21.0).abs() < 1e-3);
        assert!((ratio([0.5; 3], [0.5; 3]) - 1.0).abs() < 1e-6);
        // #767676 on white: the lightest grey that passes, 4.54:1.
        let grey = 118.0 / 255.0;
        assert!((ratio([grey; 3], [1.0; 3]) - 4.54).abs() < 0.01);
    }

    type Cover<'a> = &'a dyn Fn(usize, usize) -> f32;

    /// A `w` × `h` reading of `back`, with each `(ink, cover)` blended over
    /// it by its coverage.
    fn image(w: usize, h: usize, back: [u8; 3], inks: &[(Color, Cover)]) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let mut p = back.map(|c| f32::from(c) / 255.0);
                for (c, cover) in inks {
                    let k = cover(x, y) * c.a;
                    p = [
                        p[0] + k * (c.r - p[0]),
                        p[1] + k * (c.g - p[1]),
                        p[2] + k * (c.b - p[2]),
                    ];
                }
                let byte = |v: f32| (v * 255.0).round() as u8;
                out.extend_from_slice(&[byte(p[2]), byte(p[1]), byte(p[0]), 255]);
            }
        }
        out
    }

    /// Strokes three pixels wide from `x0`, their edges partly covered, on
    /// rows 2 to 7.
    fn stroke(x0: usize) -> impl Fn(usize, usize) -> f32 {
        move |x, y| {
            if !(2..8).contains(&y) {
                0.0
            } else if x == x0 + 1 {
                0.8
            } else if x == x0 || x == x0 + 2 {
                0.4
            } else {
                0.0
            }
        }
    }

    #[test]
    fn each_piece_of_text_has_its_colour_and_contrast() {
        // Two greys on one line from the background: only the probes tell
        // them apart.
        let primary = TEXT_PRIMARY.get(Theme::Dark);
        let secondary = TEXT_SECONDARY.get(Theme::Dark);
        let colours = [primary, secondary];
        let back = [0x11, 0x11, 0x13];
        let (left, right) = (stroke(3), stroke(10));
        let shown = image(16, 10, back, &[(primary, &left), (secondary, &right)]);
        let hidden = image(16, 10, back, &[]);
        let probed = image(16, 10, back, &[(probe(0), &left), (probe(1), &right)]);
        let reading = |bgra| Reading { width: 16, bgra };
        let pieces = measure(&Readings {
            shown: reading(&shown),
            hidden: reading(&hidden),
            probed: reading(&probed),
            again: reading(&shown),
            colours: &colours,
        });
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        let under = back.map(|c| f32::from(c) / 255.0);
        for (p, c) in pieces.iter().zip(colours) {
            assert_eq!(p.colour, c);
            assert!(p.fit < 0.01, "{p:?}");
            let want = ratio([c.r, c.g, c.b], under);
            assert!((p.ratio - want).abs() < 0.01, "{p:?} {want}");
            assert_eq!((p.y, p.h, p.w), (2, 6, 3));
        }
        assert_eq!((pieces[0].x, pieces[1].x), (3, 10));
    }

    #[test]
    fn what_moved_by_itself_is_left_out() {
        let ink = TEXT_PRIMARY.get(Theme::Dark);
        let back = [0x0A, 0x0A, 0x0B];
        let here = |x: usize, y: usize| f32::from(u8::from(x < 4 && y < 4));
        let there = |x: usize, y: usize| f32::from(u8::from(x >= 4 && y >= 4));
        let shown = image(8, 8, back, &[(ink, &here)]);
        let hidden = image(8, 8, back, &[]);
        let probed = image(8, 8, back, &[(probe(0), &here)]);
        // Read again, it is elsewhere: it moved.
        let again = image(8, 8, back, &[(ink, &there)]);
        let reading = |bgra| Reading { width: 8, bgra };
        assert!(measure(&Readings {
            shown: reading(&shown),
            hidden: reading(&hidden),
            probed: reading(&probed),
            again: reading(&again),
            colours: &[ink],
        })
        .is_empty());
    }

    #[test]
    fn a_glyph_painted_a_pixel_apart_keeps_its_colour() {
        let (first, second) = (BG_BASE.get(Theme::Dark), TEXT_PRIMARY.get(Theme::Dark));
        let back = [0x11, 0x11, 0x13];
        // A pixel of the edge still where it was; the probe painted the
        // glyph a pixel lower.
        let edge = |x: usize, y: usize| if (x, y) == (3, 3) { 0.2 } else { 0.0 };
        let lower = |x: usize, y: usize| if (x, y) == (3, 4) { 0.2 } else { 0.0 };
        let shown = image(8, 8, back, &[(second, &edge)]);
        let hidden = image(8, 8, back, &[]);
        let probed = image(8, 8, back, &[(probe(1), &lower)]);
        let reading = |bgra| Reading { width: 8, bgra };
        let pieces = measure(&Readings {
            shown: reading(&shown),
            hidden: reading(&hidden),
            probed: reading(&probed),
            again: reading(&shown),
            colours: &[first, second],
        });
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert_eq!(pieces[0].colour, second, "{pieces:?}");
        assert!(pieces[0].fit < 0.01, "{pieces:?}");
        // With no probe near it, it is not text.
        let probed = image(8, 8, back, &[]);
        let pieces = measure(&Readings {
            shown: reading(&shown),
            hidden: reading(&hidden),
            probed: reading(&probed),
            again: reading(&shown),
            colours: &[first, second],
        });
        assert!(pieces[0].fit.is_infinite(), "{pieces:?}");
    }

    #[test]
    fn text_is_hidden_and_probed_by_its_colour() {
        let (a, b) = (
            TEXT_PRIMARY.get(Theme::Dark),
            TEXT_SECONDARY.get(Theme::Dark),
        );
        assert_eq!(painted(a), Some(a));
        ink(Ink::Hidden);
        assert_eq!(painted(a), None);
        assert_eq!(painted(b), None);
        assert_eq!(painted(a), None);
        ink(Ink::Probe);
        assert_eq!(painted(b), Some(probe(1)));
        assert_eq!(painted(a), Some(probe(0)));
        assert_eq!(ink(Ink::Shown), vec![a, b]);
        assert_eq!(painted(a), Some(a));
        assert!(ink(Ink::Shown).is_empty());
    }
}
