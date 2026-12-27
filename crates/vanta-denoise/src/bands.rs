//! What DeepFilterNet hears of a spectrum: how loud its bands are, as wide
//! as the ear's, and its lower parts as they are, each against what it was
//! of late.

use realfft::num_complex::Complex32;

use crate::spectrum::{Spectrum, PARTS, WINDOW};

/// The bands a gain is for.
pub const BANDS: usize = 32;
/// The parts of a spectrum, from the lowest, that are filtered.
pub const FINE: usize = 96;

/// The least parts of a band.
const LEAST: usize = 2;
/// How much of what it was stays from hop to hop: gone in a second. The
/// model was taught with three digits of it.
const STAYS: f32 = 0.99;

/// The parts of each band.
pub fn widths() -> [usize; BANDS] {
    // Equivalent rectangular bandwidths (Glasberg and Moore, 1990).
    const EAR: f32 = 24.7 * 9.265;
    let top = 9.265 * (24_000.0f32 / EAR).ln_1p();
    let wide = 48_000.0 / WINDOW as f32;
    let mut out = [0; BANDS];
    let (mut before, mut over) = (0i32, 0i32);
    for (i, out) in out.iter_mut().enumerate() {
        let hertz = EAR * (((i + 1) as f32 * top / BANDS as f32 / 9.265).exp() - 1.0);
        let end = (hertz / wide).round() as i32;
        let here = end - before - over;
        // What a narrow band has too much, the next ones have less.
        over = (LEAST as i32 - here).max(0);
        *out = here.max(LEAST as i32) as usize;
        before = end;
    }
    let before: usize = out[..BANDS - 1].iter().sum();
    out[BANDS - 1] = PARTS - before;
    out
}

pub struct Heard {
    widths: [usize; BANDS],
    loud: [f32; BANDS],
    fine: [f32; FINE],
}

/// `from` to `to` in equal steps.
fn steps<const N: usize>(from: f32, to: f32) -> [f32; N] {
    std::array::from_fn(|i| from + i as f32 * (to - from) / (N - 1) as f32)
}

impl Heard {
    pub fn new() -> Heard {
        Heard {
            widths: widths(),
            loud: steps(-60.0, -90.0),
            fine: steps(0.001, 0.0001),
        }
    }

    /// Each band's loudness against its own of the last second.
    pub fn bands(&mut self, spectrum: &Spectrum, out: &mut [f32]) {
        let mut rest = &spectrum[..];
        for ((out, wide), loud) in out.iter_mut().zip(self.widths).zip(&mut self.loud) {
            let (band, after) = rest.split_at(wide);
            rest = after;
            let power = band.iter().map(Complex32::norm_sqr).sum::<f32>() / wide as f32;
            let now = (power + 1e-10).log10() * 10.0;
            *loud = now * (1.0 - STAYS) + *loud * STAYS;
            *out = (now - *loud) / 40.0;
        }
    }

    /// The lowest parts against how strong each was in the last second: the
    /// real halves, then the imaginary ones.
    pub fn fine(&mut self, spectrum: &Spectrum, out: &mut [f32]) {
        let (real, imaginary) = out.split_at_mut(FINE);
        let to = real.iter_mut().zip(imaginary);
        for ((part, strong), (re, im)) in spectrum.iter().zip(&mut self.fine).zip(to) {
            *strong = part.norm() * (1.0 - STAYS) + *strong * STAYS;
            let much = 1.0 / strong.sqrt();
            *re = part.re * much;
            *im = part.im * much;
        }
    }

    /// `spectrum` with the gain of each band.
    pub fn turn(&self, spectrum: &mut Spectrum, gains: &[f32]) {
        let mut rest = &mut spectrum[..];
        for (wide, gain) in self.widths.iter().zip(gains) {
            let (band, after) = rest.split_at_mut(*wide);
            rest = after;
            band.iter_mut().for_each(|c| *c *= *gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bands_hold_every_part_once() {
        let widths = widths();
        assert_eq!(widths.iter().sum::<usize>(), PARTS);
        assert!(widths.iter().all(|w| *w >= LEAST));
        // Wider and wider, but for the first ones, which are all as narrow
        // as they may be.
        assert!(widths[..BANDS - 1].is_sorted(), "{widths:?}");
    }
}
