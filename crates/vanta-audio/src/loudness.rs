//! Loudness as people hear it (ITU-R BS.1770-4), in LUFS: of the last 400
//! ms, and of all that was said since the start, pauses left out.
//!
//! "All that was said" is kept as a count for each tenth of a decibel: as
//! much memory after an hour as after a second.

use crate::biquad::{Biquad, Coefficients, CHANNELS};
use std::f64::consts::PI;

/// Quieter than this is a pause.
const PAUSE: f64 = -70.0;
/// So much under the mean of the rest is one too.
const UNDER: f64 = -10.0;
/// Tenths of a decibel from [`PAUSE`] to +10.
const STEPS: usize = 800;
/// A block of 400 ms is four of these.
const PARTS: usize = 4;

/// The standard's two filters, for any rate: its numbers are for 48 kHz,
/// these are the analogue filters they were made from.
fn weighting(rate: f64) -> [Coefficients; 2] {
    let (hz, db, q) = (
        1_681.974_450_955_533,
        3.999_843_853_973_347,
        0.707_175_236_955_419_6,
    );
    let k = (PI * hz / rate).tan();
    let high = 10f64.powf(db / 20.0);
    let band = high.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Coefficients {
        b: [
            (high + band * k / q + k * k) / a0,
            2.0 * (k * k - high) / a0,
            (high - band * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    let (hz, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = (PI * hz / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let cut = Coefficients {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    [shelf, cut]
}

fn lufs(power: f64) -> f64 {
    -0.691 + 10.0 * power.max(1e-12).log10()
}

fn power(lufs: f64) -> f64 {
    10f64.powf((lufs + 0.691) / 10.0)
}

/// Loudness being measured.
#[derive(Debug, Clone)]
pub struct Loudness {
    filters: [Biquad; 2],
    /// The frames of 100 ms, and those of them that came.
    part: u32,
    come: u32,
    sum: f64,
    parts: [f64; PARTS],
    count: usize,
    blocks: [u32; STEPS],
}

impl Loudness {
    pub fn new(rate: f32) -> Loudness {
        Loudness {
            filters: weighting(f64::from(rate)).map(Biquad::new),
            part: (rate / 10.0).round() as u32,
            come: 0,
            sum: 0.0,
            parts: [0.0; PARTS],
            count: 0,
            blocks: [0; STEPS],
        }
    }

    /// Hears a block of interleaved frames.
    pub fn hear(&mut self, sound: &[f32], channels: usize) {
        for frame in sound.chunks_exact(channels) {
            for (c, s) in frame.iter().enumerate().take(CHANNELS) {
                let first = self.filters[0].run(c, f64::from(*s));
                let y = self.filters[1].run(c, first);
                self.sum += y * y;
            }
            self.come += 1;
            if self.come == self.part {
                self.parts[self.count % PARTS] = self.sum / f64::from(self.part);
                self.count += 1;
                (self.come, self.sum) = (0, 0.0);
                if self.count >= PARTS {
                    self.keep(lufs(self.power_now()));
                }
            }
        }
    }

    fn power_now(&self) -> f64 {
        self.parts.iter().sum::<f64>() / PARTS as f64
    }

    fn keep(&mut self, block: f64) {
        if block > PAUSE {
            let step = (((block - PAUSE) * 10.0) as usize).min(STEPS - 1);
            self.blocks[step] = self.blocks[step].saturating_add(1);
        }
    }

    /// The last 400 ms; none before they are full, or in silence.
    pub fn now(&self) -> Option<f32> {
        let l = lufs(self.power_now());
        (self.count >= PARTS && l > PAUSE).then_some(l as f32)
    }

    /// All since the start; none before anything was said.
    pub fn whole(&self) -> Option<f32> {
        let over = |least: f64| {
            let (mut sum, mut count) = (0.0, 0u64);
            for (i, n) in self.blocks.iter().enumerate().filter(|(_, n)| **n > 0) {
                let middle = PAUSE + (i as f64 + 0.5) / 10.0;
                if middle > least {
                    sum += power(middle) * f64::from(*n);
                    count += u64::from(*n);
                }
            }
            (count > 0).then(|| lufs(sum / count as f64))
        };
        over(over(PAUSE)? + UNDER).map(|l| l as f32)
    }

    pub fn forget(&mut self) {
        self.blocks = [0; STEPS];
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::gain;

    fn tone(rate: f32, db: f32, seconds: usize, channels: usize) -> Vec<f32> {
        let step = std::f32::consts::TAU * 1000.0 / rate;
        (0..rate as usize * seconds)
            .flat_map(|n| vec![gain(db) * (step * n as f32).sin(); channels])
            .collect()
    }

    /// EBU Tech 3341, cases 1 and 2: a 1 kHz tone of −23 and −33 dB in both
    /// channels is −23 and −33 LUFS.
    #[test]
    fn the_standards_own_tones_read_as_they_should() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for db in [-23.0, -33.0] {
                let mut l = Loudness::new(rate);
                l.hear(&tone(rate, db, 5, 2), 2);
                let (now, whole) = (l.now().unwrap(), l.whole().unwrap());
                assert!((now - db).abs() < 0.1, "{rate} {db}: {now}");
                assert!((whole - db).abs() < 0.1, "{rate} {db}: {whole}");
            }
        }
    }

    /// Case 3: quieter parts before and after do not count.
    #[test]
    fn pauses_do_not_count() {
        let mut l = Loudness::new(48_000.0);
        for (db, seconds) in [(-36.0, 10), (-23.0, 60), (-36.0, 10)] {
            l.hear(&tone(48_000.0, db, seconds, 2), 2);
        }
        assert!((l.whole().unwrap() + 23.0).abs() < 0.1);
        l.hear(&vec![0.0; 48_000 * 4], 2);
        assert_eq!(l.now(), None);
        assert!((l.whole().unwrap() + 23.0).abs() < 0.15);
        l.forget();
        assert_eq!(l.whole(), None);
    }
}
