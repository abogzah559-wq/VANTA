//! The last of the chain (`06` M3): nothing leaves louder than the
//! ceiling, counting what lies between two samples (a true peak, as ITU-R
//! BS.1770 measures it: four times the rate).
//!
//! It hears the sound 2 ms ahead. The gain a peak needs is held a little
//! longer than it is averaged: when the peak comes out the gain has arrived,
//! without a corner on the way, and stays the same for all the frames the
//! peak is made of.

use crate::level::{gain, keep};

/// It hears the sound this much before it lets it by, ms.
pub const AHEAD: f32 = 2.0;
/// Back to where it was after a peak, ms.
const RELEASE: f32 = 60.0;
/// The most frames of [`AHEAD`]: at 96 kHz.
const MOST: usize = 192 + 1;

/// BS.1770's filter for four times the rate, a row for each quarter.
const QUARTERS: [[f32; 12]; 4] = [
    [
        0.0017089844,
        0.010986328,
        -0.01965332,
        0.033203125,
        -0.059448242,
        0.1373291,
        0.97216797,
        -0.10229492,
        0.047607422,
        -0.026611328,
        0.014892578,
        -0.008300781,
    ],
    [
        -0.029174805,
        0.029296875,
        -0.051757812,
        0.08911133,
        -0.1665039,
        0.4650879,
        0.77978516,
        -0.20031738,
        0.1015625,
        -0.05822754,
        0.033081055,
        -0.018920898,
    ],
    [
        -0.018920898,
        0.033081055,
        -0.05822754,
        0.1015625,
        -0.20031738,
        0.77978516,
        0.4650879,
        -0.1665039,
        0.08911133,
        -0.051757812,
        0.029296875,
        -0.029174805,
    ],
    [
        -0.008300781,
        0.014892578,
        -0.026611328,
        0.047607422,
        -0.10229492,
        0.97216797,
        0.1373291,
        -0.059448242,
        0.033203125,
        -0.01965332,
        0.010986328,
        0.0017089844,
    ],
];
/// The same by its taps.
const TAPPED: [[f32; 4]; TAPS] = {
    let mut out = [[0.0; 4]; TAPS];
    let mut tap = 0;
    while tap < TAPS {
        let mut row = 0;
        while row < 4 {
            out[tap][row] = QUARTERS[row][tap];
            row += 1;
        }
        tap += 1;
    }
    out
};
/// The frames a peak is reckoned from, and how late it is known.
const TAPS: usize = 12;
const LATE: usize = 6;

/// The true peak of one channel, frame by frame.
#[derive(Debug, Clone, Default)]
pub struct TruePeak {
    last: [f32; 12],
}

impl TruePeak {
    /// The loudest there is around the frame [`LATE`] before this one.
    pub fn next(&mut self, x: f32) -> f32 {
        self.last.copy_within(1.., 0);
        self.last[11] = x;
        let mut most = self.last[11 - LATE].abs().max(self.last[12 - LATE].abs());
        // The four quarters at once.
        let mut at = [0f32; 4];
        for (tap, s) in TAPPED.iter().zip(&self.last) {
            for (a, c) in at.iter_mut().zip(tap) {
                *a += c * s;
            }
        }
        for a in at {
            most = most.max(a.abs());
        }
        most
    }
}

/// The least of the last frames, without looking at all of them each time.
#[derive(Debug, Clone)]
struct Least {
    /// The values that may yet be the least, with their frames, from the
    /// oldest: a ring.
    ring: [(u32, f32); MOST],
    from: usize,
    count: usize,
}

impl Least {
    fn next(&mut self, frame: u32, value: f32, over: u32) -> f32 {
        while self.count > 0 {
            let last = (self.from + self.count - 1) % MOST;
            if self.ring[last].1 < value {
                break;
            }
            self.count -= 1;
        }
        self.ring[(self.from + self.count) % MOST] = (frame, value);
        self.count += 1;
        if frame.wrapping_sub(self.ring[self.from].0) >= over {
            self.from = (self.from + 1) % MOST;
            self.count -= 1;
        }
        self.ring[self.from].1
    }
}

/// A limiter at work.
#[derive(Debug, Clone)]
pub struct Limiting {
    /// The frames the gain is averaged over.
    over: usize,
    peaks: Vec<TruePeak>,
    line: Vec<f32>,
    at: usize,
    least: Least,
    frame: u32,
    now: f32,
    /// The gains of the last frames, and their sum.
    gains: [f32; MOST],
    gain_at: usize,
    sum: f64,
    keep_release: f32,
}

impl Limiting {
    pub fn new(rate: f32, channels: usize) -> Limiting {
        let delay = ((AHEAD * rate / 1000.0).round() as usize).clamp(2 * TAPS, MOST - 1);
        let over = delay + 2 - TAPS;
        Limiting {
            over,
            peaks: vec![TruePeak::default(); channels],
            line: vec![0.0; (delay + 1) * channels],
            at: 0,
            least: Least {
                ring: [(0, 1.0); MOST],
                from: 0,
                count: 0,
            },
            frame: 0,
            now: 1.0,
            gains: [1.0; MOST],
            gain_at: 0,
            sum: over as f64,
            keep_release: keep(RELEASE, rate),
        }
    }

    /// The frames it holds the sound back.
    pub fn delay(&self) -> usize {
        self.over + TAPS - 2
    }

    /// A block of interleaved frames, none of them louder than `ceiling`
    /// (decibels) after it. The most it was turned down, in decibels.
    pub fn block(&mut self, sound: &mut [f32], channels: usize, ceiling: f32) -> f32 {
        let ceiling = gain(ceiling);
        let mut least = 1f32;
        let long = self.line.len() / channels;
        for frame in sound.chunks_exact_mut(channels) {
            let mut loudest = 0f32;
            for (s, peak) in frame.iter().zip(&mut self.peaks) {
                loudest = loudest.max(peak.next(*s));
            }
            let needs = if loudest > ceiling {
                ceiling / loudest
            } else {
                1.0
            };
            let held = self
                .least
                .next(self.frame, needs, (self.over + TAPS) as u32);
            self.frame = self.frame.wrapping_add(1);
            self.now = held.min(held + self.keep_release * (self.now - held));
            let old = std::mem::replace(&mut self.gains[self.gain_at], self.now);
            self.sum += f64::from(self.now) - f64::from(old);
            self.gain_at = (self.gain_at + 1) % self.over;
            let g = ((self.sum / self.over as f64) as f32).min(1.0);
            least = least.min(g);
            // The one written `delay` frames ago comes out.
            let out = (self.at + long - self.delay()) % long;
            for (c, s) in frame.iter_mut().enumerate() {
                self.line[self.at * channels + c] = *s;
                *s = (self.line[out * channels + c] * g).clamp(-ceiling, ceiling);
            }
            self.at = (self.at + 1) % long;
        }
        -crate::level::decibels(least)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::decibels;

    /// Numbers that look random and are the same each time.
    fn noise(seed: &mut u32) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    #[test]
    fn nothing_leaves_over_the_ceiling() {
        for (rate, channels) in [(44_100.0, 1), (48_000.0, 2), (96_000.0, 2)] {
            let mut l = Limiting::new(rate, channels);
            let mut after = vec![TruePeak::default(); channels];
            let mut seed = 7;
            let (mut most, mut between) = (0f32, 0f32);
            for round in 0..200 {
                // Bursts of every loudness, up to 24 dB over.
                let loud = gain((round * 37 % 60) as f32 - 36.0);
                let mut block: Vec<f32> = (0..480 * channels)
                    .map(|_| noise(&mut seed) * loud)
                    .collect();
                l.block(&mut block, channels, -1.0);
                for frame in block.chunks_exact(channels) {
                    for (s, p) in frame.iter().zip(&mut after) {
                        most = most.max(s.abs());
                        between = between.max(p.next(*s));
                    }
                }
            }
            assert!(most <= gain(-1.0) + 1e-6, "{}", decibels(most));
            // Between the samples too, as BS.1770's own meter reads it.
            assert!(decibels(between) < -0.95, "{rate}: {}", decibels(between));
        }
    }

    #[test]
    fn a_sound_under_the_ceiling_is_left_alone() {
        let mut l = Limiting::new(48_000.0, 1);
        let late = l.delay();
        let raw: Vec<f32> = (0..9600).map(|n| 0.5 * (n as f32 * 0.05).sin()).collect();
        let mut sound = raw.clone();
        assert_eq!(l.block(&mut sound, 1, -1.0), 0.0);
        for n in late..9600 {
            assert!((sound[n] - raw[n - late]).abs() < 1e-6, "{n}");
        }
    }

    #[test]
    fn it_turns_down_before_the_peak_and_lets_go_after() {
        let mut l = Limiting::new(48_000.0, 1);
        let mut sound: Vec<f32> = (0..48_000)
            .map(|n| 0.25 * (n as f32 * 0.05).sin())
            .collect();
        sound[24_000] = 2.0;
        let raw = sound.clone();
        l.block(&mut sound, 1, 0.0);
        let late = l.delay();
        let ratio = |n: usize| sound[n + late] / raw[n];
        // A sample near a crest, 10 ms before, in it, and half a second after.
        let crest = |n: usize| {
            (n..n + 126)
                .max_by(|a, b| raw[*a].total_cmp(&raw[*b]))
                .unwrap()
        };
        assert!((ratio(crest(23_400)) - 1.0).abs() < 1e-4);
        assert!(ratio(24_000) <= 0.5001);
        assert!((ratio(crest(46_000)) - 1.0).abs() < 1e-3);
    }
}
