//! What is done to the top of the sound only (`06` M3): clicks of a
//! keyboard and a mouse, sharp "s" sounds, and a little air added.

use crate::biquad::{Biquad, Coefficients, Shape, CHANNELS};
use crate::level::{decibels, gain, held, keep, within, Ramp};

/// It hears a click this much before it lets it by, ms.
pub const AHEAD: f32 = 0.5;
/// The bands a click is looked for in: half an octave each, 2 to 8 kHz.
const LOOKED: [f32; 4] = [2380.0, 3364.0, 4757.0, 6727.0];
/// How much louder than a moment ago a band is in a click, decibels.
const SUDDEN: f32 = 10.0;
/// Quieter than this no click is heard.
const FAINT: f32 = -70.0;
/// The part of the sound a click is in is everything over this, Hz.
const SPLIT: f64 = 1500.0;
/// The gain that part goes down to: with what the split's own phase takes,
/// 18 dB at the deepest.
const DEEPEST: f32 = 0.21;
/// The same where all of the sound goes down.
const WHOLE: f32 = 0.126;
/// It stays down this long after a click began, and comes back in this, ms.
const HOLD: f32 = 15.0;
const BACK: f32 = 25.0;
/// The bands are compared once in so many frames.
const EVERY: usize = 8;
/// Somebody speaks when it sounds like it for so long; a key under a hand
/// does for a moment only. A word goes on over a pause of so much. Ms.
const LASTS: f32 = 60.0;
const WORD: f32 = 120.0;
/// The desk under the keys rings so long after a click began, and what is
/// heard is the click for so long. Ms.
const RINGS: f32 = 40.0;
const AFTER: f32 = 60.0;

/// Clicks taken away.
#[derive(Debug, Clone)]
pub struct Clicks {
    rate: f32,
    strength: f32,
    bands: [Biquad; 4],
    /// Each band now, and what it was like before; amplitudes.
    fast: [f32; 4],
    slow: [f32; 4],
    /// The voice's own band, now and at its quietest.
    low: Biquad,
    speech: f32,
    least: f32,
    /// How much it sounded like a voice in the last [`LASTS`], and how sure
    /// it is that somebody speaks.
    alike: Vec<f32>,
    turn: usize,
    speaks: f32,
    /// The frames until the last click is over.
    after: u32,
    split: Biquad,
    channels: usize,
    line: Vec<f32>,
    at: usize,
    come: usize,
    held: u32,
    aim: f32,
    now: f32,
    /// The same for what is under [`SPLIT`]: where nobody speaks.
    rings: u32,
    aim_low: f32,
    now_low: f32,
    keep_fast: f32,
    keep_slow: f32,
    keep_calm: f32,
    keep_still: f32,
    keep_word: f32,
    keep_speech: f32,
    keep_over: f32,
    keep_down: f32,
    keep_back: f32,
}

impl Clicks {
    pub fn new(rate: f32, channels: usize) -> Clicks {
        Clicks::hearing(rate, channels, 0)
    }

    /// For sound whose clicks are heard `ahead` frames before it comes.
    pub fn hearing(rate: f32, channels: usize, ahead: usize) -> Clicks {
        let control = rate / EVERY as f32;
        let band = |hz: f32| Biquad::new(Coefficients::band(f64::from(rate), f64::from(hz), 2.9));
        Clicks {
            rate,
            strength: 0.0,
            bands: LOOKED.map(band),
            fast: [0.0; 4],
            slow: [1.0; 4],
            low: Biquad::new(Coefficients::band(f64::from(rate), 400.0, 0.5)),
            speech: 0.0,
            least: 1.0,
            alike: vec![0.0; (LASTS * control / 1000.0) as usize],
            turn: 0,
            speaks: 0.0,
            after: 0,
            split: Biquad::new(Coefficients::new(
                Shape::LowPass,
                f64::from(rate),
                SPLIT,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            )),
            channels,
            line: vec![0.0; Clicks::delay(rate).saturating_sub(ahead) * channels],
            at: 0,
            come: 0,
            held: 0,
            aim: 1.0,
            now: 1.0,
            rings: 0,
            aim_low: 1.0,
            now_low: 1.0,
            keep_fast: keep(2.0, rate),
            // Up within a click, and down over some of a voice's turns: each
            // of those is a little burst too. Where nobody speaks the next
            // key is soon looked for.
            keep_slow: keep(3.0, control),
            keep_calm: keep(40.0, control),
            keep_still: keep(15.0, control),
            keep_word: keep(12.0, rate),
            keep_speech: keep(15.0, rate),
            keep_over: keep(WORD, control),
            keep_down: keep(0.15, rate),
            keep_back: keep(BACK / 2.0, rate),
        }
    }

    /// The frames it hears a click before it.
    pub fn delay(rate: f32) -> usize {
        (AHEAD * rate / 1000.0).round() as usize
    }

    /// The frames it holds the sound back.
    pub fn waits(&self) -> usize {
        self.line.len() / self.channels
    }

    /// 0: off, to 1.
    pub fn set(&mut self, strength: f32) {
        self.strength = within(strength, 0.0, 1.0, 0.0);
    }

    /// What is heard now is a click, and nobody speaks: no reason to open
    /// the gate.
    pub fn alone(&self) -> bool {
        self.strength > 0.0 && self.after > 0 && self.speaks < 0.5
    }

    /// A block of interleaved frames; `heard` is the same sound with its
    /// noise, one channel, in which a click is looked for, and `voice` how
    /// much it sounds like somebody speaking. The most a click was turned
    /// down, decibels.
    pub fn block(&mut self, sound: &mut [f32], channels: usize, heard: &[f32], voice: f32) -> f32 {
        let mut least = 1f32;
        let resting = self.strength == 0.0 && self.now.min(self.now_low) > 0.999;
        for (frame, heard) in sound.chunks_exact_mut(channels).zip(heard) {
            if !resting {
                self.hear(*heard, voice);
                let (down, back) = (self.keep_down, self.keep_back);
                let go = |now: &mut f32, aim: f32| {
                    *now = aim + if aim < *now { down } else { back } * (*now - aim);
                };
                go(&mut self.now, self.aim);
                go(&mut self.now_low, self.aim_low);
                least = least.min(self.now);
            }
            for (c, s) in frame.iter_mut().enumerate().take(CHANNELS) {
                let was = held(&mut self.line, &mut self.at, *s);
                // Whole while the gain is one: the split is only there while
                // a click is.
                let low = self.split.run(c, f64::from(was)) as f32;
                *s = if resting {
                    was
                } else {
                    self.now_low * low + self.now * (was - low)
                };
            }
        }
        -decibels(least)
    }

    fn hear(&mut self, mid: f32, voice: f32) {
        for (band, fast) in self.bands.iter_mut().zip(&mut self.fast) {
            let now = (band.run(0, f64::from(mid)) as f32).abs();
            *fast = now.max(*fast * self.keep_fast);
        }
        let low = (self.low.run(0, f64::from(mid)) as f32).abs();
        // Slowly up: a click has some of this band too, but for no time.
        let keep = if low > self.speech {
            self.keep_word
        } else {
            self.keep_speech
        };
        self.speech = low + keep * (self.speech - low);
        self.held = self.held.saturating_sub(1);
        self.after = self.after.saturating_sub(1);
        self.rings = self.rings.saturating_sub(1);
        self.come += 1;
        if self.come < EVERY {
            return;
        }
        self.come = 0;
        // Louder at once in every band: a click. By how much, the least.
        let mut sudden = f32::MAX;
        for (fast, slow) in self.fast.iter().zip(&mut self.slow) {
            let level = decibels(*fast);
            sudden = sudden.min(if level > FAINT {
                level - decibels(*slow)
            } else {
                0.0
            });
            let keep = if *fast > *slow {
                self.keep_slow
            } else if self.speaks > 0.1 {
                self.keep_calm
            } else {
                self.keep_still
            };
            *slow = (fast + keep * (*slow - fast)).max(1e-6);
        }
        // A voice has its own band going when its "t" or "k" comes.
        self.least = (self.least * 1.0002).min(self.speech).max(gain(FAINT));
        let speaks = ((decibels(self.speech) - decibels(self.least) - 14.0) / 10.0).clamp(0.0, 1.0);
        self.alike[self.turn] = speaks.max(within(voice, 0.0, 1.0, 0.0));
        self.turn = (self.turn + 1) % self.alike.len();
        let lasts = self.alike.iter().fold(1f32, |m, s| m.min(*s));
        // What a click leaves behind it is half of a voice at the most.
        let lasts = (2.0 * lasts - 1.0).max(0.0);
        self.speaks = lasts.max(self.speaks * self.keep_over);
        // A voice that begins has its own band before the ones of a click.
        let bright = self.fast.iter().fold(0f32, |m, s| m.max(*s)) >= self.speech;
        if sudden >= SUDDEN {
            self.held = (HOLD * self.rate / 1000.0) as u32;
            let much = ((sudden - SUDDEN) / 8.0 + 0.4).min(1.0) * self.strength;
            let much = much * (1.0 - self.speaks);
            let deepest = if bright { WHOLE } else { DEEPEST };
            let aim = 1.0 + much * (deepest - 1.0);
            self.aim = self.aim.min(aim);
            if bright {
                self.rings = (RINGS * self.rate / 1000.0) as u32;
                self.after = (AFTER * self.rate / 1000.0) as u32;
                self.aim_low = self.aim_low.min(aim);
            }
        } else if self.held == 0 {
            self.aim = 1.0;
        }
        if self.rings == 0 {
            self.aim_low = 1.0;
        }
    }
}

/// The de-esser's settings.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Soft {
    pub on: bool,
    /// The level of the 4 to 9 kHz band it begins at, decibels.
    pub threshold: f32,
    /// As far down as it goes, decibels.
    pub range: f32,
}

impl Default for Soft {
    fn default() -> Self {
        Soft {
            on: false,
            threshold: -32.0,
            range: 6.0,
        }
    }
}

impl Soft {
    /// How far a steady "s" of `level` goes down.
    pub fn reduction(&self, level: f32) -> f32 {
        if !self.on {
            return 0.0;
        }
        let over = (level - within(self.threshold, -60.0, 0.0, -32.0)).max(0.0);
        (over * 0.75).min(within(self.range, 0.0, 12.0, 6.0))
    }
}

/// A de-esser at work: the band from 4 to 9 kHz, taken out in part.
#[derive(Debug, Clone)]
pub struct Softening {
    set: Soft,
    band: Biquad,
    level: f32,
    now: f32,
    keep_level: f32,
    keep_down: f32,
    keep_back: f32,
}

impl Softening {
    pub fn new(rate: f32, set: Soft) -> Softening {
        Softening {
            set,
            band: Biquad::new(Coefficients::band(f64::from(rate), 6000.0, 1.2)),
            level: 0.0,
            now: 0.0,
            keep_level: keep(4.0, rate),
            keep_down: keep(1.0, rate),
            keep_back: keep(40.0, rate),
        }
    }

    pub fn set(&mut self, set: Soft) {
        self.set = set;
    }

    /// A block of interleaved frames; the most it was turned down.
    pub fn block(&mut self, sound: &mut [f32], channels: usize) -> f32 {
        if !self.set.on && self.now < 0.001 {
            self.band.forget();
            self.level = 0.0;
            return 0.0;
        }
        let mut most = 0f32;
        for frame in sound.chunks_exact_mut(channels) {
            let mut part = [0f32; CHANNELS];
            let mut loudest = 0f32;
            for (c, (s, p)) in frame.iter().zip(&mut part).enumerate() {
                *p = self.band.run(c, f64::from(*s)) as f32;
                loudest = loudest.max(p.abs());
            }
            self.level = loudest.max(self.level * self.keep_level);
            let aim = self.set.reduction(decibels(self.level));
            let keep = if aim > self.now {
                self.keep_down
            } else {
                self.keep_back
            };
            self.now = aim + keep * (self.now - aim);
            most = most.max(self.now);
            let less = 1.0 - gain(-self.now);
            for (s, p) in frame.iter_mut().zip(part) {
                *s -= less * p;
            }
        }
        most
    }
}

/// How loud the added air is beside what it is made of, at the most.
const AIR: f32 = 0.35;

/// The exciter at work: harmonics of the 3 to 7 kHz band, as strong as the
/// band is and no higher than there is room for.
#[derive(Debug, Clone)]
pub struct Air {
    amount: Ramp,
    rate: f32,
    band: [Biquad; 2],
    clean: Biquad,
    level: [f32; CHANNELS],
    keep_level: f32,
}

impl Air {
    pub fn new(rate: f32) -> Air {
        let make = |shape, hz| {
            Biquad::new(Coefficients::new(
                shape,
                f64::from(rate),
                hz,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ))
        };
        Air {
            amount: Ramp::at(0.0),
            rate,
            band: [make(Shape::HighPass, 3000.0), make(Shape::LowPass, 7000.0)],
            clean: make(Shape::HighPass, 5000.0),
            level: [0.0; CHANNELS],
            keep_level: keep(10.0, rate),
        }
    }

    /// 0: off, to 1.
    pub fn set(&mut self, amount: f32) {
        let amount = within(amount, 0.0, 1.0, 0.0);
        self.amount.go(amount, (self.rate / 50.0) as u32);
    }

    pub fn block(&mut self, sound: &mut [f32], channels: usize) {
        if self.amount.rests_at(0.0) {
            self.band.iter_mut().for_each(Biquad::forget);
            self.clean.forget();
            return;
        }
        for frame in sound.chunks_exact_mut(channels) {
            let much = self.amount.step() * AIR;
            for (c, s) in frame.iter_mut().enumerate().take(CHANNELS) {
                let high = self.band[0].run(c, f64::from(*s));
                let x = self.band[1].run(c, high) as f32;
                let level = &mut self.level[c];
                *level = x.abs().max(*level * self.keep_level);
                // The second harmonic and a little of the third, whatever
                // the level: nothing above three times the band.
                let part = x / level.max(1e-5);
                let made = *level * (part * part + 0.5 * part * part * part);
                *s += much * self.clean.run(c, f64::from(made)) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{hiss, keyboard, level, level_at, noise, syllable, tone, voice};

    const RATE: f32 = 48_000.0;
    const SECOND: usize = 48_000;

    /// A key pressed: a burst that is gone after some milliseconds.
    fn key(seed: u32, db: f32) -> Vec<f32> {
        let mut out = noise(seed, 1440, gain(db));
        for (n, s) in out.iter_mut().enumerate() {
            *s *= (-(n as f32) / 200.0).exp();
        }
        out
    }

    /// A block of one channel, with nothing taken away before it.
    fn listened(c: &mut Clicks, block: &mut [f32]) -> f32 {
        let heard = block.to_vec();
        c.block(block, 1, &heard, 0.0)
    }

    fn typed(every: usize, frames: usize, db: f32) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        for (i, from) in (every..frames - 1440).step_by(every).enumerate() {
            out[from..from + 1440].copy_from_slice(&key(i as u32 + 1, db));
        }
        out
    }

    #[test]
    fn keys_go_down_and_a_voice_stays() {
        let room = hiss(77, 6 * SECOND, -62.0);
        let keys: Vec<f32> = typed(7000, 6 * SECOND, -14.0)
            .iter()
            .zip(&room)
            .map(|(a, b)| a + b)
            .collect();
        let mut out = keys.clone();
        let mut c = Clicks::new(RATE, 1);
        c.set(1.0);
        out.chunks_mut(480).for_each(|b| {
            listened(&mut c, b);
        });
        // The top of the sound, where the click is.
        let top = |s: &[f32]| {
            let hp = Coefficients::new(
                Shape::HighPass,
                f64::from(RATE),
                2500.0,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            );
            let mut s = s.to_vec();
            Biquad::new(hp).block(&mut s, 1);
            level(&s[SECOND..])
        };
        let down = top(&keys) - top(&out);
        assert!(down > 9.0, "{down}");

        let clean: Vec<f32> = voice(RATE, 6 * SECOND, -12.0)
            .iter()
            .zip(&room)
            .map(|(a, b)| a + b)
            .collect();
        let mut out = clean.clone();
        let mut c = Clicks::new(RATE, 1);
        c.set(1.0);
        out.chunks_mut(480).for_each(|b| {
            listened(&mut c, b);
        });
        let less = top(&clean) - top(&out);
        assert!(less.abs() < 0.3, "{less}");
    }

    #[test]
    fn a_key_goes_down_with_the_desk_under_it() {
        let room = hiss(77, 4 * SECOND, -65.0);
        let keys = keyboard(RATE, 4 * SECOND, -24.0);
        let sound: Vec<f32> = keys.iter().zip(&room).map(|(a, b)| a + b).collect();
        let mut out = sound.clone();
        let mut c = Clicks::new(RATE, 1);
        c.set(1.0);
        out.chunks_mut(480).for_each(|b| {
            listened(&mut c, b);
        });
        let less = level(&sound) - level(&out);
        assert!(less > 7.0, "{less}");
    }

    #[test]
    fn a_word_that_begins_with_a_t_is_whole_after_it() {
        let mut sound = hiss(77, 2 * SECOND, -62.0);
        let (from, vowel) = (SECOND, SECOND + SECOND / 25);
        for (s, k) in sound[from..].iter_mut().zip(key(3, -20.0)) {
            *s += k;
        }
        for (s, v) in sound[vowel..].iter_mut().zip(voice(RATE, SECOND, -12.0)) {
            *s += v;
        }
        let raw = sound.clone();
        let mut c = Clicks::new(RATE, 1);
        c.set(1.0);
        sound.chunks_mut(480).for_each(|b| {
            listened(&mut c, b);
        });
        // The vowel's own rise takes an eighth of a second.
        let at = vowel + SECOND / 20..vowel + SECOND / 5;
        let less = level(&raw[at.clone()]) - level(&sound[at]);
        assert!(less < 0.5, "{less}");
    }

    #[test]
    fn a_consonant_in_a_word_is_no_click() {
        // A burst like a "t" where somebody speaks.
        let mut sound = voice(RATE, 4 * SECOND, -12.0);
        let room = hiss(77, 4 * SECOND, -62.0);
        sound.iter_mut().zip(&room).for_each(|(s, r)| *s += r);
        let from = (0..SECOND)
            .find(|n| syllable(*n as f32 / RATE) > 0.95)
            .unwrap()
            + 2 * SECOND;
        for (s, k) in sound[from..].iter_mut().zip(key(3, -20.0)) {
            *s += k;
        }
        let mut c = Clicks::new(RATE, 1);
        c.set(1.0);
        let most = sound
            .chunks_mut(480)
            .map(|b| listened(&mut c, b))
            .fold(0f32, f32::max);
        assert!(most < 2.5, "{most}");
    }

    #[test]
    fn without_clicks_nothing_is_changed_but_the_time() {
        for strength in [0.0, 1.0] {
            let raw = tone(RATE, 440.0, -20.0, SECOND);
            let mut sound = raw.clone();
            let mut c = Clicks::new(RATE, 1);
            c.set(strength);
            sound.chunks_mut(480).for_each(|b| {
                listened(&mut c, b);
            });
            let late = Clicks::delay(RATE);
            for n in SECOND / 2..SECOND {
                assert!((sound[n] - raw[n - late]).abs() < 1e-4, "{strength} {n}");
            }
        }
    }

    #[test]
    fn an_s_goes_down_as_the_curve_says_and_the_rest_stays() {
        let set = Soft {
            on: true,
            threshold: -30.0,
            range: 8.0,
        };
        let after = |hz: f32, db: f32| {
            let mut sound = tone(RATE, hz, db, SECOND);
            Softening::new(RATE, set).block(&mut sound, 1);
            level_at(&sound[SECOND / 2..], RATE, hz) + 3.01
        };
        for (db, says) in [(-40.0, 0.0), (-24.0, 4.5), (-20.0, 7.5), (-6.0, 8.0)] {
            assert_eq!(set.reduction(db), says);
            let down = db - after(6000.0, db);
            assert!((down - says).abs() < 0.3, "{db}: {down} {says}");
        }
        assert!((after(500.0, -10.0) + 10.0).abs() < 0.1);
    }

    #[test]
    fn air_is_harmonics_of_the_top_and_nothing_else() {
        let mut a = Air::new(RATE);
        a.set(1.0);
        let mut sound = tone(RATE, 4500.0, -20.0, SECOND);
        a.block(&mut sound, 1);
        let at = |hz| level_at(&sound[SECOND / 2..], RATE, hz) + 3.01;
        assert!((at(4500.0) + 20.0).abs() < 0.6, "{}", at(4500.0));
        assert!((-42.0..-30.0).contains(&at(9000.0)), "{}", at(9000.0));
        assert!(at(100.0) < -80.0);
        // As much beside a quiet sound as beside a loud one.
        let mut quiet = tone(RATE, 4500.0, -50.0, SECOND);
        let mut a = Air::new(RATE);
        a.set(1.0);
        a.block(&mut quiet, 1);
        let under = level_at(&quiet[SECOND / 2..], RATE, 9000.0) + 3.01 + 30.0;
        assert!((under - at(9000.0)).abs() < 0.5);
        // A low sound gets none; none asked for, none given.
        let raw = tone(RATE, 300.0, -10.0, SECOND);
        let mut low = raw.clone();
        a.block(&mut low, 1);
        assert!(level_at(&low[SECOND / 2..], RATE, 600.0) < -70.0);
        let mut off = raw.clone();
        Air::new(RATE).block(&mut off, 1);
        assert_eq!(off, raw);
    }
}
