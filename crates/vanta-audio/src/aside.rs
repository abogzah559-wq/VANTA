//! A model works aside (`06` M2): on a thread of its own, as it takes
//! longer than the audio engine's thread may. That thread only copies: a
//! block goes into a ring, and the clean sound of a while ago comes out of
//! another. Neither side ever waits for the other; what is not ready when
//! it is wanted is said to be late, and [`crate::chain`] helps itself.
//!
//! Both rings are read and written by the number of the sample since the
//! beginning: whatever is late or left out, what comes out never moves.
//!
//! One that is quick enough works where the sound comes ([`Here`]): the
//! same two sides, on the audio engine's thread.

use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use crate::chain::{Model, MOST};
use crate::rates::{Rates, Whole};

/// What a model takes at a time: a hundredth of a second at [`RATE`], one
/// channel.
pub const HOP: usize = 480;
pub const RATE: usize = 48_000;

/// Takes the noise out of a voice. It is made on the thread it works on and
/// stays there.
pub trait Engine {
    /// The samples its answer is late by, whole hops.
    fn delay(&self) -> usize;
    /// The samples it knows of a voice before it lets it by.
    fn ahead(&self) -> usize {
        self.delay().min(HOP)
    }
    /// Whether the voice is to stay as natural as it can, for one that has
    /// a way to it.
    fn natural(&mut self, _on: bool) {}
    /// A hop of sound; how sure it is that somebody speaks.
    fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32;
}

/// The samples a ring holds: a third of a second at 48 kHz.
const KEPT: usize = 1 << 14;
/// Stands for a sample there is no answer to.
const LATE: u32 = 0x7FC0_DEAD;
/// The hops the model may be behind; older ones are left out.
const BEHIND: usize = 4;
/// The hops whose [`Engine::hop`] is kept.
const SURE: usize = 32;

struct Ring {
    samples: Box<[AtomicU32]>,
    /// The number of the sample after the last one.
    written: AtomicUsize,
}

impl Ring {
    fn new() -> Ring {
        Ring {
            samples: (0..KEPT).map(|_| AtomicU32::new(0)).collect(),
            written: AtomicUsize::new(0),
        }
    }

    fn at(&self, number: usize) -> &AtomicU32 {
        &self.samples[number % KEPT]
    }
}

struct Shared {
    sound: Ring,
    clean: Ring,
    sure: [AtomicU32; SURE],
    /// See [`Engine::natural`].
    natural: AtomicBool,
}

/// The audio engine's side.
pub struct Far {
    shared: Arc<Shared>,
    channels: usize,
    given: usize,
    /// The samples of a hop, the most the model's answer is late by after
    /// the sound that made it, and what it is late by in all.
    hop: usize,
    inner: usize,
    delay: usize,
    ahead: usize,
}

/// The model's side, for a thread of its own.
pub struct Near<E: Engine + ?Sized = dyn Engine> {
    shared: Arc<Shared>,
    engine: Box<E>,
    hop: usize,
    /// The samples taken so far; as many were answered.
    taken: usize,
    /// The hops whose answers are still of the sound before a gap.
    stale: usize,
    sound: Vec<f32>,
    rates: Option<(Rates, Rates)>,
}

fn common(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        common(b, a % b)
    }
}

/// Both sides, for sound of `rate` that comes in blocks of `block` frames.
pub fn pair(rate: usize, channels: usize, block: usize, engine: Box<dyn Engine>) -> (Far, Near) {
    // The model has a block's time for its answer.
    let block = block.max(1);
    both(rate, channels, block, block, engine)
}

/// The same, with an answer that is there `wait` frames after its sound.
fn both<E: Engine + ?Sized>(
    rate: usize,
    channels: usize,
    block: usize,
    wait: usize,
    engine: Box<E>,
) -> (Far, Near<E>) {
    let hop = rate / (RATE / HOP);
    let rates = (rate != RATE).then(|| {
        let to = Rates::new(rate, RATE, hop, Whole::Old);
        (to, Rates::new(RATE, rate, HOP, Whole::New))
    });
    let filters = rates
        .as_ref()
        .map_or(0, |(to, from)| to.delay() + from.delay());
    let inner = filters + engine.delay() * rate / RATE;
    // Where hops do not end with blocks, some of the sound waits for the
    // rest of its hop.
    let rest = if block.is_multiple_of(hop) {
        0
    } else {
        hop - common(block, hop)
    };
    let shared = Arc::new(Shared {
        sound: Ring::new(),
        clean: Ring::new(),
        sure: std::array::from_fn(|_| AtomicU32::new(0)),
        natural: AtomicBool::new(true),
    });
    let far = Far {
        shared: Arc::clone(&shared),
        channels: channels.max(1),
        given: 0,
        hop,
        inner,
        delay: inner + wait + rest,
        ahead: engine.ahead() * rate / RATE,
    };
    let near = Near {
        shared,
        engine,
        hop,
        taken: 0,
        stale: 0,
        sound: vec![0.0; hop],
        rates,
    };
    (far, near)
}

impl Far {
    fn give(&mut self, sound: &[f32]) {
        let shared = &*self.shared;
        let frames = sound.chunks_exact(self.channels);
        let share = 1.0 / self.channels as f32;
        let count = frames.len();
        for (i, frame) in frames.enumerate() {
            let one = frame.iter().sum::<f32>() * share;
            let to = shared.sound.at(self.given + i);
            to.store(one.to_bits(), Ordering::Relaxed);
        }
        self.given += count;
        shared.sound.written.store(self.given, Ordering::Release);
    }

    fn fetch(&self, clean: &mut [f32]) -> Option<f32> {
        let shared = &*self.shared;
        let count = clean.len() / self.channels;
        let end = (self.given + self.inner).checked_sub(self.delay)?;
        let begin = end.checked_sub(count)?;
        if shared.clean.written.load(Ordering::Acquire) < end || count == 0 {
            return None;
        }
        for (i, frame) in clean.chunks_exact_mut(self.channels).enumerate() {
            let bits = shared.clean.at(begin + i).load(Ordering::Relaxed);
            if bits == LATE {
                return None;
            }
            frame.fill(f32::from_bits(bits));
        }
        let sure = &shared.sure[(end - 1) / self.hop % SURE];
        Some(f32::from_bits(sure.load(Ordering::Relaxed)))
    }
}

impl Model for Far {
    fn delay(&self) -> usize {
        self.delay
    }

    fn ahead(&self) -> usize {
        self.ahead
    }

    fn natural(&mut self, on: bool) {
        self.shared.natural.store(on, Ordering::Relaxed);
    }

    fn trade(&mut self, sound: &[f32], clean: &mut [f32]) -> Option<f32> {
        self.give(sound);
        self.fetch(clean)
    }
}

/// A model on the audio engine's own thread: it takes no memory for a hop,
/// and little time.
pub struct Here {
    far: Far,
    near: Near<dyn Engine + Send>,
}

impl Here {
    pub fn new(rate: usize, channels: usize, block: usize, engine: Box<dyn Engine + Send>) -> Here {
        // As the chain cuts a long block.
        let block = block.max(1);
        let block = if block > MOST {
            common(block, MOST)
        } else {
            block
        };
        let (far, near) = both(rate, channels, block, 0, engine);
        Here { far, near }
    }
}

impl Model for Here {
    fn delay(&self) -> usize {
        self.far.delay
    }

    fn ahead(&self) -> usize {
        self.far.ahead
    }

    fn natural(&mut self, on: bool) {
        self.far.natural(on);
    }

    fn trade(&mut self, sound: &[f32], clean: &mut [f32]) -> Option<f32> {
        self.far.give(sound);
        while self.near.work() {}
        self.far.fetch(clean)
    }
}

impl<E: Engine + ?Sized> Near<E> {
    /// Whether the other side is no more.
    pub fn alone(&self) -> bool {
        Arc::strong_count(&self.shared) == 1
    }

    /// Answers a hop; false: there is none.
    pub fn work(&mut self) -> bool {
        let given = self.shared.sound.written.load(Ordering::Acquire);
        let waiting = (given - self.taken) / self.hop;
        if waiting == 0 {
            return false;
        }
        if waiting > BEHIND {
            // Nobody waits for these any more.
            for _ in 1..waiting {
                self.answer(None);
            }
            self.gap();
        }
        for (i, s) in self.sound.iter_mut().enumerate() {
            let from = self.shared.sound.at(self.taken + i);
            *s = f32::from_bits(from.load(Ordering::Relaxed));
        }
        fence(Ordering::Acquire);
        if self.shared.sound.written.load(Ordering::Relaxed) - self.taken > KEPT - self.hop {
            // Written over while it was read.
            self.answer(None);
            self.gap();
            return true;
        }
        let mut heard = [0f32; HOP];
        let mut clean = [0f32; HOP];
        match &mut self.rates {
            Some((to, _)) => to.hop(&self.sound, &mut heard),
            None => heard.copy_from_slice(&self.sound),
        }
        self.engine
            .natural(self.shared.natural.load(Ordering::Relaxed));
        let sure = self.engine.hop(&heard, &mut clean);
        match &mut self.rates {
            Some((_, from)) => from.hop(&clean, &mut self.sound),
            None => self.sound.copy_from_slice(&clean),
        }
        let fits = self.stale == 0;
        self.stale = self.stale.saturating_sub(1);
        self.answer(fits.then_some(sure));
        true
    }

    /// Some of the sound was left out: what the engine still holds is from
    /// before it.
    fn gap(&mut self) {
        let filters = usize::from(self.rates.is_some());
        self.stale = self.engine.delay().div_ceil(HOP) + filters;
    }

    /// What is in `sound`, or nothing.
    fn answer(&mut self, sure: Option<f32>) {
        let clean = &self.shared.clean;
        for (i, s) in self.sound.iter().enumerate() {
            let bits = match sure {
                Some(_) if s.is_finite() => s.to_bits(),
                Some(_) => 0,
                None => LATE,
            };
            clean.at(self.taken + i).store(bits, Ordering::Relaxed);
        }
        let sure = sure.filter(|s| s.is_finite()).unwrap_or(0.0);
        let to = &self.shared.sure[self.taken / self.hop % SURE];
        to.store(sure.to_bits(), Ordering::Relaxed);
        self.taken += self.hop;
        clean.written.store(self.taken, Ordering::Release);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::keeper::Made;
    use crate::testing::{level, voice};

    /// Gives the sound back as it was, a hop later.
    pub struct Later {
        kept: [f32; HOP],
    }

    impl Later {
        fn boxed() -> Box<Later> {
            Box::new(Later { kept: [0.0; HOP] })
        }

        pub fn aside() -> Made {
            Made::Aside(Later::boxed())
        }

        pub fn here() -> Made {
            Made::Here(Later::boxed())
        }
    }

    impl Engine for Later {
        fn delay(&self) -> usize {
            HOP
        }
        fn hop(&mut self, sound: &[f32; HOP], clean: &mut [f32; HOP]) -> f32 {
            *clean = std::mem::replace(&mut self.kept, *sound);
            level(sound).max(-100.0) / 100.0 + 1.0
        }
    }

    /// How far under the sound what comes out differs from it, once the
    /// pair is `(rate, channels, block)`; `rests`: the blocks after which
    /// the model did not come to work. Also the blocks without an answer.
    fn run(rate: usize, channels: usize, block: usize, rests: &[usize]) -> (f32, Vec<usize>) {
        let (mut far, mut near) = pair(rate, channels, block, Later::boxed());
        let sound = voice(rate as f32, rate, -6.0);
        let late = far.delay();
        let (mut out, mut missing) = (vec![0f32; sound.len()], vec![]);
        for (n, part) in sound.chunks_exact(block).enumerate() {
            let given: Vec<f32> = part
                .iter()
                .flat_map(|s| std::iter::repeat_n(*s, channels))
                .collect();
            let mut clean = vec![0f32; given.len()];
            // As the chain cuts a long block.
            for (g, c) in given
                .chunks(MOST * channels)
                .zip(clean.chunks_mut(MOST * channels))
            {
                if far.trade(g, c).is_none() {
                    missing.push(n);
                    c.fill(f32::NAN);
                }
            }
            for (i, c) in clean.chunks_exact(channels).enumerate() {
                assert!(c.iter().all(|s| s.to_bits() == c[0].to_bits()));
                out[n * block + i] = c[0];
            }
            if !rests.contains(&n) {
                while near.work() {}
            }
        }
        let apart: Vec<f32> = out[late..]
            .iter()
            .zip(&sound)
            .filter(|(o, _)| o.is_finite())
            .take(rate - late - 2 * block)
            .map(|(o, s)| o - s)
            .collect();
        missing.dedup();
        (level(&apart) - level(&sound), missing)
    }

    #[test]
    fn the_answer_is_late_by_what_it_says_and_never_missing() {
        for (rate, channels, block) in [
            (48_000, 1, 480),
            (48_000, 2, 480),
            (48_000, 1, 512),
            (48_000, 1, 128),
            (44_100, 1, 441),
            (44_100, 2, 448),
            (96_000, 2, 960),
        ] {
            let (far, _) = pair(rate, channels, block, Later::boxed());
            let ms = far.delay() as f32 / rate as f32 * 1000.0;
            let (apart, missing) = run(rate, channels, block, &[]);
            assert!(apart < -55.0, "{rate}, {block}: {apart:.1} dB");
            // Only what came before the first sound could.
            let before = far.delay().div_ceil(block);
            assert!(missing.iter().all(|n| *n < before), "{rate}: {missing:?}");
            if block == rate / 100 {
                // 10 ms for the model, 10 for its answer (`06` M4).
                assert!(ms < 21.2, "{rate}: {ms} ms");
            }
        }
    }

    #[test]
    fn one_that_works_where_the_sound_comes_has_no_block_s_time() {
        for (rate, channels, block, most) in [
            (48_000, 1, 480, 10.0),
            (48_000, 2, 480, 10.0),
            (48_000, 1, 128, 20.0),
            (48_000, 1, 1024, 20.0),
            (44_100, 1, 441, 11.2),
            (96_000, 2, 960, 11.2),
        ] {
            let mut here = Here::new(rate, channels, block, Later::boxed());
            let late = here.delay();
            let ms = late as f32 / rate as f32 * 1000.0;
            assert!(ms <= most, "{rate}, {block}: {ms} ms");
            let sound = voice(rate as f32, rate, -6.0);
            let mut out = vec![];
            for part in sound.chunks_exact(block).flat_map(|b| b.chunks(MOST)) {
                let given: Vec<f32> = part
                    .iter()
                    .flat_map(|s| std::iter::repeat_n(*s, channels))
                    .collect();
                let mut clean = vec![0f32; given.len()];
                let begun = out.len() >= late;
                let answer = here.trade(&given, &mut clean);
                assert!(!begun || answer.is_some(), "{rate}, {block}: missing");
                if answer.is_none() {
                    clean.fill(0.0);
                }
                out.extend(clean.iter().step_by(channels));
            }
            let from = late + MOST;
            let apart: Vec<f32> = out[from..]
                .iter()
                .zip(&sound[from - late..])
                .map(|(o, s)| o - s)
                .collect();
            let under = level(&apart) - level(&sound);
            assert!(under < -55.0, "{rate}, {block}: {under:.1} dB");
        }
    }

    #[test]
    fn a_model_that_did_not_come_to_work_is_late_and_nothing_moves() {
        // One block missed, and a long rest: more than the rings hold.
        let mut rests = vec![20];
        rests.extend(30..75);
        let (apart, missing) = run(48_000, 1, 480, &rests);
        assert!(apart < -90.0, "{apart}");
        assert!(missing.contains(&21), "{missing:?}");
        assert!((32..=75).all(|n| missing.contains(&n)), "{missing:?}");
        assert!(
            !missing.contains(&25) && !missing.contains(&80),
            "{missing:?}"
        );
    }
}
