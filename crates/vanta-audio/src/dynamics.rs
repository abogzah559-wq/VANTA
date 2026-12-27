//! What follows the level: the noise gate and the compressor (`06` M3).
//!
//! The compressor is the feed-forward one of Giannoulis, Massberg and
//! Reiss ("Digital Dynamic Range Compressor Design", 2012): the level in
//! decibels, a static curve with a soft knee, and a smooth decoupled
//! detector behind it.

use crate::biquad::{Biquad, Coefficients, Shape, CHANNELS};
use crate::level::{decibels, gain, held, keep, Ramp, SILENCE};

/// The compressor's settings.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Compressor {
    pub on: bool,
    pub threshold: f32,
    pub ratio: f32,
    pub knee: f32,
    pub attack: f32,
    pub release: f32,
    /// The release follows the sound: short for a single peak, long for
    /// speech that goes on.
    pub auto_release: bool,
    /// Decibels added after; [`Compressor::even`] when it is automatic.
    pub make_up: f32,
    pub auto_make_up: bool,
    /// How much of the sound is the compressed one: 1 is all of it.
    pub mix: f32,
    /// The level is the loudness of the last moments, not the peaks.
    pub rms: bool,
    /// What is lower than this does not count for the level.
    pub side_cut: f32,
}

impl Default for Compressor {
    /// "Even voice".
    fn default() -> Self {
        Compressor {
            on: true,
            threshold: -24.0,
            ratio: 3.0,
            knee: 9.0,
            attack: 8.0,
            release: 160.0,
            auto_release: true,
            make_up: 0.0,
            auto_make_up: true,
            mix: 1.0,
            rms: true,
            side_cut: 90.0,
        }
    }
}

impl Compressor {
    /// How many decibels a steady sound of `level` is turned down.
    pub fn reduction(&self, level: f32) -> f32 {
        if !self.on {
            return 0.0;
        }
        let over = level - self.threshold;
        let slope = 1.0 - 1.0 / self.ratio;
        if 2.0 * over <= -self.knee {
            0.0
        } else if 2.0 * over >= self.knee {
            slope * over
        } else {
            let into = over + self.knee / 2.0;
            slope * into * into / (2.0 * self.knee)
        }
    }

    /// The automatic make-up: half of what the loudest sound loses.
    pub fn even(&self) -> f32 {
        self.reduction(0.0) / 2.0
    }

    /// How much of the sound goes through it: turned off none, whatever it
    /// was doing a moment ago.
    fn share(&self) -> f32 {
        if self.on {
            self.mix
        } else {
            0.0
        }
    }

    fn added(&self) -> f32 {
        if !self.on {
            0.0
        } else if self.auto_make_up {
            self.even()
        } else {
            self.make_up
        }
    }
}

/// The time the loudness is taken over, and the crest for the release.
const LOUDNESS: f32 = 10.0;
const CREST: f32 = 200.0;
/// The longest automatic release.
const LONGEST: f32 = 1000.0;

/// A compressor at work.
#[derive(Debug, Clone)]
pub struct Compressing {
    rate: f32,
    set: Compressor,
    side: Biquad,
    square: f32,
    peak: f32,
    mean: f32,
    count: u32,
    held: f32,
    smooth: f32,
    added: f32,
    mix: Ramp,
    keep_loudness: f32,
    keep_crest: f32,
    keep_attack: f32,
    keep_release: f32,
    keep_added: f32,
}

impl Compressing {
    pub fn new(rate: f32, set: Compressor) -> Compressing {
        let mut c = Compressing {
            rate,
            set,
            side: Biquad::new(side(&set, rate)),
            square: 0.0,
            peak: 0.0,
            mean: 0.0,
            count: 0,
            held: 0.0,
            smooth: 0.0,
            added: set.added(),
            mix: Ramp::at(set.share()),
            keep_loudness: keep(LOUDNESS, rate),
            keep_crest: keep(CREST, rate),
            keep_attack: 0.0,
            keep_release: 0.0,
            keep_added: keep(7.0, rate),
        };
        c.times();
        c
    }

    fn times(&mut self) {
        self.keep_attack = keep(self.set.attack, self.rate);
        self.keep_release = keep(self.set.release, self.rate);
    }

    /// Other settings. The gain is smoothed as it is: nothing jumps.
    pub fn set(&mut self, set: Compressor) {
        if set != self.set {
            if self.rests() {
                // What it was doing when it was turned off is long past.
                (self.held, self.smooth, self.added) = (0.0, 0.0, 0.0);
                (self.square, self.peak, self.mean) = (0.0, 0.0, 0.0);
                self.side.forget();
            }
            self.set = set;
            self.times();
            self.side
                .go(side(&set, self.rate), (self.rate / 50.0) as u32);
            self.mix.go(set.share(), (self.rate / 50.0) as u32);
        }
    }

    /// It is off, and has let go of the sound.
    fn rests(&self) -> bool {
        !self.set.on && self.mix.rests_at(0.0)
    }

    /// A block of interleaved frames; the most it was turned down.
    pub fn block(&mut self, sound: &mut [f32], channels: usize) -> f32 {
        let mut most = 0f32;
        if self.rests() {
            return most;
        }
        let added = self.set.added();
        for frame in sound.chunks_exact_mut(channels) {
            self.side.advance();
            let mut loudest = 0f32;
            for (c, s) in frame.iter().enumerate().take(CHANNELS) {
                loudest = loudest.max((self.side.run(c, f64::from(*s)) as f32).abs());
            }
            let square = loudest * loudest;
            self.square = square + self.keep_loudness * (self.square - square);
            let level = if self.set.rms {
                // A tone's peak is 3 dB over its loudness: told as peaks
                // are, so that a threshold means the same for both.
                decibels((2.0 * self.square).sqrt())
            } else {
                decibels(loudest)
            };
            let down = self.set.reduction(level);
            if self.set.auto_release {
                self.follow(square);
            }
            let keep_release = self.keep_release;
            self.held = down.max(down + keep_release * (self.held - down));
            self.smooth = self.held + self.keep_attack * (self.smooth - self.held);
            self.added = added + self.keep_added * (self.added - added);
            most = most.max(self.smooth);
            let mix = self.mix.step();
            let g = 1.0 + mix * (gain(self.added - self.smooth) - 1.0);
            for s in frame {
                *s *= g;
            }
        }
        most
    }

    /// The release for the sound of now: twice the longest over the crest
    /// factor's square ("Parameter Automation in a Dynamic Range
    /// Compressor", 2013).
    fn follow(&mut self, square: f32) {
        self.peak = square.max(square + self.keep_crest * (self.peak - square));
        self.mean = square + self.keep_crest * (self.mean - square);
        // It moves over a fifth of a second: once in some frames is enough.
        self.count = self.count.wrapping_add(1);
        if self.count.is_multiple_of(16) {
            let crest = self.peak / self.mean.max(1e-12);
            self.keep_release = keep((2.0 * LONGEST / crest.max(2.0)).max(40.0), self.rate);
        }
    }
}

fn side(set: &Compressor, rate: f32) -> Coefficients {
    Coefficients::new(
        Shape::HighPass,
        f64::from(rate),
        f64::from(set.side_cut),
        std::f64::consts::FRAC_1_SQRT_2,
        0.0,
    )
}

/// The noise gate's settings.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Gate {
    pub on: bool,
    pub threshold: f32,
    /// How much further down each decibel under the threshold goes; `None`:
    /// a hard gate, all the way down.
    pub ratio: Option<f32>,
    pub attack: f32,
    pub hold: f32,
    pub release: f32,
    /// It opens for a voice, whatever its level, and not for what is none.
    pub smart: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Gate {
            on: true,
            threshold: -45.0,
            ratio: Some(2.0),
            attack: 3.0,
            hold: 150.0,
            release: 180.0,
            smart: true,
        }
    }
}

/// It closes this much below where it opens.
const HYSTERESIS: f32 = 3.0;
/// It hears the sound this much before it lets it by, ms.
pub const AHEAD: f32 = 5.0;
/// As far down as it goes.
const SHUT: f32 = -80.0;
/// The voice is there when the noise engine is this sure.
const VOICE: f32 = 0.5;
/// A model that is less sure than this, for so long (s), hears no voice at
/// all; its sound is as one so far under where the gate opens, decibels.
const NO_VOICE: f32 = 0.3;
const SO_LONG: f32 = 0.12;
const UNDER: f32 = 12.0;

/// Who speaks, as far as the noise engine knows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Speaker {
    /// How sure it is that somebody does; none: it is not asked.
    pub voice: Option<f32>,
    /// It is a model: it also knows when nobody does.
    pub model: bool,
}

/// A gate at work.
#[derive(Debug, Clone)]
pub struct Gating {
    rate: f32,
    channels: usize,
    set: Gate,
    /// The sound on its way: [`AHEAD`] of it, or nothing.
    line: Vec<f32>,
    at: usize,
    peak: f32,
    open: bool,
    held: u32,
    /// The frames nobody spoke in, as a model has it.
    alone: f32,
    now: f32,
    keep_peak: f32,
}

impl Gating {
    pub fn new(rate: f32, channels: usize, set: Gate) -> Gating {
        Gating::knowing(rate, channels, set, 0)
    }

    /// For sound of which it is known who speaks `ahead` frames before it
    /// comes ([`Speaker`]).
    pub fn knowing(rate: f32, channels: usize, set: Gate, ahead: usize) -> Gating {
        Gating {
            rate,
            channels,
            set,
            line: vec![0.0; Gating::delay(rate).saturating_sub(ahead) * channels],
            at: 0,
            peak: 0.0,
            open: false,
            held: 0,
            alone: 0.0,
            now: 0.0,
            keep_peak: keep(8.0, rate),
        }
    }

    /// The frames it has to know of a word before it.
    pub fn delay(rate: f32) -> usize {
        (AHEAD * rate / 1000.0).round() as usize
    }

    /// The frames it holds the sound back.
    pub fn waits(&self) -> usize {
        self.line.len() / self.channels
    }

    pub fn set(&mut self, set: Gate) {
        self.set = set;
    }

    /// Where the gain is to go for a sound of `level`.
    fn aim(&self, level: f32) -> f32 {
        if self.open {
            return 0.0;
        }
        match self.set.ratio {
            None => SHUT,
            Some(ratio) => ((level - self.set.threshold).min(0.0) * (ratio - 1.0)).max(SHUT),
        }
    }

    /// A block of interleaved frames, and who speaks in it. The most it was
    /// turned down.
    pub fn block(&mut self, sound: &mut [f32], channels: usize, who: Speaker) -> f32 {
        let hold = (self.set.hold * self.rate / 1000.0) as u32;
        let up = -SHUT / (self.set.attack.max(0.1) * self.rate / 1000.0);
        let down = keep(self.set.release / 3.0, self.rate);
        let spoken = self.set.smart && who.voice.is_some_and(|v| v >= VOICE);
        if who.model && who.voice.is_some_and(|v| v < NO_VOICE) {
            self.alone += (sound.len() / channels) as f32;
        } else {
            self.alone = 0.0;
        }
        let nobody = self.set.smart && self.alone >= SO_LONG * self.rate;
        let mut most = 0f32;
        let resting = !self.set.on && self.now > -0.001;
        for frame in sound.chunks_exact_mut(channels) {
            if resting {
                for s in frame {
                    *s = held(&mut self.line, &mut self.at, *s);
                }
                continue;
            }
            let loudest = frame.iter().fold(0f32, |m, s| m.max(s.abs()));
            self.peak = loudest.max(self.peak * self.keep_peak);
            let mut level = decibels(self.peak);
            if nobody {
                level = level.min(self.set.threshold - UNDER);
            }
            let opens = self.set.threshold - if self.open { HYSTERESIS } else { 0.0 };
            if spoken || !self.set.on || level >= opens {
                self.open = true;
                self.held = hold;
            } else if self.held > 0 {
                self.held -= 1;
            } else {
                self.open = false;
            }
            let aim = self.aim(level);
            self.now = if aim > self.now {
                // Opening takes the attack from all the way down.
                (self.now + up).min(aim)
            } else {
                aim + down * (self.now - aim)
            };
            most = most.max(-self.now);
            let g = gain(self.now);
            for s in frame {
                *s = held(&mut self.line, &mut self.at, *s) * g;
            }
        }
        most
    }
}

/// The level of a block's loudest sample.
pub fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(SILENCE, |m, s| {
        if s.is_finite() {
            m.max(decibels(*s))
        } else {
            m
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(db: f32, hz: f32, frames: usize) -> Vec<f32> {
        let step = std::f32::consts::TAU * hz / RATE;
        (0..frames)
            .map(|n| gain(db) * (step * n as f32).sin())
            .collect()
    }

    /// The loudest of the last half: once it has settled.
    fn settled(sound: &[f32]) -> f32 {
        peak(&sound[sound.len() / 2..])
    }

    #[test]
    fn the_static_curve_is_the_one_of_the_paper() {
        let c = Compressor {
            threshold: -20.0,
            ratio: 4.0,
            knee: 10.0,
            ..Compressor::default()
        };
        assert_eq!(c.reduction(-30.0), 0.0);
        assert_eq!(c.reduction(-25.0), 0.0);
        // In the middle of the knee: slope × knee / 8.
        assert!((c.reduction(-20.0) - 0.75 * 10.0 / 8.0).abs() < 1e-4);
        assert!((c.reduction(-15.0) - 0.75 * 5.0).abs() < 1e-4);
        assert!((c.reduction(0.0) - 15.0).abs() < 1e-4);
    }

    #[test]
    fn a_steady_sound_comes_out_where_the_curve_says() {
        for rms in [false, true] {
            for db in [-40.0f32, -24.0, -18.0, -12.0, -6.0, -1.0] {
                let set = Compressor {
                    auto_make_up: false,
                    make_up: 0.0,
                    // Slow: a tone's own swing is not followed.
                    release: 1000.0,
                    auto_release: false,
                    attack: 1.0,
                    rms,
                    ..Compressor::default()
                };
                let mut sound = tone(db, 997.0, 96_000);
                Compressing::new(RATE, set).block(&mut sound, 1);
                let (is, says) = (settled(&sound), db - set.reduction(db));
                assert!((is - says).abs() < 0.2, "rms {rms} {db}: {is} {says}");
            }
        }
    }

    /// Turned off, it is gone within a fiftieth of a second, however long
    /// its release is; and what it did then is not there when it is turned
    /// on again.
    #[test]
    fn turned_off_it_lets_go_at_once() {
        let on = Compressor {
            on: true,
            threshold: -40.0,
            ratio: 10.0,
            release: 1000.0,
            auto_release: false,
            auto_make_up: false,
            ..Compressor::default()
        };
        let mut c = Compressing::new(48_000.0, on);
        assert!(c.block(&mut tone(-6.0, 1000.0, 48_000), 1) > 25.0);
        c.set(Compressor { on: false, ..on });
        let mut after = tone(-6.0, 1000.0, 4800);
        c.block(&mut after, 1);
        let same = tone(-6.0, 1000.0, 4800);
        assert_eq!(after[1200..], same[1200..]);
        c.set(on);
        let mut quiet = tone(-60.0, 1000.0, 4800);
        c.block(&mut quiet, 1);
        assert!((settled(&quiet) + 60.0).abs() < 0.1, "{}", settled(&quiet));
    }

    #[test]
    fn the_gate_opens_before_the_word_and_closes_after_its_hold() {
        let set = Gate {
            ratio: None,
            smart: false,
            ..Gate::default()
        };
        let mut gate = Gating::new(RATE, 1, set);
        // Noise under the threshold, half a second of a voice, noise again.
        let mut sound = tone(-60.0, 300.0, 48_000);
        let voice = 24_000..48_000;
        sound[voice.clone()].copy_from_slice(&tone(-20.0, 1000.0, 24_000));
        sound.extend(tone(-60.0, 300.0, 48_000));
        let raw = sound.clone();
        gate.block(&mut sound, 1, Speaker::default());
        let late = Gating::delay(RATE);
        assert!(settled(&sound[..24_000]) < -110.0);
        // Its first cycle is whole: the gate heard it 5 ms before.
        for n in voice.start + 48..voice.end {
            let (is, was) = (sound[n + late], raw[n]);
            assert!((is - was).abs() < 0.002, "{n}: {is} {was}");
        }
        // Still open 1 ms before the hold is over (its level falls for some
        // ms first), shut well after.
        let hold = (set.hold * RATE / 1000.0) as usize;
        let level = |n: usize| peak(&sound[n..n + 480]);
        assert!(level(voice.end + hold - 48) > -61.0);
        assert!(level(voice.end + hold + 24_000) < -110.0);
    }

    /// A key is loud and nobody speaks: the model knows. Only a model does,
    /// and only when the gate asks it; a word that begins opens it at once.
    #[test]
    fn what_a_model_knows_for_no_voice_does_not_open_it() {
        let set = Gate {
            threshold: -40.0,
            ratio: Some(2.0),
            ..Gate::default()
        };
        let deaf = Gate {
            smart: false,
            ..set
        };
        let through = |set: Gate, model: bool, voice: f32| {
            let mut gate = Gating::new(RATE, 1, set);
            let mut sound = tone(-20.0, 1000.0, 96_000);
            let who = Speaker {
                voice: Some(voice),
                model,
            };
            sound.chunks_mut(480).for_each(|b| {
                gate.block(b, 1, who);
            });
            (gate, settled(&sound))
        };
        let (mut gate, shut) = through(set, true, 0.0);
        assert!((shut + 20.0 + UNDER).abs() < 0.5, "{shut}");
        for (set, model, voice) in [(set, true, 0.4), (set, false, 0.0), (deaf, true, 0.0)] {
            let (_, open) = through(set, model, voice);
            assert!((open + 20.0).abs() < 0.1, "{model} {voice}: {open}");
        }
        let mut word = tone(-20.0, 1000.0, 4800);
        let sure = Speaker {
            voice: Some(1.0),
            model: true,
        };
        gate.block(&mut word, 1, sure);
        assert!((peak(&word[480..]) + 20.0).abs() < 0.1);
    }

    #[test]
    fn an_expander_turns_down_by_its_ratio_and_a_voice_opens_it() {
        let set = Gate {
            threshold: -40.0,
            ratio: Some(2.0),
            ..Gate::default()
        };
        let mut sound = tone(-50.0, 1000.0, 96_000);
        Gating::new(RATE, 1, set).block(&mut sound, 1, Speaker::default());
        assert!((settled(&sound) + 60.0).abs() < 1.0, "{}", settled(&sound));
        let mut sound = tone(-50.0, 1000.0, 96_000);
        let sure = Speaker {
            voice: Some(0.9),
            model: false,
        };
        Gating::new(RATE, 1, set).block(&mut sound, 1, sure);
        assert!((settled(&sound) + 50.0).abs() < 0.1);
    }
}
