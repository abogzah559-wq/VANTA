//! A [`Chain`] with a seat on the page the app shares (`06` M2): takes the
//! settings, gives the meters. What the effect in Windows' audio engine does
//! with each block, without Windows: nothing here takes memory, waits or
//! fails.

use std::sync::Arc;
use std::time::Duration;

use crate::chain::{Chain, STAGES};
use crate::keeper::{is_model, Between, Keeper, Kind, Make};
use crate::level::Ramp;
use crate::link::{Learn, Page, Seat, State};
use crate::settings::{Engine, Settings};

/// How long the room is listened to, s (`06` M3).
const LEARN: f32 = 3.0;

/// How long a new chain runs beside the old one before it is heard, s: its
/// filters and what it knows of the noise come to rest.
const WARM: f32 = 0.6;
/// How long one goes over into the other, s.
const OVER: f32 = 0.03;

/// Another chain on its way.
struct Coming {
    chain: Box<Chain>,
    warm: usize,
    share: Ramp,
}

pub struct Seated {
    chain: Box<Chain>,
    coming: Option<Coming>,
    /// Given back as soon as its slot is free.
    leaving: Option<Box<Chain>>,
    between: Arc<Between>,
    kind: Kind,
    /// The engine the chain is made for: a model, or [`Engine::Off`] for
    /// all that need none; and whether its gate asks the model.
    made: (Engine, bool),
    /// The block as it came, for the chain that is coming.
    beside: Vec<f32>,
    set: Settings,
    /// The frames the room is still listened to.
    learning: usize,
    learn: usize,
}

impl Seated {
    /// For sound of this kind. Without settings on the page the sound goes
    /// on as it comes: VANTA is not there to say what it should do.
    pub fn new(kind: Kind, seat: Option<&Seat>) -> Seated {
        let words = seat.and_then(|s| s.settings.take().or(s.settings.last()));
        let set = words.map_or(Settings::RAW, |w| Settings::from_words(&w));
        let rate = kind.rate as f32;
        // A model takes a while to be made: until then without one.
        let chain = Box::new(Chain::new(rate, kind.channels, set, None));
        if let Some(seat) = seat {
            seat.late(chain.delay() as u32);
        }
        Seated {
            chain,
            coming: None,
            leaving: None,
            between: Arc::default(),
            kind,
            made: (Engine::Off, false),
            beside: vec![0.0; kind.block * kind.channels],
            set,
            learning: 0,
            learn: (rate * LEARN) as usize,
        }
    }

    pub fn delay(&self) -> usize {
        self.chain.delay()
    }

    /// What makes the other chains, to be called on a thread of its own.
    pub fn keeper(&self, make: Make) -> impl FnOnce() -> Keeper + Send + use<> {
        let (between, kind) = (Arc::clone(&self.between), self.kind);
        move || Keeper::new(between, kind, make)
    }

    /// The time the models worked on their own thread since this was asked.
    pub fn aside(&self) -> Duration {
        self.between.spent()
    }

    /// Asks for the chain the engine chosen needs, and takes the one that
    /// was made.
    fn exchange(&mut self, seat: &Seat) {
        if let Some(old) = self.leaving.take() {
            self.leaving = self.between.old.put(old).err();
        }
        // With a model the gate that asks who speaks holds less back.
        let wanted = match self.set.engine {
            engine if is_model(engine) => (engine, self.set.gate.smart),
            _ => (Engine::Off, false),
        };
        if wanted != self.made && self.between.wanted.put(self.set).is_ok() {
            self.made = wanted;
        }
        // One at a time; and the room is learned to its end first.
        if self.coming.is_some() || self.leaving.is_some() || self.learning > 0 {
            return;
        }
        if let Some(chain) = self.between.fresh.take() {
            seat.late(chain.delay() as u32);
            self.coming = Some(Coming {
                chain,
                warm: (self.kind.rate as f32 * WARM) as usize,
                share: Ramp::at(0.0),
            });
        }
    }

    /// The block through the chain, and through the one that is coming.
    fn run(&mut self, sound: &mut [f32]) {
        let Some(coming) = &mut self.coming else {
            self.chain.block(sound);
            return;
        };
        let channels = self.kind.channels;
        let beside = &mut self.beside[..sound.len()];
        beside.copy_from_slice(sound);
        self.chain.block(sound);
        coming.chain.block(beside);
        if coming.warm > 0 {
            coming.warm = coming.warm.saturating_sub(sound.len() / channels);
            return;
        }
        let over = (self.kind.rate as f32 * OVER) as u32;
        coming.share.go(1.0, over);
        let frames = sound.chunks_exact_mut(channels);
        for (frame, new) in frames.zip(beside.chunks_exact(channels)) {
            let share = coming.share.step();
            for (s, n) in frame.iter_mut().zip(new) {
                *s += share * (n - *s);
            }
        }
        if coming.share.rests_at(1.0) {
            if let Some(coming) = self.coming.take() {
                self.leaving = Some(std::mem::replace(&mut self.chain, coming.chain));
            }
        }
    }

    /// A block of interleaved frames, changed where it is.
    pub fn block(&mut self, page: &Page, seat: &Seat, sound: &mut [f32]) -> State {
        if let Some(words) = seat.settings.take() {
            self.set = Settings::from_words(&words);
        }
        let on = self.set.on && !page.stopped();
        let set = Settings { on, ..self.set };
        self.chain.set(set);
        self.exchange(seat);
        if let Some(coming) = &mut self.coming {
            coming.chain.set(set);
        }
        if seat.anew() {
            self.chain.listen_anew();
        }
        if seat.learning() == Learn::Asked {
            seat.learn(Learn::Listening);
            self.chain.learn();
            self.learning = self.learn;
        }
        let asked = seat.asked();
        self.chain.draw(asked);
        for part in sound.chunks_mut(self.beside.len().max(1)) {
            self.run(part);
        }
        seat.lagged(self.chain.late());
        if asked {
            seat.meters.write(&self.chain.levels().numbers());
            let (before, after) = self.chain.drawn();
            for (after, points) in [(false, before), (true, after)] {
                if let Some(points) = points {
                    seat.draw(after, points);
                }
            }
        }
        if self.learning > 0 {
            self.learning = self
                .learning
                .saturating_sub(sound.len() / self.kind.channels);
            if self.learning == 0 {
                match self.chain.learned() {
                    Some(room) => seat.learned(&room),
                    None => seat.learn(Learn::No),
                }
            }
        }
        if on {
            State::Processed
        } else {
            State::Raw
        }
    }
}

const _: () = assert!(STAGES + 9 <= crate::post::NUMBERS);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aside::tests::Later;
    use crate::chain::{Levels, Stage};
    use crate::settings::Profile;
    use crate::testing::{hiss, level, tone, voice};

    fn page() -> Page {
        let page = Page::default();
        page.begin();
        page
    }

    fn kind(rate: usize, channels: usize) -> Kind {
        Kind {
            rate,
            channels,
            block: rate / 100,
        }
    }

    #[test]
    fn another_engine_comes_while_the_sound_runs() {
        let page = page();
        let seat = page.sit(1, 48_000, 1).unwrap();
        let mut s = Seated::new(kind(48_000, 1), Some(seat));
        let mut keeper = s.keeper(|engine| (engine == Engine::Neural).then(Later::aside))();
        let mut set = Settings {
            engine: Engine::Classic,
            ..Settings::RAW
        };
        set.on = true;
        let loud = |out: &[f32]| level(&out[out.len() - 24_000..]);
        let step = |out: &[f32]| {
            let steps = out.windows(2).map(|w| (w[1] - w[0]).abs());
            steps.fold(0f32, f32::max)
        };
        let mut n = 0;
        let mut run = |blocks: usize, works: bool| {
            let mut out = tone(48_000.0, 400.0, -20.0, 480 * (n + blocks));
            let out = out.split_off(480 * n);
            n += blocks;
            let mut out = out;
            for b in out.chunks_mut(480) {
                s.block(&page, seat, b);
                if works {
                    keeper.turn();
                }
            }
            out
        };
        page.send(&set.words());
        let most = step(&run(200, true)) * 1.3;
        let delay = || page.beats()[0].unwrap().delay;
        let before = delay();
        // A model: heard some 0.6 s later, 20 ms more of delay without the
        // half that is held back for clicks, no step.
        set.engine = Engine::Neural;
        page.send(&set.words());
        let out = run(200, true);
        assert!(step(&out) < most, "{} {most}", step(&out));
        assert_eq!(delay(), before + 960 - 24);
        assert!((loud(&out) + 23.01).abs() < 0.2, "{}", loud(&out));
        assert_eq!(page.beats()[0].unwrap().missed, 0);
        // The gate asks it: 5 ms less, and as quietly.
        set.gate.smart = true;
        page.send(&set.words());
        assert!(step(&run(200, true)) < most);
        assert_eq!(delay(), before + 960 - 24 - 240);
        // It did not come to work: the other engine, and it is counted.
        run(20, false);
        assert_eq!(page.beats()[0].unwrap().missed, 1);
        run(100, true);
        // One that is not there is as none: the delay is the least again.
        set.engine = Engine::Light;
        page.send(&set.words());
        assert!(step(&run(200, true)) < most);
        assert_eq!(delay(), before);
        // What the model took of its thread's time is told once.
        assert!(!s.aside().is_zero());
        assert!(s.aside().is_zero());
    }

    #[test]
    fn it_does_what_the_app_sends_and_stops_when_told() {
        let page = page();
        let seat = page.sit(1, 48_000, 1).unwrap();
        let mut s = Seated::new(kind(48_000, 1), Some(seat));
        let mut run = |seconds: usize| {
            let mut out = tone(48_000.0, 400.0, -30.0, 48_000 * seconds);
            let mut state = State::Idle;
            for b in out.chunks_mut(480) {
                state = s.block(&page, seat, b);
            }
            (state, level(&out[out.len() - 24_000..]))
        };
        assert_eq!(run(1).0, State::Raw, "nobody said anything");
        let louder = Settings {
            engine: Engine::Off,
            trim: 6.0,
            gate: Default::default(),
            compressor: crate::dynamics::Compressor {
                on: false,
                ..Default::default()
            },
            ..Settings::default()
        };
        page.send(&louder.words());
        let (state, loud) = run(1);
        assert_eq!(state, State::Processed);
        assert!((loud - (-30.0 + 6.0 - 3.01)).abs() < 0.3, "{loud}");
        page.stop(true);
        let (state, loud) = run(1);
        assert_eq!(state, State::Raw);
        assert!((loud - (-30.0 - 3.01)).abs() < 0.1, "{loud}");
        page.stop(false);
        assert_eq!(run(1).0, State::Processed);
    }

    #[test]
    fn the_meters_and_the_spectrum_come_while_somebody_looks() {
        let page = page();
        let seat = page.sit(1, 48_000, 2).unwrap();
        page.send(&Profile::Streaming.settings().words());
        let mut s = Seated::new(kind(48_000, 2), Some(seat));
        let mut run = |blocks: usize| {
            let one = voice(48_000.0, 480 * blocks, -12.0);
            let mut both: Vec<f32> = one.iter().flat_map(|s| [*s, *s]).collect();
            for b in both.chunks_mut(960) {
                s.block(&page, seat, b);
            }
        };
        let mut seen = 0;
        run(20);
        seat.meters.read(&mut seen, |_| panic!("nobody looks"));
        seat.ask();
        run(25);
        let mut read = vec![];
        seat.meters
            .read(&mut seen, |n| read.push(Levels::from_numbers(n)));
        assert_eq!(read.len(), 25);
        assert!(read.iter().any(|l| l.peaks[Stage::In as usize] > -20.0));
        assert!(seat.drawn(false).iter().any(|p| *p > -60.0));
        assert!(seat.drawn(true).iter().any(|p| *p > -60.0));
    }

    #[test]
    fn the_room_is_learned_in_three_seconds() {
        let page = page();
        let seat = page.sit(1, 44_100, 1).unwrap();
        let mut s = Seated::new(kind(44_100, 1), Some(seat));
        seat.learn(Learn::Asked);
        let mut room = hiss(3, 44_100 * 4, -50.0);
        let mut blocks = 0;
        for b in room.chunks_mut(441) {
            s.block(&page, seat, b);
            blocks += 1;
            if seat.learning() == Learn::Done {
                break;
            }
        }
        assert_eq!(blocks, 300);
        let room = seat.room().expect("a room");
        // White noise: as much in every hertz, but for the lowest bands.
        let hertz = 10f32.powf(-5.0) / 22_050.0;
        for (i, r) in room.iter().enumerate().skip(1) {
            assert!((r / hertz).log10().abs() < 0.12, "{i}: {}", r / hertz);
        }
    }
}
