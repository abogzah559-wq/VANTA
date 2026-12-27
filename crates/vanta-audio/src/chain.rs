//! The whole of what is done to the microphone's sound, in its order
//! (`06` M3). All its memory is made with it; a block of sound takes none,
//! waits for nothing and cannot fail (`06` M2).
//!
//! The sound comes out the same time later whatever is on: turning
//! something on or off never moves it. The output's gain is before the
//! limiter, which is the last to touch the sound.

use crate::biquad::Biquad;
use crate::dynamics::{Compressing, Gating, Speaker};
use crate::eq::BANDS;
use crate::level::{decibels, gain, Ramp, SILENCE};
use crate::limiter::Limiting;
use crate::loudness::Loudness;
use crate::quiet::{limit, Quieting};
use crate::rumble::{Cutting, Humming};
use crate::settings::{Engine, Settings};
use crate::spectrum::{Points, Spectrum};
use crate::treble::{Air, Clicks, Softening};

/// Where the level is taken: as it comes, and after each stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Stage {
    In,
    Trim,
    Cut,
    Hum,
    Noise,
    Clicks,
    Gate,
    Soft,
    Equaliser,
    Compressor,
    Air,
    Out,
}

pub const STAGES: usize = 12;

/// What the meters show of a block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    /// The loudest sample after each [`Stage`], decibels.
    pub peaks: [f32; STAGES],
    /// As far down as each took it, decibels.
    pub clicks: f32,
    pub gate: f32,
    pub soft: f32,
    pub compressor: f32,
    pub limiter: f32,
    /// How sure it is that somebody speaks, 0 to 1.
    pub voice: f32,
    /// The noise in the room, decibels.
    pub noise: f32,
    /// LUFS of the last 400 ms, and of all since it was asked for;
    /// [`SILENCE`]: nothing was said.
    pub loudness: f32,
    pub whole: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Levels {
            peaks: [SILENCE; STAGES],
            clicks: 0.0,
            gate: 0.0,
            soft: 0.0,
            compressor: 0.0,
            limiter: 0.0,
            voice: 0.0,
            noise: SILENCE,
            loudness: SILENCE,
            whole: SILENCE,
        }
    }
}

/// A model that takes the noise away ([`crate::aside`], `06` M2).
pub trait Model: Send {
    /// The frames its answer is late by.
    fn delay(&self) -> usize;
    /// The frames of that in which it knows already who speaks.
    fn ahead(&self) -> usize {
        0
    }
    /// Whether the voice is to stay as natural as it can.
    fn natural(&mut self, _on: bool) {}
    /// Is given a block, and gives back the clean one of [`Model::delay`]
    /// frames ago with how sure it is that somebody speaks; none when it is
    /// not ready. Never waits.
    fn trade(&mut self, sound: &[f32], clean: &mut [f32]) -> Option<f32>;
}

/// The most frames handled at once; a longer block is cut.
pub(crate) const MOST: usize = 960;
/// A change is spread over this long, s.
const RAMP: f32 = 0.02;

/// Sound held back.
#[derive(Debug, Clone)]
struct Line {
    line: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(samples: usize) -> Line {
        Line {
            line: vec![0.0; samples],
            at: 0,
        }
    }

    fn block(&mut self, sound: &mut [f32]) {
        if self.line.is_empty() {
            return;
        }
        for s in sound {
            *s = std::mem::replace(&mut self.line[self.at], *s);
            self.at = (self.at + 1) % self.line.len();
        }
    }
}

pub struct Chain {
    rate: f32,
    channels: usize,
    set: Settings,
    trim: Ramp,
    cut: Cutting,
    hum: Humming,
    quiet: Quieting,
    model: Option<Box<dyn Model>>,
    /// The sound as late as the model is, for the engine without one; and
    /// one channel of it, for the clicks, a little less.
    behind: Line,
    ears: Line,
    clean: Vec<f32>,
    /// How much of the sound is the model's, and how much of what it took
    /// away stays in that.
    share: Ramp,
    stays: Ramp,
    /// Each channel's last sample while the model answered. When it is late:
    /// how far that was from the other engine's, and how much of it is
    /// still there.
    last: [f32; 2],
    apart: [f32; 2],
    healing: Ramp,
    late: u32,
    clicks: Clicks,
    /// What the clicks are looked for in: the sound with its noise, one
    /// channel, as late as the sound without it or a little before it.
    heard: Vec<f32>,
    gate: Gating,
    soft: Softening,
    bands: [Biquad; BANDS],
    compressor: Compressing,
    air: Air,
    output: Ramp,
    limiter: Limiting,
    loudness: Option<Loudness>,
    /// The sound as it came, as late as the chain is.
    raw: Line,
    kept: Vec<f32>,
    /// How much of the sound is the chain's.
    mix: Ramp,
    /// The frames until the chain has nothing old left in it.
    waking: usize,
    delay: usize,
    /// The room is listened to.
    learning: bool,
    /// The spectrum is looked at; before the equaliser and after it, and
    /// which of them are new.
    drawing: bool,
    before: Spectrum,
    after: Spectrum,
    drawn: (bool, bool),
    levels: Levels,
}

impl Chain {
    /// For sound of this rate, with one channel or two.
    pub fn new(rate: f32, channels: usize, set: Settings, model: Option<Box<dyn Model>>) -> Chain {
        let channels = channels.clamp(1, 2);
        let limiter = Limiting::new(rate, channels);
        let late = model.as_ref().map_or(0, |m| m.delay());
        // While a model has the sound, a click in it is heard and it is
        // known who speaks: nothing is held back for that once more. A gate
        // that goes by the level alone does not ask who speaks.
        let first = Clicks::delay(rate).min(late);
        let clicks = Clicks::hearing(rate, channels, first);
        let ahead = match &model {
            Some(model) if set.gate.smart => model.ahead(),
            _ => 0,
        };
        let gate = Gating::knowing(rate, channels, set.gate, ahead);
        let delay = late + clicks.waits() + gate.waits() + limiter.delay();
        let mut chain = Chain {
            rate,
            channels,
            set,
            trim: Ramp::at(gain(set.trim)),
            cut: Cutting::new(rate, set.cut),
            hum: Humming::new(rate, set.hum),
            quiet: Quieting::new(rate, channels),
            model,
            behind: Line::new(late * channels),
            ears: Line::new(late - first),
            clean: vec![0.0; MOST * channels],
            share: Ramp::at(0.0),
            stays: Ramp::at(0.0),
            last: [0.0; 2],
            apart: [0.0; 2],
            healing: Ramp::at(0.0),
            late: 0,
            clicks,
            heard: vec![0.0; MOST],
            gate,
            soft: Softening::new(rate, set.soft),
            bands: std::array::from_fn(|i| Biquad::new(set.equaliser()[i].coefficients(rate))),
            compressor: Compressing::new(rate, set.compressor),
            air: Air::new(rate),
            output: Ramp::at(gain(set.output)),
            limiter,
            loudness: Some(Loudness::new(rate)),
            raw: Line::new(delay * channels),
            kept: vec![0.0; MOST * channels],
            mix: Ramp::at(if set.on { 1.0 } else { 0.0 }),
            waking: 0,
            delay,
            learning: false,
            drawing: false,
            before: Spectrum::new(rate),
            after: Spectrum::new(rate),
            drawn: (false, false),
            levels: Levels::default(),
        };
        chain.hand_out(set);
        chain
    }

    /// The frames the sound is late by.
    pub fn delay(&self) -> usize {
        self.delay
    }

    /// Other settings: nothing in the sound steps.
    pub fn set(&mut self, set: Settings) {
        if set != self.set {
            self.hand_out(set);
        }
    }

    fn hand_out(&mut self, set: Settings) {
        let ramp = (self.rate * RAMP) as u32;
        self.set = set;
        self.trim.go(gain(set.trim), ramp);
        self.output.go(gain(set.output), ramp);
        self.cut.set(set.cut);
        self.hum.set(set.hum);
        let down = if set.engine == Engine::Off {
            0.0
        } else {
            limit(set.strength) * if set.natural { 0.8 } else { 1.0 }
        };
        // The room was learned without the trim.
        let trim = gain(set.trim);
        self.quiet.set(down, &set.room.map(|r| r * trim * trim));
        self.stays.go(gain(-down), ramp);
        if let Some(model) = &mut self.model {
            model.natural(set.natural);
        }
        self.clicks.set(set.clicks);
        self.gate.set(set.gate);
        self.soft.set(set.soft);
        for (f, b) in self.bands.iter_mut().zip(set.equaliser()) {
            f.go(b.coefficients(self.rate), ramp);
        }
        self.compressor.set(set.compressor);
        self.air.set(set.air);
        if !set.on {
            self.mix.go(0.0, ramp);
            self.waking = 0;
        } else if self.mix.rests_at(0.0) {
            // What the chain still holds is from before it was turned off.
            self.waking = self.delay + ramp as usize;
        } else {
            self.mix.go(1.0, ramp);
        }
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    /// The times the model's answer was late, since this was asked.
    pub fn late(&mut self) -> u32 {
        std::mem::take(&mut self.late)
    }

    /// Whether the spectrum is wanted.
    pub fn draw(&mut self, on: bool) {
        self.drawing = on;
    }

    /// The spectrum before the equaliser and after it, when it is new.
    pub fn drawn(&mut self) -> (Option<&Points>, Option<&Points>) {
        let (before, after) = std::mem::take(&mut self.drawn);
        (
            before.then(|| self.before.points()),
            after.then(|| self.after.points()),
        )
    }

    /// Listens to the room, while nobody speaks (`06` M3, "learn my room").
    pub fn learn(&mut self) {
        self.learning = true;
        self.quiet.learn();
    }

    /// The room since [`Chain::learn`].
    pub fn learned(&mut self) -> Option<crate::quiet::Room> {
        self.learning = false;
        let trim = gain(self.set.trim);
        self.quiet
            .learned()
            .map(|room| room.map(|r| r / (trim * trim)))
    }

    /// Loudness is told from now on.
    pub fn listen_anew(&mut self) {
        if let Some(l) = &mut self.loudness {
            l.forget();
        }
    }

    /// A block of interleaved frames, changed where it is.
    pub fn block(&mut self, sound: &mut [f32]) {
        for part in sound.chunks_mut(MOST * self.channels) {
            self.part(part);
        }
    }

    fn part(&mut self, sound: &mut [f32]) {
        let channels = self.channels;
        let kept = &mut self.kept[..sound.len()];
        kept.copy_from_slice(sound);
        self.raw.block(kept);
        let mut levels = Levels::default();
        levels.peaks[Stage::In as usize] = peak(sound);
        if self.mix.rests_at(0.0) && self.waking == 0 && !self.learning {
            // The microphone's own sound; nothing else is at work, except
            // that whoever watches is told when somebody speaks.
            if self.drawing {
                sound.iter_mut().for_each(|s| *s = number(*s));
                self.quiet.block(sound, channels);
                levels.voice = self.quiet.voice();
            }
            sound.copy_from_slice(kept);
            levels.peaks[Stage::Out as usize] = peak(sound);
            self.levels = levels;
            return;
        }
        let at = |stage: Stage, levels: &mut Levels, sound: &[f32]| {
            levels.peaks[stage as usize] = peak(sound);
        };

        for frame in sound.chunks_exact_mut(channels) {
            let g = self.trim.step();
            for s in frame {
                *s = number(*s) * g;
            }
        }
        at(Stage::Trim, &mut levels, sound);
        self.cut.block(sound, channels);
        at(Stage::Cut, &mut levels, sound);
        self.hum.block(sound, channels);
        at(Stage::Hum, &mut levels, sound);
        listen(&mut self.heard, sound, channels);
        let resting = self.set.engine == Engine::Off
            && self.model.is_none()
            && self.quiet.rests()
            && !self.learning;
        if !resting {
            levels.voice = self.noise(sound);
            levels.noise = self.quiet.noise();
        } else if self.drawing {
            // It takes nothing away, and still knows a voice.
            self.quiet.block(sound, channels);
            levels.voice = self.quiet.voice();
        } else {
            self.quiet.forget();
        }
        at(Stage::Noise, &mut levels, sound);
        let heard = &self.heard[..sound.len() / channels];
        // The sound is the same whether somebody watches or not.
        let voice = if resting { 0.0 } else { levels.voice };
        levels.clicks = self.clicks.block(sound, channels, heard, voice);
        at(Stage::Clicks, &mut levels, sound);
        // A key is no reason to open the gate, whatever it sounds like.
        let model = self.model.is_some() && self.share.rests_at(1.0);
        let sure = self.set.engine != Engine::Off && (model || !self.clicks.alone());
        let who = Speaker {
            voice: sure.then_some(levels.voice),
            model,
        };
        levels.gate = self.gate.block(sound, channels, who);
        at(Stage::Gate, &mut levels, sound);
        levels.soft = self.soft.block(sound, channels);
        at(Stage::Soft, &mut levels, sound);
        if self.drawing {
            self.drawn.0 |= self.before.hear(sound, channels).is_some();
        }
        for f in &mut self.bands {
            f.block(sound, channels);
        }
        if self.drawing {
            self.drawn.1 |= self.after.hear(sound, channels).is_some();
        }
        at(Stage::Equaliser, &mut levels, sound);
        levels.compressor = self.compressor.block(sound, channels);
        at(Stage::Compressor, &mut levels, sound);
        self.air.block(sound, channels);
        at(Stage::Air, &mut levels, sound);
        for frame in sound.chunks_exact_mut(channels) {
            let g = self.output.step();
            frame.iter_mut().for_each(|s| *s *= g);
        }
        levels.limiter = self.limiter.block(sound, channels, self.set.ceiling);

        if self.waking > 0 {
            self.waking = self.waking.saturating_sub(sound.len() / channels);
            if self.waking == 0 {
                self.mix.go(1.0, (self.rate * RAMP) as u32);
            }
            sound.copy_from_slice(&self.kept[..sound.len()]);
        } else if !self.mix.rests_at(1.0) {
            let raw = self.kept.chunks_exact(channels);
            for (frame, raw) in sound.chunks_exact_mut(channels).zip(raw) {
                let mix = self.mix.step();
                for (s, r) in frame.iter_mut().zip(raw) {
                    *s = r + mix * (*s - r);
                }
            }
        }
        if let Some(l) = &mut self.loudness {
            l.hear(sound, channels);
            levels.loudness = l.now().unwrap_or(SILENCE);
            levels.whole = l.whole().unwrap_or(SILENCE);
        }
        at(Stage::Out, &mut levels, sound);
        self.levels = levels;
    }

    /// The noise taken away by the engine chosen; how sure it is that
    /// somebody speaks.
    fn noise(&mut self, sound: &mut [f32]) -> f32 {
        let clean = &mut self.clean[..sound.len()];
        let mut said = None;
        if let Some(model) = &mut self.model {
            said = model.trade(sound, clean);
            listen(&mut self.heard, sound, self.channels);
            let frames = sound.len() / self.channels;
            self.ears.block(&mut self.heard[..frames]);
            self.behind.block(sound);
            // A model takes all the noise it finds; it goes no further down
            // than was asked for.
            let frames = clean.chunks_exact_mut(self.channels);
            for (clean, raw) in frames.zip(sound.chunks_exact(self.channels)) {
                let stays = self.stays.step();
                for (c, r) in clean.iter_mut().zip(raw) {
                    *c += stays * (r - *c);
                }
            }
        }
        // The engine without a model is always at work: when the model's
        // answer is late, this block is its.
        self.quiet.block(sound, self.channels);
        let wanted = matches!(self.set.engine, Engine::Neural | Engine::Light);
        let ramp = (self.rate * RAMP) as u32;
        let Some(voice) = said.filter(|_| wanted || !self.share.rests_at(0.0)) else {
            if !self.share.rests_at(0.0) {
                // The model's sound ends here, between two samples: what
                // the other's is away from it goes away in a while.
                self.late += u32::from(wanted);
                self.share = Ramp::at(0.0);
                self.healing = Ramp::at(1.0);
                self.healing.go(0.0, ramp);
                for ((apart, last), s) in self.apart.iter_mut().zip(self.last).zip(&*sound) {
                    *apart = last - s;
                }
            }
            self.heal(sound);
            return self.quiet.voice();
        };
        self.share.go(if wanted { 1.0 } else { 0.0 }, ramp);
        for (frame, clean) in sound
            .chunks_exact_mut(self.channels)
            .zip(clean.chunks_exact(self.channels))
        {
            let share = self.share.step();
            for (s, c) in frame.iter_mut().zip(clean) {
                *s += share * (c - *s);
            }
        }
        self.heal(sound);
        if let Some(last) = sound.last_chunk::<2>() {
            self.last = match self.channels {
                1 => [last[1]; 2],
                _ => *last,
            };
        }
        voice.clamp(0.0, 1.0)
    }

    fn heal(&mut self, sound: &mut [f32]) {
        if self.healing.rests_at(0.0) {
            return;
        }
        for frame in sound.chunks_exact_mut(self.channels) {
            let much = self.healing.step();
            for (s, apart) in frame.iter_mut().zip(self.apart) {
                *s += much * apart;
            }
        }
    }
}

/// The sound's channels as one.
fn listen(heard: &mut [f32], sound: &[f32], channels: usize) {
    for (h, frame) in heard.iter_mut().zip(sound.chunks_exact(channels)) {
        *h = frame.iter().sum::<f32>() / channels as f32;
    }
}

/// Whatever came: a number, and no louder than anything is.
fn number(s: f32) -> f32 {
    if s.is_finite() {
        s.clamp(-8.0, 8.0)
    } else {
        0.0
    }
}

fn peak(sound: &[f32]) -> f32 {
    let mut most = [0f32; 8];
    let (parts, rest) = sound.as_chunks::<8>();
    for part in parts {
        for (m, s) in most.iter_mut().zip(part) {
            *m = m.max(s.abs());
        }
    }
    decibels(most.iter().chain(rest).fold(0f32, |m, s| m.max(s.abs())))
}

/// The trim for a voice heard for some seconds, from the level of its
/// loudest sample every 10 ms (as it comes): its peaks at -12 dBFS. None
/// when nobody spoke.
pub fn trim_for(peaks: &mut [f32]) -> Option<f32> {
    peaks.sort_by(f32::total_cmp);
    let at = |part: f32| peaks.get((peaks.len() as f32 * part) as usize).copied();
    let (quiet, loud) = (at(0.1)?, at(0.95)?);
    // A voice comes and goes; a fan does not.
    (loud > -60.0 && loud - quiet > 10.0).then(|| (-12.0 - loud).clamp(-24.0, 24.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quiet;
    use crate::settings::Profile;
    use crate::testing::{hiss, level, noise, tone, voice};

    const RATE: f32 = 48_000.0;
    const SECOND: usize = 48_000;

    fn all_on() -> Settings {
        Settings {
            engine: Engine::Classic,
            hum: true,
            clicks: 0.5,
            ..Profile::Streaming.settings()
        }
    }

    #[test]
    fn off_the_sound_is_the_microphones_own() {
        for channels in [1, 2] {
            let raw = noise(9, SECOND * channels, 0.9);
            let set = Settings {
                on: false,
                ..all_on()
            };
            let mut c = Chain::new(RATE, channels, set, None);
            let mut sound = raw.clone();
            sound.chunks_mut(480 * channels).for_each(|b| c.block(b));
            let late = c.delay() * channels;
            assert_eq!(sound[late..], raw[..raw.len() - late]);
        }
    }

    /// "Muted warning" needs the voice whatever the noise engine is.
    #[test]
    fn a_voice_is_known_while_nothing_is_at_work_and_the_sound_is_the_same() {
        let noise = hiss(3, 8 * SECOND, -55.0);
        let clean = voice(RATE, 8 * SECOND, -20.0);
        let raw: Vec<f32> = clean.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let bypassed = Settings {
            on: false,
            ..all_on()
        };
        let no_noise = Settings {
            engine: Engine::Off,
            ..all_on()
        };
        for set in [bypassed, no_noise] {
            let mut watched = Chain::new(RATE, 1, set, None);
            watched.draw(true);
            let mut alone = Chain::new(RATE, 1, set, None);
            let (mut one, mut other) = (raw.clone(), raw.clone());
            let (mut said, mut silent) = (0f32, 1f32);
            let blocks = one.chunks_mut(480).zip(other.chunks_mut(480));
            for (i, (seen, unseen)) in blocks.enumerate() {
                watched.block(seen);
                alone.block(unseen);
                if i > 400 {
                    said = said.max(watched.levels().voice);
                    silent = silent.min(watched.levels().voice);
                }
                assert_eq!(alone.levels().voice, 0.0);
            }
            assert!(said > 0.8 && silent < 0.3, "{said} {silent}");
            assert_eq!(one, other);
        }
    }

    /// Turned on and off again before it had come in, it came in all the
    /// same and stayed.
    #[test]
    fn off_again_at_once_it_stays_off() {
        let raw = noise(9, SECOND, 0.5);
        let off = Settings {
            on: false,
            ..all_on()
        };
        let mut c = Chain::new(RATE, 1, off, None);
        let mut sound = raw.clone();
        for (i, block) in sound.chunks_mut(480).enumerate() {
            match i {
                20 => c.set(all_on()),
                21 => c.set(off),
                _ => {}
            }
            c.block(block);
        }
        let late = c.delay();
        assert_eq!(sound[late..], raw[..raw.len() - late]);
    }

    #[test]
    fn with_nothing_to_do_it_does_nothing() {
        let set = Settings {
            cut: crate::rumble::Cut {
                on: false,
                ..Default::default()
            },
            engine: Engine::Off,
            gate: crate::dynamics::Gate {
                on: false,
                ..Default::default()
            },
            compressor: crate::dynamics::Compressor {
                on: false,
                ..Default::default()
            },
            ..Settings::default()
        };
        let raw = tone(RATE, 500.0, -12.0, SECOND);
        let mut c = Chain::new(RATE, 1, set, None);
        let mut sound = raw.clone();
        sound.chunks_mut(441).for_each(|b| c.block(b));
        let late = c.delay();
        for n in SECOND / 2..SECOND {
            assert!((sound[n] - raw[n - late]).abs() < 1e-5, "{n}");
        }
    }

    #[test]
    fn it_is_late_by_no_more_than_the_plan_allows() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let c = Chain::new(rate, 1, all_on(), None);
            let ms = c.delay() as f32 * 1000.0 / rate;
            assert!(ms <= 7.9, "{rate}: {ms} ms");
        }
    }

    #[test]
    fn a_voice_in_a_noisy_room_comes_out_even_clean_and_under_the_ceiling() {
        for profile in Profile::ALL {
            let set = Settings {
                engine: Engine::Classic,
                ..profile.settings()
            };
            let clean = voice(RATE, 8 * SECOND, -18.0);
            let sound: Vec<f32> = clean
                .iter()
                .zip(hiss(3, 8 * SECOND, -52.0))
                .map(|(a, b)| a + b)
                .collect();
            let mut out = sound.clone();
            let mut c = Chain::new(RATE, 1, set, None);
            out.chunks_mut(480).for_each(|b| c.block(b));
            let speech = 6 * SECOND..7 * SECOND;
            let pause = 7 * SECOND + SECOND / 2..8 * SECOND;
            let apart = |s: &[f32]| level(&s[speech.clone()]) - level(&s[pause.clone()]);
            assert!(
                apart(&out) > apart(&sound) + 6.0,
                "{profile:?}: {}",
                apart(&out)
            );
            assert!(level(&out[speech.clone()]) > level(&sound[speech.clone()]) - 1.0);
            assert!(peak(&out) <= -0.99, "{profile:?}: {}", peak(&out));
        }
    }

    #[test]
    fn a_change_is_never_a_step() {
        // Everything is changed ten times a second while a low tone goes
        // through: its frames stay near each other.
        let mut c = Chain::new(RATE, 1, Settings::default(), None);
        let mut sound = tone(RATE, 220.0, -20.0, 6 * SECOND);
        let off = Settings {
            on: false,
            ..Settings::default()
        };
        let sets = [
            all_on(),
            off,
            Profile::NoisyRoom.settings(),
            Settings {
                trim: 6.0,
                output: -6.0,
                ..all_on()
            },
            Profile::QuietRoom.settings(),
        ];
        for (i, block) in sound.chunks_mut(480).enumerate() {
            if i % 10 == 0 {
                c.set(sets[i / 10 % sets.len()]);
            }
            c.block(block);
        }
        let most = sound
            .windows(2)
            .fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        // At -20 dB it moves by 0.0029 a frame; with all the gain there is
        // in these settings, by five times that.
        assert!(most < 0.02, "{most}");
    }

    #[test]
    fn anything_in_gives_numbers_out() {
        let mut seed = 77u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for (rate, channels) in [(44_100.0, 1), (48_000.0, 2), (96_000.0, 2)] {
            let mut c = Chain::new(rate, channels, Settings::default(), None);
            for round in 0..1500 {
                if round % 7 == 0 {
                    let words = std::array::from_fn(|_| match next() % 3 {
                        0 => next(),
                        1 => ((next() % 20_000) as f32 / 10.0 - 1000.0).to_bits(),
                        _ => next() % 8,
                    });
                    c.set(Settings::from_words(&words));
                }
                let frames = (next() % 1000) as usize;
                let mut sound: Vec<f32> = (0..frames * channels)
                    .map(|_| match round % 5 {
                        0 => f32::from_bits(next()),
                        1 => 0.0,
                        2 => 1e-40,
                        _ => (next() as f32 / u32::MAX as f32 - 0.5) * 4.0,
                    })
                    .collect();
                let on = c.set.on && c.mix.rests_at(1.0);
                let ceiling = gain(c.set.ceiling) + 1e-6;
                c.block(&mut sound);
                if on {
                    assert!(sound.iter().all(|s| s.abs() <= ceiling), "{rate} {round}");
                }
                assert!(c.levels.peaks.iter().skip(1).all(|p| p.is_finite()));
            }
        }
    }

    /// A model that is late now and then, and otherwise halves the sound.
    struct Late {
        line: Line,
        blocks: usize,
    }

    impl Model for Late {
        fn delay(&self) -> usize {
            960
        }
        fn trade(&mut self, sound: &[f32], clean: &mut [f32]) -> Option<f32> {
            clean.copy_from_slice(sound);
            self.line.block(clean);
            self.blocks += 1;
            (self.blocks % 50 > 5).then_some(1.0)
        }
    }

    #[test]
    fn a_model_that_is_late_leaves_no_gap() {
        let set = Settings {
            gate: crate::dynamics::Gate {
                on: false,
                ..Default::default()
            },
            compressor: crate::dynamics::Compressor {
                on: false,
                ..Default::default()
            },
            strength: 0.0,
            room: [0.0; quiet::BANDS],
            ..Settings::default()
        };
        let model = Late {
            line: Line::new(960),
            blocks: 0,
        };
        let raw = voice(RATE, 8 * SECOND, -12.0);
        let mut sound = raw.clone();
        let mut c = Chain::new(RATE, 1, set, Some(Box::new(model)));
        sound.chunks_mut(480).for_each(|b| c.block(b));
        // It is the same voice at the same moment, model or none.
        let late = c.delay();
        let speech = 6 * SECOND..7 * SECOND;
        let rest: Vec<f32> = speech.clone().map(|n| sound[n + late] - raw[n]).collect();
        let under = level(&raw[speech]) - level(&rest);
        assert!(under > 12.0, "{under}");
    }

    /// Takes everything for noise.
    struct Nothing(bool);

    impl Model for Nothing {
        fn delay(&self) -> usize {
            960
        }
        fn natural(&mut self, on: bool) {
            self.0 = on;
        }
        fn trade(&mut self, _: &[f32], clean: &mut [f32]) -> Option<f32> {
            clean.fill(if self.0 { 0.0 } else { f32::EPSILON });
            Some(0.0)
        }
    }

    /// A model takes no more than was asked for: 6 to 40 dB (`06` M3).
    #[test]
    fn as_much_of_the_noise_stays_as_was_asked_for() {
        let room = hiss(5, 3 * SECOND, -30.0);
        for (strength, natural, down) in [
            (0.0, false, 6.0),
            (0.5, false, 23.0),
            (0.5, true, 23.0 * 0.8),
            (1.0, false, 40.0),
        ] {
            let mut set = Settings {
                engine: Engine::Neural,
                strength,
                natural,
                ..Settings::RAW
            };
            set.on = true;
            let mut c = Chain::new(RATE, 1, set, Some(Box::new(Nothing(!natural))));
            let mut sound = room.clone();
            sound.chunks_mut(480).for_each(|b| c.block(b));
            let less = level(&room) - level(&sound[SECOND..]);
            assert!((less - down).abs() < 0.2, "{strength} {natural}: {less}");
            // Another setting: no step, and it goes there.
            set.strength = 0.0;
            c.set(set);
            let mut sound = room.clone();
            sound.chunks_mut(480).for_each(|b| c.block(b));
            let less = level(&room) - level(&sound[SECOND..]);
            let down = if natural { 4.8 } else { 6.0 };
            assert!((less - down).abs() < 0.2, "{strength} {natural}: {less}");
        }
    }

    /// Holds the sound at one level, away from what the other engine makes
    /// of it.
    struct Held(usize);

    impl Model for Held {
        fn delay(&self) -> usize {
            480
        }
        fn trade(&mut self, _: &[f32], clean: &mut [f32]) -> Option<f32> {
            clean.fill(0.1);
            self.0 += 1;
            (!self.0.is_multiple_of(40)).then_some(1.0)
        }
    }

    #[test]
    fn a_late_answer_is_no_click() {
        let mut set = Settings {
            engine: Engine::Neural,
            ..Settings::RAW
        };
        set.on = true;
        let mut c = Chain::new(RATE, 1, set, Some(Box::new(Held(0))));
        let mut sound = vec![0f32; 2 * SECOND];
        sound.chunks_mut(480).for_each(|b| c.block(b));
        // From 0.1 to nothing and back within 20 ms, never at once.
        let steps = sound.windows(2).map(|w| (w[1] - w[0]).abs());
        assert!(steps.fold(0f32, f32::max) < 0.1 / 900.0);
        assert!(sound[SECOND..].iter().any(|s| *s < 0.06), "it was late");
        assert_eq!((c.late(), c.late()), (5, 0));
    }

    #[test]
    fn the_trim_brings_a_voices_peaks_to_minus_twelve() {
        let sound = voice(RATE, 5 * SECOND, -30.0);
        let mut peaks: Vec<f32> = sound.chunks(480).map(peak).collect();
        let trim = trim_for(&mut peaks).expect("a voice");
        assert!((trim - 18.0).abs() < 1.5, "{trim}");
        let mut fan: Vec<f32> = hiss(1, 5 * SECOND, -40.0).chunks(480).map(peak).collect();
        assert_eq!(trim_for(&mut fan), None);
        assert_eq!(trim_for(&mut []), None);
    }
}
