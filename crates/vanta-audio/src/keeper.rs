//! Another way against the noise while the sound runs (`06` M2, M3). A
//! model needs a chain with more delay than the others do, and memory: the
//! audio engine's thread cannot make it. It says what it wants; a thread of
//! its own makes the chain and hands it over, takes the old one back, and
//! is where the model works.
//!
//! What is handed over lies in a slot that either side tries and neither
//! waits for.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crate::aside::{self, Here, Near};
use crate::chain::{Chain, Model};
use crate::settings::{Engine, Settings};

/// One thing on its way from one thread to another.
pub(crate) struct Slot<T>(Mutex<Option<T>>);

impl<T> Slot<T> {
    fn new() -> Slot<T> {
        Slot(Mutex::new(None))
    }

    /// None when the other side is at it this very moment.
    fn tried(&self) -> Option<MutexGuard<'_, Option<T>>> {
        match self.0.try_lock() {
            Ok(slot) => Some(slot),
            Err(TryLockError::Poisoned(slot)) => Some(PoisonError::into_inner(slot)),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Gives it back when it cannot be left there now.
    pub fn put(&self, thing: T) -> Result<(), T> {
        match self.tried() {
            Some(mut slot) if slot.is_none() => {
                *slot = Some(thing);
                Ok(())
            }
            _ => Err(thing),
        }
    }

    pub fn take(&self) -> Option<T> {
        self.tried()?.take()
    }
}

/// What the two threads share.
pub struct Between {
    /// The settings a chain is wanted for.
    pub(crate) wanted: Slot<Settings>,
    pub(crate) fresh: Slot<Box<Chain>>,
    pub(crate) old: Slot<Box<Chain>>,
    /// The time the models worked since it was asked last, ns.
    spent: AtomicU64,
}

impl Between {
    /// The time the models worked on their thread since the last time.
    pub(crate) fn spent(&self) -> Duration {
        Duration::from_nanos(self.spent.swap(0, Ordering::Relaxed))
    }
}

impl Default for Between {
    fn default() -> Self {
        Between {
            wanted: Slot::new(),
            fresh: Slot::new(),
            old: Slot::new(),
            spent: AtomicU64::new(0),
        }
    }
}

/// The engines that are models.
pub fn is_model(engine: Engine) -> bool {
    matches!(engine, Engine::Neural | Engine::Light)
}

/// A model that was made, and where it works.
pub enum Made {
    /// On the thread that made it.
    Aside(Box<dyn aside::Engine>),
    /// Where the sound comes.
    Here(Box<dyn aside::Engine + Send>),
}

/// Makes the model an engine is; none: it is not there.
pub type Make = fn(Engine) -> Option<Made>;

/// The sound a chain is for: its rate, its channels, the frames of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub rate: usize,
    pub channels: usize,
    pub block: usize,
}

/// `sound` as a chain with these settings makes it, for sound that is not
/// played now: the model has the time it takes, and nothing comes later than
/// it was.
pub fn at_once(kind: Kind, set: Settings, make: Make, sound: &mut Vec<f32>) {
    let mut keeper = Keeper::new(Arc::default(), kind, make);
    let mut chain = keeper.chain(set);
    let late = chain.delay() * kind.channels;
    sound.resize(sound.len() + late, 0.0);
    for block in sound.chunks_mut((kind.block * kind.channels).max(1)) {
        chain.block(block);
        for near in &mut keeper.nears {
            while near.work() {}
        }
    }
    sound.drain(..late);
}

/// How often it looks whether something is wanted, while no model works.
const LOOKS: Duration = Duration::from_millis(250);
/// How often it looks for a block that is due.
const SOON: Duration = Duration::from_millis(1);
/// With nothing for so long the microphone rests.
const RESTS: Duration = Duration::from_millis(60);

pub struct Keeper {
    between: Arc<Between>,
    kind: Kind,
    make: Make,
    nears: Vec<Near>,
    /// Made, and not taken yet.
    ready: Option<Box<Chain>>,
    /// When a model last had something to do.
    worked: Instant,
}

impl Keeper {
    pub fn new(between: Arc<Between>, kind: Kind, make: Make) -> Keeper {
        Keeper {
            between,
            kind,
            make,
            nears: Vec::new(),
            ready: None,
            worked: Instant::now(),
        }
    }

    fn chain(&mut self, set: Settings) -> Box<Chain> {
        let Kind {
            rate,
            channels,
            block,
        } = self.kind;
        let made = is_model(set.engine).then(|| (self.make)(set.engine));
        let model = made.flatten().map(|made| -> Box<dyn Model> {
            match made {
                Made::Aside(engine) => {
                    let (far, near) = aside::pair(rate, channels, block, engine);
                    self.nears.push(near);
                    Box::new(far)
                }
                Made::Here(engine) => Box::new(Here::new(rate, channels, block, engine)),
            }
        });
        Box::new(Chain::new(rate as f32, channels, set, model))
    }

    /// Does what there is to do; how long there is nothing now.
    pub fn turn(&mut self) -> Duration {
        drop(self.between.old.take());
        if let Some(set) = self.between.wanted.take() {
            // One that was made and not taken is no longer the right one.
            self.ready = Some(self.chain(set));
        }
        if let Some(ready) = self.ready.take() {
            self.ready = self.between.fresh.put(ready).err();
        }
        self.nears.retain(|near| !near.alone());
        let began = Instant::now();
        let mut worked = false;
        for near in &mut self.nears {
            while near.work() {
                worked = true;
            }
        }
        let now = Instant::now();
        if worked {
            self.worked = now;
            let spent = u64::try_from((now - began).as_nanos()).unwrap_or(u64::MAX);
            self.between.spent.fetch_add(spent, Ordering::Relaxed);
        }
        if self.nears.is_empty() || now - self.worked > RESTS {
            return if self.nears.is_empty() {
                LOOKS
            } else {
                // The first blocks after a rest have the engine without a
                // model.
                RESTS / 6
            };
        }
        if worked {
            // The next block comes when this one's time is over.
            let block = Duration::from_secs_f64(self.kind.block as f64 / self.kind.rate as f64);
            return block.mul_f64(0.6);
        }
        SOON
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aside::tests::Later;
    use crate::testing::{level, voice};

    /// The model has done its work each time, and the sound begins where it
    /// did.
    #[test]
    fn a_take_is_as_long_as_it_was_and_begins_at_the_same_moment() {
        let make: Make = |engine| match engine {
            Engine::Neural => Some(Later::aside()),
            Engine::Light => Some(Later::here()),
            Engine::Off | Engine::Classic => None,
        };
        for (rate, channels) in [(48_000, 1), (48_000, 2), (44_100, 1)] {
            let kind = Kind {
                rate,
                channels,
                block: rate / 100,
            };
            let one = voice(rate as f32, 3 * rate + 77, -12.0);
            let take: Vec<f32> = one
                .iter()
                .flat_map(|s| std::iter::repeat_n(*s, channels))
                .collect();
            for engine in [Engine::Off, Engine::Neural, Engine::Light] {
                let set = Settings {
                    on: true,
                    engine,
                    strength: 1.0,
                    ..Settings::RAW
                };
                let mut sound = take.clone();
                at_once(kind, set, make, &mut sound);
                assert_eq!(sound.len(), take.len());
                let from = rate * channels;
                let apart: Vec<f32> = sound[from..]
                    .iter()
                    .zip(&take[from..])
                    .map(|(a, b)| a - b)
                    .collect();
                let under = level(&take[from..]) - level(&apart);
                assert!(under > 30.0, "{rate} {channels} {engine:?}: {under}");
            }
        }
    }
}
