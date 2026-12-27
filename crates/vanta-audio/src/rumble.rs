//! What lies under a voice (`06` M3): the high-pass for rumble and knocks
//! on the desk, and the hum of the mains.

use std::f32::consts::TAU;

use crate::biquad::{Biquad, Coefficients, Faded, Shape};
use crate::level::within;

/// The high-pass's settings.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Cut {
    pub on: bool,
    pub hz: f32,
    /// 24 dB an octave; else 12.
    pub steep: bool,
}

impl Default for Cut {
    fn default() -> Self {
        Cut {
            on: true,
            hz: 80.0,
            steep: false,
        }
    }
}

impl Cut {
    /// Butterworth's: flat above, 3 dB down at `hz`.
    pub fn filters(&self, rate: f32) -> [Option<Coefficients>; 2] {
        if !self.on {
            return [None; 2];
        }
        let hz = f64::from(within(self.hz, 40.0, 200.0, 80.0));
        let one = |q| {
            Some(Coefficients::new(
                Shape::HighPass,
                f64::from(rate),
                hz,
                q,
                0.0,
            ))
        };
        if self.steep {
            [one(0.541_196_1), one(1.306_562_96)]
        } else {
            [one(std::f64::consts::FRAC_1_SQRT_2), None]
        }
    }
}

/// A high-pass at work.
#[derive(Debug, Clone)]
pub struct Cutting {
    rate: f32,
    filters: [Faded; 2],
}

impl Cutting {
    pub fn new(rate: f32, set: Cut) -> Cutting {
        let mut c = Cutting {
            rate,
            filters: Default::default(),
        };
        c.set(set);
        c
    }

    pub fn set(&mut self, set: Cut) {
        let ramp = (self.rate / 50.0) as u32;
        for (f, c) in self.filters.iter_mut().zip(set.filters(self.rate)) {
            f.go(c, ramp);
        }
    }

    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        for f in &mut self.filters {
            f.block(sound, channels);
        }
    }
}

/// The hum's harmonics that are taken out.
const HARMONICS: usize = 8;
/// The mains' two kinds, Hz.
const MAINS: [f32; 2] = [50.0, 60.0];
/// A look at the hum, seconds: whole turns of both kinds, so that neither
/// is seen in the other.
const LOOK: f32 = 0.2;
/// How wide a notch is, Hz.
const WIDE: f64 = 3.0;
/// As much as it may change from one look to the next and be a machine's:
/// its strength (natural logarithm) and its turn (radians).
const EVEN: (f32, f32) = (0.25, 0.4);
/// It hums after so many even looks.
const SURE: f32 = 4.0;
/// The mains stay this near to what they should be, Hz.
const DRIFT: f32 = 0.4;
/// Quieter than this nobody hears it (its amplitude).
const FAINT: f32 = 3e-5;

/// One harmonic of one kind of mains, listened to.
#[derive(Debug, Clone, Copy, Default)]
struct Tone {
    /// The look going on.
    re: f32,
    im: f32,
    /// The last whole one, and how it had turned since the one before.
    was: (f32, f32),
    turned: f32,
    /// How strong it is and how it turns, over some even looks.
    size: f32,
    turn: f32,
    sure: f32,
}

impl Tone {
    /// Ends a look of `count` samples at the mains' `harmonic`.
    fn look(&mut self, count: f32, harmonic: usize) {
        let (re, im) = (2.0 * self.re / count, 2.0 * self.im / count);
        let (r0, i0) = self.was;
        let (size, before) = (re.hypot(im), r0.hypot(i0));
        let turned = (im * r0 - re * i0).atan2(re * r0 + im * i0);
        // The turns go round: 3.1 and -3.1 are near each other.
        let between = (turned - self.turned).abs();
        let even = size > FAINT
            && before > 0.0
            && (size / before).ln().abs() < EVEN.0
            && between.min(TAU - between) < EVEN.1
            && turned.abs() <= TAU * LOOK * DRIFT * harmonic as f32;
        if even {
            let keep = if self.sure < SURE { 0.5 } else { 0.85 };
            self.size = keep * self.size + (1.0 - keep) * size;
            self.turn = keep * self.turn + (1.0 - keep) * turned;
            self.sure = (self.sure + 1.0).min(2.0 * SURE);
        } else if self.sure < SURE {
            self.sure = 0.0;
        } else if size > self.size {
            // Somebody speaks over it: it is still there, most likely.
            self.sure -= 0.05;
        } else {
            self.sure -= 1.0;
        }
        self.was = (re, im);
        self.turned = turned;
        (self.re, self.im) = (0.0, 0.0);
    }

    /// Its strength, when it hums.
    fn hums(&self) -> Option<f32> {
        (self.sure >= SURE).then_some(self.size)
    }

    /// How far it is from where it should be, Hz.
    fn off(&self) -> f32 {
        self.turn / (TAU * LOOK)
    }
}

/// The hum taken out: it finds which mains they are, how fast exactly, and
/// which harmonics there are, and puts a notch on each of those.
#[derive(Debug, Clone)]
pub struct Humming {
    rate: f32,
    on: bool,
    /// What is listened to: the low part, one sample in `every`.
    low: Biquad,
    every: usize,
    skipped: usize,
    /// The samples of a look, and those that came.
    look: usize,
    come: usize,
    tones: [[Tone; HARMONICS]; 2],
    /// The kind found.
    kind: usize,
    notches: [Faded; HARMONICS],
    /// Where each notch is now; 0: nowhere.
    at: [f32; HARMONICS],
}

impl Humming {
    pub fn new(rate: f32, on: bool) -> Humming {
        let every = (rate / 3000.0).round().max(1.0) as usize;
        Humming {
            rate,
            on,
            low: Biquad::new(Coefficients::new(
                Shape::LowPass,
                f64::from(rate),
                700.0,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            )),
            every,
            skipped: 0,
            look: (rate / every as f32 * LOOK).round() as usize,
            come: 0,
            tones: Default::default(),
            kind: 0,
            notches: Default::default(),
            at: [0.0; HARMONICS],
        }
    }

    pub fn set(&mut self, on: bool) {
        if self.on && !on {
            for f in &mut self.notches {
                f.go(None, (self.rate / 50.0) as u32);
            }
            self.tones = Default::default();
            self.at = [0.0; HARMONICS];
            self.come = 0;
        }
        self.on = on;
    }

    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        if self.on {
            for frame in sound.chunks_exact(channels) {
                let mid = frame.iter().sum::<f32>() / channels as f32;
                let low = self.low.run(0, f64::from(mid)) as f32;
                self.skipped += 1;
                if self.skipped == self.every {
                    self.skipped = 0;
                    self.hear(low);
                }
            }
        }
        for f in &mut self.notches {
            f.block(sound, channels);
        }
    }

    fn hear(&mut self, x: f32) {
        let turns = self.come as f32 * LOOK / self.look as f32;
        for (kind, tones) in MAINS.iter().zip(&mut self.tones) {
            // One turn's sine and cosine give those of its harmonics.
            let (s1, c1) = (TAU * (kind * turns).fract()).sin_cos();
            let (mut c, mut s) = (c1, s1);
            for t in tones {
                t.re += x * c;
                t.im -= x * s;
                (c, s) = (c * c1 - s * s1, c * s1 + s * c1);
            }
        }
        self.come += 1;
        if self.come == self.look {
            self.come = 0;
            self.decide();
        }
    }

    /// After each look: which mains, and where the notches go.
    fn decide(&mut self) {
        let count = self.look as f32;
        for tones in &mut self.tones {
            for (i, t) in tones.iter_mut().enumerate() {
                t.look(count, i + 1);
            }
        }
        let much = |kind: usize| self.tones[kind].iter().filter_map(Tone::hums).sum::<f32>();
        let other = 1 - self.kind;
        if much(other) > 2.0 * much(self.kind) {
            self.kind = other;
        }
        // The mains' own speed: what the higher harmonics say weighs more,
        // they are off by more.
        let (mut off, mut weight) = (0.0, 0.0);
        for (i, t) in self.tones[self.kind].iter().enumerate() {
            if let Some(much) = t.hums() {
                let w = much * (i + 1) as f32;
                off += w * t.off() / (i + 1) as f32;
                weight += w;
            }
        }
        let hz = MAINS[self.kind] + if weight > 0.0 { off / weight } else { 0.0 };
        for i in 0..HARMONICS {
            let hums = self.tones[self.kind][i].hums().is_some();
            let to = if hums { hz * (i + 1) as f32 } else { 0.0 };
            // Moved when it matters: a tenth of the notch's width.
            if (to - self.at[i]).abs() > 0.1 * WIDE as f32 {
                self.at[i] = to;
                let to = f64::from(to);
                let c = (to > 0.0).then(|| {
                    Coefficients::new(Shape::Notch, f64::from(self.rate), to, to / WIDE, 0.0)
                });
                self.notches[i].go(c, (self.rate * 0.1) as u32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{level, level_at, tone, voice};

    #[test]
    fn the_high_pass_is_butterworths_in_both_slopes() {
        let at = |steep, hz: f64| -> f64 {
            let set = Cut {
                on: true,
                hz: 100.0,
                steep,
            };
            let f = set.filters(48_000.0);
            let each = f.iter().flatten();
            each.map(|c| c.decibels_at(48_000.0, hz)).sum()
        };
        for (steep, octave) in [(false, -12.3), (true, -24.1)] {
            assert!(
                (at(steep, 100.0) + 3.01).abs() < 0.1,
                "{}",
                at(steep, 100.0)
            );
            assert!(
                (at(steep, 50.0) - octave).abs() < 0.1,
                "{}",
                at(steep, 50.0)
            );
            assert!(at(steep, 1000.0).abs() < 0.01);
        }
    }

    #[test]
    fn it_is_turned_off_and_on_without_a_step() {
        let mut c = Cutting::new(48_000.0, Cut::default());
        let mut sound = tone(48_000.0, 300.0, -6.0, 48_000);
        for (i, block) in sound.chunks_mut(480).enumerate() {
            c.set(Cut {
                on: i % 20 < 10,
                hz: 200.0,
                steep: true,
            });
            c.block(block, 1);
        }
        let most = sound
            .windows(2)
            .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        // A tone of 300 Hz moves by 0.0197 a frame at the most.
        assert!(most < 0.03, "{most}");
    }

    /// Hum as it is: a mains' speed a little off, some of its harmonics.
    fn hum(rate: f32, hz: f32, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        for (h, db) in [(1.0, -40.0), (2.0, -34.0), (3.0, -42.0), (6.0, -50.0)] {
            for (o, s) in out.iter_mut().zip(tone(rate, hz * h, db, frames)) {
                *o += s;
            }
        }
        out
    }

    #[test]
    fn hum_goes_and_the_voice_stays() {
        for (rate, mains) in [
            (48_000.0, 50.0),
            (44_100.0, 60.0),
            (48_000.0, 49.9),
            (96_000.0, 60.1),
        ] {
            let frames = rate as usize * 12;
            let voice = voice(rate, frames, -12.0);
            let hum = hum(rate, mains, frames);
            let mut sound: Vec<f32> = voice.iter().zip(&hum).map(|(a, b)| a + b).collect();
            let mut h = Humming::new(rate, true);
            for block in sound.chunks_mut((rate / 100.0) as usize) {
                h.block(block, 1);
            }
            // The last pause, and the last second somebody speaks.
            let second = rate as usize;
            let (pause, speech) = (
                11 * second + second / 4..12 * second,
                10 * second..11 * second,
            );
            for harmonic in [1.0, 2.0, 3.0, 6.0] {
                let at = |s: &[f32]| level_at(&s[pause.clone()], rate, mains * harmonic);
                let (was, is) = (at(&hum), at(&sound));
                assert!(is < was - 20.0, "{rate} {mains} x{harmonic}: {was} {is}");
            }
            let (was, is) = (level(&voice[speech.clone()]), level(&sound[speech]));
            assert!((was - is).abs() < 0.7, "{rate} {mains}: {was} {is}");
        }
    }

    #[test]
    fn a_voice_without_hum_is_left_as_it_is() {
        let raw = voice(48_000.0, 48_000 * 10, -12.0);
        let mut sound = raw.clone();
        let mut h = Humming::new(48_000.0, true);
        sound.chunks_mut(480).for_each(|b| h.block(b, 1));
        assert_eq!(h.at, [0.0; HARMONICS]);
        assert_eq!(sound, raw);
    }
}
