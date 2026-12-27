//! Sound on the recorder's time (`05` C3): what each source gives is laid
//! where it belongs, and kept there though no two sound cards count a second
//! alike; made louder or quieter, and mixed.
//!
//! Everything here is 48 kHz stereo floats, the left and the right one after
//! the other. A place is a count of samples since the sound began.

use std::collections::VecDeque;
use std::sync::OnceLock;

pub const RATE: u32 = 48_000;

/// Samples in one piece, as AAC takes them.
pub const BLOCK: usize = 1024;

/// Sound further than this from where it belongs is laid there anew,
/// whatever its source says: it comes too late.
const GAP: f64 = 0.02 * RATE as f64;

/// The most one clock is bent to follow another: real ones are within a
/// tenth of it.
const MOST: f64 = 0.001;

/// Says from how far off a source is how much longer its sound must be
/// made, so that it comes to where it belongs and stays there.
#[derive(Debug, Default, Clone, Copy)]
struct Keeper {
    /// How far off, seconds, without the packets' jitter.
    off: f64,
    /// What holds it in place once it is there.
    held: f64,
}

impl Keeper {
    /// Jitter is evened out over this long, seconds.
    const EVEN: f64 = 2.0;
    /// In place in about a minute without passing it: critically damped.
    const PULL: f64 = 0.1;
    const HOLD: f64 = 0.0025;

    /// `off` seconds from where it belongs, `secs` after the last time.
    fn turn(&mut self, off: f64, secs: f64) -> f64 {
        self.off += (off - self.off) * (secs / Self::EVEN).min(1.0);
        self.held = (self.held + self.off * Self::HOLD * secs).clamp(-MOST, MOST);
        (self.held + self.off * Self::PULL).clamp(-MOST, MOST)
    }
}

/// Samples on each side that one between two is worked out from.
const REACH: usize = 16;
const PHASES: usize = 256;

/// The weights of the samples around a place between two, for each of
/// [`PHASES`] places: a sinc in a Kaiser window.
fn weights() -> &'static [[f32; 2 * REACH]] {
    static MADE: OnceLock<Vec<[f32; 2 * REACH]>> = OnceLock::new();
    MADE.get_or_init(|| {
        // The Bessel function the window is made of.
        let bessel = |x: f64| {
            let (mut sum, mut term) = (1.0, 1.0);
            for k in 1..32 {
                term *= (x / (2.0 * f64::from(k))).powi(2);
                sum += term;
            }
            sum
        };
        let one = |phase: usize| {
            let part = phase as f64 / PHASES as f64;
            let mut w = [0.0f64; 2 * REACH];
            for (i, w) in w.iter_mut().enumerate() {
                // How far this sample is from the place.
                let x = i as f64 - (REACH as f64 - 1.0) - part;
                let edge = 1.0 - (x / REACH as f64).powi(2);
                let sinc = if x == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                *w = sinc * bessel(8.0 * edge.max(0.0).sqrt()) / bessel(8.0);
            }
            // A sound that stays the same stays as loud.
            let sum: f64 = w.iter().sum();
            w.map(|w| (w / sum) as f32)
        };
        (0..=PHASES).map(one).collect()
    })
}

/// Sound made a very little longer or shorter: as many samples a second as
/// the recorder's clock counts.
#[derive(Debug)]
struct Stretch {
    kept: Vec<f32>,
    /// The place in `kept` of the next sample to give.
    at: f64,
}

impl Stretch {
    fn new() -> Self {
        Self {
            kept: vec![0.0; 2 * REACH],
            at: REACH as f64,
        }
    }

    /// How many samples came that were not given yet.
    fn ahead(&self) -> f64 {
        (self.kept.len() / 2) as f64 - self.at
    }

    /// Adds `input` and gives what can be given, one sample every `step`.
    fn run(&mut self, input: &[f32], step: f64, out: &mut VecDeque<f32>) {
        self.kept.extend_from_slice(input);
        let have = self.kept.len() / 2;
        while self.at as usize + REACH < have {
            let whole = self.at as usize;
            let part = (self.at - whole as f64) * PHASES as f64;
            if part == 0.0 {
                out.extend([self.kept[2 * whole], self.kept[2 * whole + 1]]);
            } else {
                let (a, t) = (part as usize, part.fract() as f32);
                let (wa, wb) = (&weights()[a], &weights()[a + 1]);
                let around = &self.kept[2 * (whole + 1 - REACH)..2 * (whole + 1 + REACH)];
                let (mut l, mut r) = (0.0f32, 0.0f32);
                for ((s, a), b) in around.as_chunks::<2>().0.iter().zip(wa).zip(wb) {
                    let w = a + (b - a) * t;
                    l += s[0] * w;
                    r += s[1] * w;
                }
                out.extend([l, r]);
            }
            self.at += step;
        }
        let done = (self.at as usize).saturating_sub(REACH);
        self.kept.drain(..2 * done);
        self.at -= done as f64;
    }
}

/// What is heard: each has its own loudness, meter and track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// What the PC plays: all of it, or some of the apps.
    Pc,
    Mic,
}

impl Voice {
    pub const ALL: [Self; 2] = [Self::Pc, Self::Mic];

    pub fn word(self) -> &'static str {
        match self {
            Self::Pc => "pc",
            Self::Mic => "mic",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.word() == word)
    }
}

/// One source is turned down and the next one up within so many samples.
const FADE: i64 = 240;

/// One source's sound, in its place.
struct Lane {
    id: u32,
    voice: Voice,
    ready: VecDeque<f32>,
    /// The place of the first sample of `ready`.
    at: i64,
    stretch: Stretch,
    keeper: Keeper,
    /// What comes next does not follow on: it is laid where its time says.
    fresh: bool,
    /// The source is gone: what it gave is still to be heard.
    gone: bool,
    /// The place of the first sample that came.
    began: Option<i64>,
    /// Up to here others are heard in its stead.
    quiet: i64,
}

/// When a sound said to be from `at` is from, `now` being the time (both in
/// 100 ns). One app's sound is taken before the sound card has played what
/// waits there, and says when it will be heard: some hundredths of a second
/// from now, more where the card keeps more. A driver that says far more is
/// wrong, and the silence up to there would be made at once.
pub fn belongs(at: i64, now: i64) -> i64 {
    const AHEAD: i64 = 10_000_000;
    at.min(now + AHEAD)
}

impl Lane {
    /// Up to where the sound can be taken.
    fn end(&self) -> i64 {
        self.at + (self.ready.len() / 2) as i64
    }

    /// Lays `samples`, the first of which belongs at `when`. `follows`: they
    /// are the next ones after what came last. `leads`: the recorder's clock
    /// follows this source, not the other way. Gives how much longer its
    /// sound must be made.
    fn lay(&mut self, mut samples: &[f32], when: f64, follows: bool, leads: bool) -> f64 {
        let mut off = when - self.end() as f64 - self.stretch.ahead();
        if self.fresh || !follows || off.abs() > GAP {
            if !self.fresh {
                self.finish();
            }
            let away = (when - self.end() as f64).round() as i64;
            if away >= 0 {
                self.ready
                    .extend(std::iter::repeat_n(0.0, 2 * away as usize));
            } else {
                let late = (away.unsigned_abs() as usize).min(samples.len() / 2);
                samples = &samples[2 * late..];
                if samples.is_empty() {
                    self.fresh = true;
                    return self.keeper.held;
                }
            }
            self.began.get_or_insert(self.end());
            self.fresh = false;
            self.keeper.off = 0.0;
            off = 0.0;
        }
        let secs = (samples.len() / 2) as f64 / f64::from(RATE);
        let longer = self.keeper.turn(off / f64::from(RATE), secs);
        let step = if leads { 1.0 } else { 1.0 / (1.0 + longer) };
        self.stretch.run(samples, step, &mut self.ready);
        longer
    }

    /// Nothing follows on what came: gives the last of it.
    fn finish(&mut self) {
        self.stretch.run(&[0.0; 2 * REACH], 1.0, &mut self.ready);
        self.stretch = Stretch::new();
        self.fresh = true;
    }

    /// The next piece; silence where nothing came.
    fn give(&mut self) -> Vec<f32> {
        if self.ready.len() < 2 * BLOCK && !self.fresh {
            // The last of it, and then nothing: what comes next is laid anew.
            self.finish();
        }
        let have = self.ready.len().min(2 * BLOCK);
        let mut block: Vec<f32> = self.ready.drain(..have).collect();
        block.resize(2 * BLOCK, 0.0);
        if self.at < self.quiet {
            // Louder as the ones before it get quieter.
            let from = self.quiet.saturating_sub(FADE);
            for (place, s) in (self.at..).zip(block.as_chunks_mut::<2>().0) {
                let loud = (place - from).clamp(0, FADE) as f32 / FADE as f32;
                *s = s.map(|s| s * loud);
            }
        }
        self.at += BLOCK as i64;
        block
    }
}

/// Keeps a mix within what a file can hold: quieter for as long as it is
/// too loud, without a click.
#[derive(Debug, Clone, Copy)]
struct Limiter(f32);

impl Limiter {
    /// It is measured and turned in pieces this long.
    const STEP: usize = 64;
    /// How fast it lets go: about 20 dB in 150 ms.
    const LET_GO: f32 = 1.02;

    fn run(&mut self, block: &mut [f32]) {
        let most: Vec<f32> = block
            .chunks(2 * Self::STEP)
            .map(|c| c.iter().fold(1.0f32, |m, s| m.max(s.abs())).recip())
            .collect();
        for (i, piece) in block.chunks_mut(2 * Self::STEP).enumerate() {
            let from = self.0;
            let next = most.get(i + 1).copied().unwrap_or(1.0);
            let to = (from * Self::LET_GO).min(most[i]).min(next);
            let n = (piece.len() / 2) as f32;
            for (k, s) in piece.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let g = from + (to - from) * (k as f32 + 1.0) / n;
                s[0] = (s[0] * g).clamp(-1.0, 1.0);
                s[1] = (s[1] * g).clamp(-1.0, 1.0);
            }
            self.0 = to;
        }
    }
}

/// The mixing desk: takes every source's packets as they come and gives the
/// file's tracks, piece by piece.
pub struct Desk {
    lanes: Vec<Lane>,
    /// The place of the next piece.
    at: i64,
    /// Each voice in a track of its own too, after the mix.
    apart: bool,
    /// How loud each voice is, and was at the end of the last piece.
    gains: [(f32, f32); 2],
    /// The loudest sample of each voice since it was asked.
    peaks: [f32; 2],
    limits: [Limiter; 3],
    /// The source the recorder's clock follows, how much the clock was bent
    /// when it began to, and is now.
    lead: Option<u32>,
    base: f64,
    bend: f64,
}

impl Desk {
    /// `gains`: of the PC's sound and of the microphone.
    pub fn new(gains: [f32; 2], apart: bool) -> Self {
        Self {
            lanes: Vec::new(),
            at: 0,
            apart,
            gains: gains.map(|g| (g, g)),
            peaks: [0.0; 2],
            limits: [Limiter(1.0); 3],
            lead: None,
            base: 0.0,
            bend: 0.0,
        }
    }

    /// How many tracks it gives.
    pub fn tracks(&self) -> usize {
        if self.apart {
            1 + Voice::ALL.len()
        } else {
            1
        }
    }

    /// Hears another source from now on: from the end of one that went on,
    /// if there is one, so that nothing is heard twice.
    pub fn add(&mut self, id: u32, voice: Voice) {
        let went = self.lanes.iter().filter(|l| l.gone && l.voice == voice);
        let from = went.map(Lane::end).max().unwrap_or(0).max(self.at);
        let before = 2 * (from - self.at) as usize;
        self.lanes.push(Lane {
            id,
            voice,
            ready: std::iter::repeat_n(0.0, before).collect(),
            at: self.at,
            stretch: Stretch::new(),
            keeper: Keeper::default(),
            fresh: true,
            gone: false,
            began: None,
            quiet: i64::MIN,
        });
    }

    /// Hears another source in the stead of some that are heard now, once it
    /// has something ([`Desk::go_over`]).
    pub fn add_behind(&mut self, id: u32, voice: Voice) {
        self.add(id, voice);
        if let Some(lane) = self.lanes.last_mut() {
            lane.quiet = i64::MAX;
        }
    }

    /// Goes over from the sources `old` to those added behind them, at a
    /// place where both have sound. False: it is too soon for that; with
    /// `now` it is done all the same.
    pub fn go_over(&mut self, old: &[u32], now: bool) -> bool {
        let is_old = |l: &Lane| !l.gone && old.contains(&l.id);
        let ends = self.lanes.iter().filter(|l| is_old(l)).map(Lane::end);
        let to = ends.min().unwrap_or(self.at).max(self.at);
        let new = self.lanes.iter().filter(|l| !l.gone && l.quiet == i64::MAX);
        let began = new.map(|l| l.began.unwrap_or(i64::MAX)).max();
        let any = self.lanes.iter().any(is_old);
        // One that went away by itself is heard to its end.
        let went = self.lanes.iter().filter(|l| l.gone && old.contains(&l.id));
        let went = went.map(Lane::end).max().unwrap_or(i64::MIN);
        if any && !now && began.is_some_and(|b| b > to - FADE) {
            return false;
        }
        for lane in &mut self.lanes {
            if is_old(lane) {
                lane.ready.truncate(2 * (to - lane.at).max(0) as usize);
                let places = lane.at..;
                for (place, s) in places.zip(lane.ready.make_contiguous().as_chunks_mut::<2>().0) {
                    let loud = (to - place).min(FADE) as f32 / FADE as f32;
                    *s = s.map(|s| s * loud);
                }
                // What is on its way in it would be heard twice.
                lane.stretch = Stretch::new();
                lane.fresh = true;
                lane.gone = true;
            } else if lane.quiet == i64::MAX {
                lane.quiet = if any { to } else { went };
                lane.keeper = Keeper::default();
            }
        }
        if self.lead.is_some_and(|lead| old.contains(&lead)) {
            self.lead = None;
        }
        true
    }

    /// The source is gone; what it gave is heard to its end.
    pub fn remove(&mut self, id: u32) {
        if let Some(lane) = self.lanes.iter_mut().find(|l| l.id == id) {
            if !lane.fresh {
                lane.finish();
            }
            lane.gone = true;
        }
        if self.lead == Some(id) {
            self.lead = None;
        }
    }

    /// Takes a source's packet; its first sample belongs at `when`.
    /// `follows`: nothing was left out between the last one and this.
    pub fn lay(&mut self, id: u32, samples: &[f32], when: f64, follows: bool) {
        // Its leader has been silent for a second: this one leads.
        let silent = self
            .lead
            .and_then(|lead| self.lanes.iter().find(|l| l.id == lead))
            .is_none_or(|l| l.end() + i64::from(RATE) < when as i64);
        if silent && self.lead != Some(id) {
            for l in &mut self.lanes {
                if Some(l.id) == self.lead {
                    l.keeper = Keeper::default();
                }
            }
            self.lead = Some(id);
            self.base = self.bend;
        }
        let leads = self.lead == Some(id);
        let Some(lane) = self.lanes.iter_mut().find(|l| l.id == id && !l.gone) else {
            return;
        };
        let longer = lane.lay(samples, when, follows, leads);
        if leads {
            self.bend = (self.base - longer).clamp(-MOST, MOST);
        }
    }

    /// How much faster than the performance counter the recorder's clock
    /// must go: the sound's clock is the one everything else keeps to.
    pub fn bend(&self) -> f64 {
        self.bend
    }

    /// How far the source that is furthest off is from where it belongs,
    /// seconds; nothing: none has given a sound yet.
    pub fn off(&self) -> Option<f64> {
        let heard = self.lanes.iter().filter(|l| !l.gone && l.began.is_some());
        heard.map(|l| l.keeper.off.abs()).max_by(f64::total_cmp)
    }

    /// Whether something came that was not given yet.
    pub fn waits(&self) -> bool {
        self.lanes.iter().any(|l| !l.ready.is_empty())
    }

    /// Nothing that comes follows on what came: the capture was paused.
    pub fn part(&mut self) {
        for lane in &mut self.lanes {
            if !lane.fresh {
                lane.finish();
            }
        }
    }

    /// The place of the next piece.
    pub fn at(&self) -> i64 {
        self.at
    }

    pub fn set_gain(&mut self, voice: Voice, gain: f32) {
        self.gains[voice as usize].0 = gain.max(0.0);
    }

    /// The loudest each voice was since the last time, 0 to 1.
    pub fn peaks(&mut self) -> [f32; 2] {
        std::mem::take(&mut self.peaks).map(|p| p.min(1.0))
    }

    /// The next piece of every track, once all of it came, or by `due`: what
    /// did not come by then is silence.
    pub fn next(&mut self, due: i64) -> Option<Vec<Vec<f32>>> {
        let open = self.lanes.iter().filter(|l| !l.gone);
        let all = open.map(Lane::end).min().unwrap_or(due);
        if self.at + BLOCK as i64 > all.max(due) {
            return None;
        }
        self.at += BLOCK as i64;
        let mut voices = [vec![0.0f32; 2 * BLOCK], vec![0.0f32; 2 * BLOCK]];
        for lane in &mut self.lanes {
            let sound = lane.give();
            for (sum, s) in voices[lane.voice as usize].iter_mut().zip(sound) {
                *sum += s;
            }
        }
        self.lanes.retain(|l| !l.gone || !l.ready.is_empty());
        for ((voice, (to, from)), peak) in
            voices.iter_mut().zip(&mut self.gains).zip(&mut self.peaks)
        {
            for (k, s) in voice.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                let g = *from + (*to - *from) * (k as f32 + 1.0) / BLOCK as f32;
                s[0] *= g;
                s[1] *= g;
                *peak = peak.max(s[0].abs()).max(s[1].abs());
            }
            *from = *to;
        }
        let mix = voices[0].iter().zip(&voices[1]).map(|(a, b)| a + b);
        let mut tracks = vec![mix.collect::<Vec<f32>>()];
        if self.apart {
            tracks.extend(voices);
        }
        for (track, limit) in tracks.iter_mut().zip(&mut self.limits) {
            limit.run(track);
        }
        Some(tracks)
    }
}

/// Floats as the encoder takes them.
pub fn to_i16(samples: &[f32]) -> Vec<i16> {
    let one = |s: &f32| (s * 32767.0).round() as i16;
    samples.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f64 = RATE as f64;

    fn tone(from: usize, n: usize, hz: f64, loud: f32) -> Vec<f32> {
        let one = |k: usize| (std::f64::consts::TAU * hz * k as f64 / R).sin() as f32 * loud;
        (from..from + n).flat_map(|k| [one(k), one(k)]).collect()
    }

    fn all(desk: &mut Desk, due: i64) -> Vec<Vec<f32>> {
        let mut out = vec![Vec::new(); desk.tracks()];
        while let Some(piece) = desk.next(due) {
            for (o, p) in out.iter_mut().zip(piece) {
                o.extend(p);
            }
        }
        out
    }

    #[test]
    fn a_sound_that_is_yet_to_be_heard_keeps_its_time() {
        let now = 1_000_000_000;
        // One app's sound, 30 ms before the sound card plays it.
        assert_eq!(belongs(now + 300_000, now), now + 300_000);
        // The PC's, after it was played.
        assert_eq!(belongs(now - 100_000, now), now - 100_000);
        // A driver's own idea of the time.
        assert_eq!(belongs(now + 36_000_000_000, now), now + 10_000_000);
    }

    #[test]
    fn one_source_goes_through_untouched() {
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        let sound = tone(0, 4 * BLOCK, 440.0, 0.5);
        for (i, p) in sound.chunks(2 * 480).enumerate() {
            desk.lay(1, p, (i * 480) as f64, true);
        }
        let out = all(&mut desk, 0);
        // The last few wait for what comes after them.
        assert_eq!(out[0].len(), 2 * 3 * BLOCK);
        assert_eq!(out[0], sound[..2 * 3 * BLOCK]);
        assert_eq!(desk.bend(), 0.0);
    }

    #[test]
    fn a_gap_is_silence_as_long_as_it_was() {
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        desk.lay(1, &[0.5; 2 * 480], 0.0, true);
        desk.lay(1, &[0.25; 2 * 480], 5000.0, false);
        let out = all(&mut desk, 6 * BLOCK as i64);
        let left: Vec<f32> = out[0].chunks(2).map(|s| s[0]).collect();
        let first = |v: f32| left.iter().position(|s| *s == v).unwrap();
        let count = |v: f32| left.iter().filter(|s| **s == v).count();
        assert_eq!((first(0.5), first(0.25)), (0, 5000));
        assert_eq!((count(0.5), count(0.25)), (480, 480));
    }

    /// Windows loses 10 ms at a time. That is no slow clock: the pictures and
    /// the other sounds are not to go after it.
    #[test]
    fn lost_sound_is_silence_in_its_place() {
        // A source that gives a little less than 480 samples in 10 ms, by a
        // clock that follows it.
        let play = |loses: bool| {
            let mut desk = Desk::new([1.0, 1.0], false);
            desk.add(1, Voice::Pc);
            let (mut clock, mut loud_at, mut out) = (0.0, 0.0, Vec::new());
            for p in 0..6000 {
                let sound = if p == 5551 { 0.5 } else { 0.25 };
                if p == 5551 {
                    loud_at = clock;
                }
                // From half a minute on, one is lost every 5 s.
                let lost = |p: i32| loses && p > 3000 && p % 500 == 50;
                if !lost(p) {
                    desk.lay(1, &[sound; 2 * 480], clock, !lost(p - 1));
                }
                clock += 480.02 * (1.0 + desk.bend());
                out.extend(all(&mut desk, 0).remove(0));
            }
            let left: Vec<f32> = out.chunks(2).map(|s| s[0]).collect();
            let at = left.iter().position(|s| *s > 0.4).unwrap();
            let silent = left.iter().filter(|s| **s == 0.0).count();
            (desk.bend(), at as f64 - loud_at, silent)
        };
        let (bend, off, silent) = play(false);
        assert!((bend + 0.02 / 480.0).abs() < 5e-6, "{bend}");
        assert!(off.abs() < 48.0 && silent == 0, "{off}, {silent}");
        let (lossy, off, silent) = play(true);
        // Followed, each loss would turn it by hundreds of millionths.
        assert!((lossy - bend).abs() < 3e-5, "{lossy} against {bend}");
        assert!(off.abs() < 48.0, "{off}");
        // 6 times 480 samples, a few more or less at their ends.
        assert!(silent.abs_diff(6 * 480) < 60, "{silent}");
    }

    /// Windows gives a new source's sound only some 30 ms after it was asked:
    /// the old one is heard until then, and nothing twice.
    #[test]
    fn a_source_is_heard_until_the_next_one_has_sound() {
        let steady = |p: i32| (f64::from(p) * 480.0, [0.25; 2 * 480]);
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        let mut out = Vec::new();
        for p in 0..60 {
            let (when, sound) = steady(p);
            if p < 26 {
                desk.lay(1, &sound, when, true);
            }
            if p == 20 {
                desk.add_behind(2, Voice::Pc);
                assert!(!desk.go_over(&[1], false), "it has nothing yet");
            }
            if p >= 24 {
                desk.lay(2, &sound, when, true);
                assert_eq!(p < 26, desk.lanes.iter().any(|l| l.id == 1 && !l.gone));
                if p == 25 {
                    assert!(desk.go_over(&[1], false));
                }
            }
            // As the recorder does: a tenth of a second is waited for.
            out.extend(all(&mut desk, (i64::from(p) - 10) * 480).remove(0));
        }
        assert!(out.len() > 2 * 45 * 480);
        let off = out.iter().position(|s| (s - 0.25).abs() > 1e-4);
        assert_eq!(off, None, "{:?}", off.map(|i| (i / 2, out[i])));
    }

    /// One that never comes does not keep the old ones: they may be what is
    /// to be left out.
    #[test]
    fn a_source_that_has_nothing_is_not_waited_for_for_ever() {
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        desk.lay(1, &[0.25; 2 * 4800], 0.0, true);
        desk.add_behind(2, Voice::Pc);
        assert!(!desk.go_over(&[1], false));
        assert!(desk.go_over(&[1], true));
        desk.lay(1, &[0.25; 2 * 4800], 4800.0, true);
        let out = all(&mut desk, 9600).remove(0);
        let heard = out.chunks(2).filter(|s| s[0] > 0.0).count();
        assert!((4700..=4800).contains(&heard), "{heard}");
        // Old ones that went away by themselves are not waited for either.
        desk.add_behind(3, Voice::Pc);
        assert!(desk.go_over(&[1], false));
    }

    /// Another app is left out: what gives the others' sound is another
    /// source from then on.
    #[test]
    fn one_source_takes_over_from_another_without_a_gap() {
        for sooner in [0, 200, 960] {
            let mut desk = Desk::new([1.0, 1.0], false);
            desk.add(1, Voice::Pc);
            for p in 0..20 {
                desk.lay(1, &[0.25; 2 * 480], f64::from(p) * 480.0, true);
            }
            let mut out = all(&mut desk, 0).remove(0);
            desk.remove(1);
            desk.add(2, Voice::Pc);
            // It was open a little before the other was let go.
            for p in 20..40 {
                let when = p * 480 - sooner;
                desk.lay(2, &[0.25; 2 * 480], f64::from(when), true);
            }
            out.extend(all(&mut desk, 0).remove(0));
            assert!(out.len() > 2 * 38 * 480 - 2 * BLOCK - 2 * 960);
            assert!(out.iter().all(|s| (s - 0.25).abs() < 1e-4), "{sooner}");
            assert_eq!(desk.lanes.len(), 1);
        }
    }

    #[test]
    fn what_comes_after_its_place_was_given_is_left_out() {
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        assert_eq!(all(&mut desk, 2048)[0].len(), 2 * 2048);
        // Its first half belongs before 2048.
        desk.lay(1, &[0.5; 2 * 2000], 1048.0, true);
        desk.lay(1, &[0.5; 2 * 1000], 3048.0, true);
        let out = all(&mut desk, 0);
        assert!(out[0][..2 * 900].iter().all(|s| *s == 0.5));
        assert_eq!(desk.at(), 3072);
        // And one that is late as a whole changes nothing.
        desk.lay(1, &[0.9; 2 * 480], 100.0, true);
        assert!(all(&mut desk, 4096)[0].iter().all(|s| *s < 0.6));
    }

    /// An hour of three clocks that differ, with packets whose times jitter:
    /// the sound of both cards stays where it belongs.
    #[test]
    fn an_hour_of_different_clocks_stays_in_step() {
        // How much faster than the performance counter each card runs.
        for (a, b) in [(80e-6, -60e-6), (-150e-6, 200e-6), (0.0, 0.0)] {
            let mut keep = [Keeper::default(); 2];
            // The recorder's clock, and each card's sound laid so far.
            let (mut clock, mut laid) = (0.0f64, [0.0f64; 2]);
            let mut bend = 0.0;
            let mut worst = 0.0f64;
            let mut noise = 1u32;
            for _ in 0..360_000 {
                let real = 0.01;
                for (i, d) in [a, b].into_iter().enumerate() {
                    noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let jitter = (f64::from(noise >> 16) / 65_536.0 - 0.5) * 0.002;
                    let off = clock - laid[i];
                    let longer = keep[i].turn(off + jitter, real);
                    // A card at 1 + d gives that many more samples.
                    let given = real * (1.0 + d);
                    if i == 0 {
                        bend = -longer;
                        laid[0] += given;
                    } else {
                        laid[1] += given * (1.0 + longer);
                    }
                }
                clock += real * (1.0 + bend);
                worst = worst.max((clock - laid[0]).abs());
                worst = worst.max((clock - laid[1]).abs());
            }
            assert!(worst < 0.005, "{worst} s apart at {a} and {b}");
            let apart = (laid[0] - laid[1]).abs();
            assert!(apart < 0.0005, "{apart} s apart at the end");
        }
    }

    /// The same with sound in it: a click a second on both cards, one of
    /// which runs 300 millionths fast.
    #[test]
    fn a_fast_card_keeps_its_clicks_in_place() {
        let mut desk = Desk::new([1.0, 1.0], true);
        desk.add(1, Voice::Pc);
        desk.add(2, Voice::Mic);
        let fast = 1.0003;
        // `n` samples of a card on which a second lasts `r` samples.
        let card = |from: usize, r: f64| -> Vec<f32> {
            let one = |k: usize| {
                let click = ((k as f64 / r).round() * r).round() as usize;
                if k == click {
                    0.9
                } else {
                    0.0
                }
            };
            (from..from + 480).flat_map(|k| [one(k), one(k)]).collect()
        };
        let mut out = vec![Vec::new(); 3];
        for p in 0..6000 {
            let place = p * 480;
            desk.lay(1, &card(place, R), place as f64, true);
            desk.lay(2, &card(place, R * fast), place as f64 / fast, true);
            for (o, piece) in out.iter_mut().zip(all(&mut desk, 0)) {
                o.extend(piece);
            }
        }
        assert_eq!(desk.bend(), 0.0);
        for (track, near) in [(1, 0.0), (2, 0.0025)] {
            let left: Vec<f32> = out[track].chunks(2).map(|s| s[0]).collect();
            for second in 1..58 {
                let at = second * RATE as usize;
                let around = &left[at - 2000..at + 2000];
                let loudest = (0..around.len())
                    .max_by(|a, b| around[*a].total_cmp(&around[*b]))
                    .unwrap();
                let off = (loudest as f64 - 2000.0) / R;
                assert!(off.abs() <= near, "track {track}, second {second}: {off}");
            }
        }
    }

    #[test]
    fn a_tone_made_longer_is_still_a_clean_tone() {
        let mut s = Stretch::new();
        let (mut out, step) = (VecDeque::new(), 1.0 / 1.0002);
        for p in 0..100 {
            s.run(&tone(p * 480, 480, 5000.0, 0.8), step, &mut out);
        }
        let mut worst = 0.0f64;
        for (k, pair) in out.make_contiguous().chunks(2).enumerate().skip(100) {
            let true_one = (std::f64::consts::TAU * 5000.0 * k as f64 * step / R).sin() * 0.8;
            worst = worst.max((f64::from(pair[0]) - true_one).abs());
        }
        assert!(worst < 2e-4, "{worst} off");
    }

    #[test]
    fn a_mix_that_is_too_loud_is_turned_down_and_never_cut() {
        let mut desk = Desk::new([1.0, 1.0], true);
        desk.add(1, Voice::Pc);
        desk.add(2, Voice::Mic);
        for p in 0..50 {
            let at = p * 480;
            let loud = if (10..20).contains(&p) { 0.9 } else { 0.3 };
            desk.lay(1, &tone(at, 480, 300.0, loud), at as f64, true);
            desk.lay(2, &tone(at, 480, 300.0, loud), at as f64, true);
        }
        let out = all(&mut desk, 0);
        assert!(out[0].iter().all(|s| s.abs() <= 1.0));
        // The parts on their own are not touched, and the mix is not before
        // it is too loud.
        assert_eq!(out[1][..200], tone(0, 100, 300.0, 0.3));
        assert_eq!(
            out[0][..200],
            tone(0, 100, 300.0, 0.3)
                .iter()
                .map(|s| s + s)
                .collect::<Vec<_>>()
        );
        // No jump: two samples after each other of a slow tone are near.
        let step = out[0].chunks(2).zip(out[0][2..].chunks(2));
        let most = step.map(|(a, b)| (a[0] - b[0]).abs()).fold(0.0, f32::max);
        assert!(most < 0.08, "{most}");
    }

    #[test]
    fn loudness_moves_without_a_click_and_the_meters_follow() {
        let mut desk = Desk::new([1.0, 0.0], true);
        desk.add(1, Voice::Pc);
        desk.add(2, Voice::Mic);
        for id in [1, 2] {
            desk.lay(id, &[0.5; 2 * 8 * BLOCK], 0.0, true);
        }
        let first = desk.next(0).unwrap();
        assert!(first[1].iter().all(|s| *s == 0.5));
        assert!(first[2].iter().all(|s| *s == 0.0));
        assert_eq!(desk.peaks(), [0.5, 0.0]);
        desk.set_gain(Voice::Pc, 0.0);
        let going = desk.next(0).unwrap();
        assert!(going[1]
            .windows(3)
            .all(|w| w[2] <= w[0] && w[0] - w[2] < 0.001));
        assert!(desk.next(0).unwrap()[1].iter().all(|s| *s == 0.0));
        desk.peaks();
        desk.next(0).unwrap();
        assert_eq!(desk.peaks(), [0.0, 0.0]);
    }

    #[test]
    fn another_source_leads_once_the_first_is_silent() {
        let mut desk = Desk::new([1.0, 1.0], false);
        desk.add(1, Voice::Pc);
        desk.add(2, Voice::Mic);
        desk.lay(1, &[0.1; 960], 0.0, true);
        desk.lay(2, &[0.1; 960], 0.0, true);
        assert_eq!(desk.lead, Some(1));
        for p in 1..150 {
            desk.lay(2, &[0.1; 960], f64::from(p) * 480.0, true);
        }
        assert_eq!(desk.lead, Some(2));
        desk.remove(2);
        assert_eq!(desk.lead, None);
    }
}
