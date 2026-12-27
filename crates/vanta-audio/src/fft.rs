//! The Fourier transform of a real signal, its length a power of two. All
//! its memory is made with it: a transform makes none.

use std::f32::consts::TAU;

/// The transform of `len` samples: `len / 2 + 1` bins.
#[derive(Debug, Clone)]
pub struct Fourier {
    len: usize,
    /// `e^(-2πik/len)`, half of a turn.
    turns: Vec<(f32, f32)>,
    /// The turns each step takes, one after the other: cosines, then sines.
    steps: Vec<(Vec<f32>, Vec<f32>)>,
    swaps: Vec<(u32, u32)>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Fourier {
    /// `len`: a power of two, 4 or more.
    pub fn new(len: usize) -> Fourier {
        assert!(len.is_power_of_two() && len >= 4);
        let half = len / 2;
        let bits = half.trailing_zeros();
        let swaps = (0..half as u32)
            .map(|i| (i, i.reverse_bits() >> (32 - bits)))
            .filter(|(a, b)| a < b)
            .collect();
        let turn = |k: usize, of: usize| {
            let (sin, cos) = (TAU * k as f32 / of as f32).sin_cos();
            (cos, -sin)
        };
        let turns = (0..half).map(|k| turn(k, len)).collect();
        let steps = (1..=bits)
            .map(|b| (0..1 << (b - 1)).map(|k| turn(k, 1 << b)).unzip())
            .collect();
        Fourier {
            len,
            turns,
            steps,
            swaps,
            re: vec![0.0; half],
            im: vec![0.0; half],
        }
    }

    pub fn bins(&self) -> usize {
        self.len / 2 + 1
    }

    /// The bins of `sound` (`len` samples).
    pub fn forward(&mut self, sound: &[f32], re: &mut [f32], im: &mut [f32]) {
        let half = self.len / 2;
        // Two samples are one complex number: half the work.
        for (k, two) in sound.as_chunks::<2>().0.iter().enumerate().take(half) {
            self.re[k] = two[0];
            self.im[k] = two[1];
        }
        self.run(false);
        for k in 0..=half {
            let (a, b) = (k % half, (half - k) % half);
            let (a_re, a_im) = (self.re[a], self.im[a]);
            let (b_re, b_im) = (self.re[b], -self.im[b]);
            let (er, ei) = (0.5 * (a_re + b_re), 0.5 * (a_im + b_im));
            let (or, oi) = (0.5 * (a_im - b_im), -0.5 * (a_re - b_re));
            let (c, s) = if k == half {
                (-1.0, 0.0)
            } else {
                self.turns[k]
            };
            re[k] = er + or * c - oi * s;
            im[k] = ei + or * s + oi * c;
        }
    }

    /// The sound of these bins.
    pub fn inverse(&mut self, re: &[f32], im: &[f32], sound: &mut [f32]) {
        let half = self.len / 2;
        for k in 0..half {
            let (a_re, a_im) = (re[k], im[k]);
            let (b_re, b_im) = (re[half - k], -im[half - k]);
            let (er, ei) = (0.5 * (a_re + b_re), 0.5 * (a_im + b_im));
            let (dr, di) = (0.5 * (a_re - b_re), 0.5 * (a_im - b_im));
            // The turn the other way round.
            let (c, s) = (self.turns[k].0, -self.turns[k].1);
            let (or, oi) = (dr * c - di * s, dr * s + di * c);
            self.re[k] = er - oi;
            self.im[k] = ei + or;
        }
        self.run(true);
        let scale = 1.0 / half as f32;
        for (k, two) in sound
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
            .take(half)
        {
            two[0] = self.re[k] * scale;
            two[1] = self.im[k] * scale;
        }
    }

    /// The complex transform of half the length, in place. The other way
    /// round is the same with the two parts changed over.
    fn run(&mut self, inverse: bool) {
        if inverse {
            std::mem::swap(&mut self.re, &mut self.im);
        }
        for &(a, b) in &self.swaps {
            self.re.swap(a as usize, b as usize);
            self.im.swap(a as usize, b as usize);
        }
        for (cos, sin) in &self.steps {
            let middle = cos.len();
            let re = self.re.chunks_exact_mut(2 * middle);
            for (re, im) in re.zip(self.im.chunks_exact_mut(2 * middle)) {
                let ((a_re, b_re), (a_im, b_im)) =
                    (re.split_at_mut(middle), im.split_at_mut(middle));
                let first = a_re.iter_mut().zip(a_im);
                let second = b_re.iter_mut().zip(b_im);
                for (((a_re, a_im), (b_re, b_im)), (c, s)) in
                    first.zip(second).zip(cos.iter().zip(sin))
                {
                    let (tr, ti) = (*b_re * c - *b_im * s, *b_re * s + *b_im * c);
                    (*b_re, *b_im) = (*a_re - tr, *a_im - ti);
                    *a_re += tr;
                    *a_im += ti;
                }
            }
        }
        if inverse {
            std::mem::swap(&mut self.re, &mut self.im);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::noise;

    #[test]
    fn it_is_the_transform_and_goes_back() {
        for len in [4usize, 8, 64, 512, 1024] {
            let mut f = Fourier::new(len);
            let sound = noise(3, len, 1.0);
            let (mut re, mut im) = (vec![0.0; f.bins()], vec![0.0; f.bins()]);
            f.forward(&sound, &mut re, &mut im);
            for k in [0, 1, len / 4, len / 2 - 1, len / 2] {
                let (mut r, mut i) = (0f64, 0f64);
                for (n, s) in sound.iter().enumerate() {
                    let w = std::f64::consts::TAU * (k * n % len) as f64 / len as f64;
                    r += f64::from(*s) * w.cos();
                    i -= f64::from(*s) * w.sin();
                }
                let off = (r - f64::from(re[k]))
                    .abs()
                    .max((i - f64::from(im[k])).abs());
                assert!(off < 1e-3, "{len} bin {k}: {off}");
            }
            let mut back = vec![0.0; len];
            f.inverse(&re, &im, &mut back);
            for (a, b) in sound.iter().zip(&back) {
                assert!((a - b).abs() < 1e-5, "{len}: {a} {b}");
            }
        }
    }
}
