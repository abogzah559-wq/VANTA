//! What the equaliser's page draws behind its curve (`06` M3): how loud the
//! sound is at each pitch, before the equaliser and after it. Only at work
//! while somebody looks.

use std::f32::consts::TAU;

use crate::fft::Fourier;
use crate::level::{decibels, SILENCE};

/// The points drawn, from 20 Hz to 20 kHz, the same step in pitch between
/// them.
pub const POINTS: usize = 64;
pub type Points = [f32; POINTS];

/// The pitch of a point, Hz.
pub fn pitch(point: usize) -> f32 {
    20.0 * 1000f32.powf(point as f32 / (POINTS - 1) as f32)
}

/// Where a point is among the bins.
#[derive(Debug, Clone, Copy)]
enum Place {
    /// Low down, where a bin is wider than a point: after this bin, so much
    /// of the way to the next one.
    Between(u16, f32),
    /// The loudest of these: the first, and the one after the last.
    Over(u16, u16),
}

#[derive(Debug, Clone)]
pub struct Spectrum {
    fourier: Fourier,
    window: Vec<f32>,
    /// The last of the sound, both channels as one.
    last: Vec<f32>,
    at: usize,
    come: usize,
    every: usize,
    frame: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
    places: [Place; POINTS],
    points: Points,
}

impl Spectrum {
    pub fn new(rate: f32) -> Spectrum {
        let len = if rate > 50_000.0 { 4096 } else { 2048 };
        let fourier = Fourier::new(len);
        let bins = fourier.bins();
        let half = 1000f32.powf(0.5 / (POINTS - 1) as f32);
        let places = std::array::from_fn(|i| {
            let bin = |hz: f32| (hz * len as f32 / rate).min((bins - 2) as f32);
            let (low, high) = (bin(pitch(i) / half), bin(pitch(i) * half));
            if high - low < 1.0 {
                let at = bin(pitch(i));
                Place::Between(at as u16, at.fract())
            } else {
                Place::Over(low.round() as u16, high.round() as u16 + 1)
            }
        });
        // Hann's, so that a tone's peak is its amplitude.
        let window = (0..len)
            .map(|n| (1.0 - (TAU * n as f32 / len as f32).cos()) * 2.0 / len as f32)
            .collect();
        Spectrum {
            window,
            last: vec![0.0; len],
            at: 0,
            come: 0,
            every: (rate / 30.0) as usize,
            frame: vec![0.0; len],
            re: vec![0.0; bins],
            im: vec![0.0; bins],
            places,
            points: [SILENCE; POINTS],
            fourier,
        }
    }

    pub fn points(&self) -> &Points {
        &self.points
    }

    /// Hears a block of interleaved frames; the points when they are new,
    /// thirty times a second.
    pub fn hear(&mut self, sound: &[f32], channels: usize) -> Option<&Points> {
        for frame in sound.chunks_exact(channels) {
            self.last[self.at] = frame.iter().sum::<f32>() / channels as f32;
            self.at = (self.at + 1) % self.last.len();
        }
        self.come += sound.len() / channels;
        if self.come < self.every {
            return None;
        }
        self.come %= self.every;
        let (new, old) = self.last.split_at(self.at);
        let whole = old.iter().chain(new).zip(&self.window);
        for (f, (s, w)) in self.frame.iter_mut().zip(whole) {
            *f = s * w;
        }
        self.fourier
            .forward(&self.frame, &mut self.re, &mut self.im);
        let (re, im) = (&self.re, &self.im);
        let level = |bin: usize| decibels(re[bin].hypot(im[bin]));
        for (p, place) in self.points.iter_mut().zip(self.places) {
            let now = match place {
                Place::Between(bin, part) => {
                    let (a, b) = (level(bin.into()), level(usize::from(bin) + 1));
                    a + part * (b - a)
                }
                Place::Over(from, to) => {
                    (from.into()..to.into()).map(level).fold(SILENCE, f32::max)
                }
            };
            // Up at once, down softly.
            *p = now.max(*p - 2.0);
        }
        Some(&self.points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::tone;

    #[test]
    fn a_tone_stands_where_it_is_and_as_high() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for hz in [200.0, 1000.0, 9000.0] {
                let mut s = Spectrum::new(rate);
                let sound = tone(rate, hz, -20.0, rate as usize);
                let mut points = [0.0; POINTS];
                let mut told = 0;
                for block in sound.chunks(480) {
                    if let Some(p) = s.hear(block, 1) {
                        points = *p;
                        told += 1;
                    }
                }
                assert!((25..=31).contains(&told), "{told} times");
                let most = (0..POINTS)
                    .max_by(|a, b| points[*a].total_cmp(&points[*b]))
                    .unwrap();
                assert!(
                    (pitch(most) / hz).ln().abs() < 0.12,
                    "{rate} {hz}: {}",
                    pitch(most)
                );
                assert!((points[most] + 20.0).abs() < 1.6, "{}", points[most]);
                let far = (0..POINTS).filter(|i| (pitch(*i) / hz).ln().abs() > 1.0);
                assert!(far.map(|i| points[i]).fold(SILENCE, f32::max) < -70.0);
            }
        }
        assert_eq!((pitch(0), pitch(POINTS - 1).round()), (20.0, 20_000.0));
    }
}
