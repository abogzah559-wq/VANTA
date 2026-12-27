//! The page of memory the app shares with the microphone effect
//! (`vanta_apo.dll`) in Windows' audio engine. The effect makes it, one for
//! a microphone, when Windows gives it that microphone's sound; the app
//! opens it by name.
//!
//! Windows may hold several effects for one microphone for a while (the
//! sound's format changes: the new one is there before the old one goes), so
//! each takes a [`Seat`]. Everything here is a number either side may read
//! at any time; nobody waits for anybody.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::chain::{Levels, STAGES};
use crate::post::{Mailbox, Meters, Numbers, NUMBERS};
use crate::quiet::{self, Room};
use crate::spectrum::{Points, POINTS};

/// "VNTm", and the shape of [`Page`]: another one is left alone.
pub const MAGIC: u32 = 0x6D54_4E56;
pub const SHAPE: u32 = 2;

/// Effects of one microphone at once.
pub const SEATS: usize = 4;

/// The event the effect sets when Windows gives it a microphone's sound:
/// the app, which makes the event and waits for it, then sends the
/// settings. Nobody looks at anything meanwhile.
pub const HERE: &str = "Global\\VANTA-microphone-here";

/// The blocks the meters go on for after the app asked: a second of them.
pub const ASKED: u32 = 100;

/// The page's name for the microphone `guid` (the last part of Windows'
/// name for it, with its braces). The audio engine runs in the services'
/// session: hence `Global`.
pub fn name(guid: &str) -> String {
    format!("Global\\VANTA-microphone-{}", guid.to_ascii_lowercase())
}

/// What an effect does with the sound it gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// No sound yet.
    Idle = 0,
    /// VANTA's processing.
    Processed = 1,
    /// Handed on as it came: turned off.
    Raw = 2,
    /// Handed on as it came: a format VANTA does not process.
    Format = 3,
}

impl State {
    pub fn from_code(code: u32) -> State {
        match code {
            1 => State::Processed,
            2 => State::Raw,
            3 => State::Format,
            _ => State::Idle,
        }
    }
}

/// One effect. Zeroes: free.
#[repr(C, align(64))]
#[derive(Debug, Default)]
pub struct Seat {
    /// The audio engine's process that has the seat; 0: nobody.
    taken: AtomicU32,
    state: AtomicU32,
    rate: AtomicU32,
    channels: AtomicU32,
    /// The blocks of sound handled since the seat was taken.
    beats: AtomicU64,
    /// The frames the sound is late by.
    delay: AtomicU32,
    /// How much of the time there was the last blocks took, a float: 1 is
    /// all of it; and the blocks that took more.
    cost: AtomicU32,
    missed: AtomicU32,
    /// The blocks the meters are still wanted for.
    asked: AtomicU32,
    /// Loudness is to be told anew; the room is to be learned ([`Learn`]).
    anew: AtomicU32,
    learn: AtomicU32,
    room: Numbered<{ quiet::BANDS }>,
    pub settings: Mailbox,
    pub meters: Meters,
    /// Before the equaliser and after it.
    spectra: [Numbered<POINTS>; 2],
}

/// Floats either side may read while the other writes: each by itself is
/// whole.
#[repr(C)]
#[derive(Debug)]
struct Numbered<const N: usize>([AtomicU32; N]);

impl<const N: usize> Default for Numbered<N> {
    fn default() -> Self {
        Numbered(std::array::from_fn(|_| AtomicU32::new(0)))
    }
}

impl<const N: usize> Numbered<N> {
    fn write(&self, numbers: &[f32; N]) {
        for (to, v) in self.0.iter().zip(numbers) {
            to.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    fn read(&self) -> [f32; N] {
        std::array::from_fn(|i| f32::from_bits(self.0[i].load(Ordering::Relaxed)))
    }
}

/// How far learning the room is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Learn {
    No = 0,
    /// The app asks for it.
    Asked = 1,
    /// The effect listens.
    Listening = 2,
    /// The room is on the page.
    Done = 3,
}

/// The meters as numbers, and back.
impl Levels {
    pub fn numbers(&self) -> Numbers {
        let mut out = [0.0; NUMBERS];
        out[..STAGES].copy_from_slice(&self.peaks);
        let rest = [
            self.clicks,
            self.gate,
            self.soft,
            self.compressor,
            self.limiter,
            self.voice,
            self.noise,
            self.loudness,
            self.whole,
        ];
        out[STAGES..STAGES + rest.len()].copy_from_slice(&rest);
        out
    }

    pub fn from_numbers(numbers: &Numbers) -> Levels {
        let at = |i: usize| numbers[STAGES + i];
        Levels {
            peaks: std::array::from_fn(|i| numbers[i]),
            clicks: at(0),
            gate: at(1),
            soft: at(2),
            compressor: at(3),
            limiter: at(4),
            voice: at(5),
            noise: at(6),
            loudness: at(7),
            whole: at(8),
        }
    }
}

/// What a seat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Beat {
    pub state: State,
    pub rate: u32,
    pub channels: u32,
    pub beats: u64,
    /// The frames the sound is late by.
    pub delay: u32,
    pub missed: u32,
}

impl Seat {
    /// Another block handled. For the audio engine's own thread: a few
    /// numbers written, no more.
    pub fn beat(&self, state: State) {
        self.state.store(state as u32, Ordering::Relaxed);
        self.beats.fetch_add(1, Ordering::Release);
    }

    /// What the last block took of its time, and what a model took of it on
    /// its own thread.
    pub fn took(&self, part: f32, aside: f32) {
        let was = f32::from_bits(self.cost.load(Ordering::Relaxed));
        let now = was + 0.02 * (part + aside - was);
        self.cost.store(now.to_bits(), Ordering::Relaxed);
        if part >= 1.0 {
            self.missed.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The model's answer was late so many times more: it counts as time
    /// that did not suffice.
    pub fn lagged(&self, times: u32) {
        if times > 0 {
            self.missed.fetch_add(times, Ordering::Relaxed);
        }
    }

    pub fn cost(&self) -> f32 {
        f32::from_bits(self.cost.load(Ordering::Relaxed))
    }

    pub fn late(&self, frames: u32) {
        self.delay.store(frames, Ordering::Relaxed);
    }

    /// The app looks at the meters: again within a second, or they stop.
    pub fn ask(&self) {
        self.asked.store(ASKED, Ordering::Relaxed);
    }

    /// Whether somebody looks at the meters; for each block, once.
    pub fn asked(&self) -> bool {
        let left = self.asked.load(Ordering::Relaxed).min(ASKED);
        if left > 0 {
            self.asked.store(left - 1, Ordering::Relaxed);
        }
        left > 0
    }

    pub fn tell_anew(&self) {
        self.anew.store(1, Ordering::Relaxed);
    }

    pub fn anew(&self) -> bool {
        self.anew.load(Ordering::Relaxed) != 0 && self.anew.swap(0, Ordering::Relaxed) != 0
    }

    pub fn learning(&self) -> Learn {
        match self.learn.load(Ordering::Acquire) {
            1 => Learn::Asked,
            2 => Learn::Listening,
            3 => Learn::Done,
            _ => Learn::No,
        }
    }

    pub fn learn(&self, how: Learn) {
        self.learn.store(how as u32, Ordering::Release);
    }

    /// The room learned, for [`Learn::Done`].
    pub fn learned(&self, room: &Room) {
        self.room.write(room);
        self.learn(Learn::Done);
    }

    pub fn room(&self) -> Option<Room> {
        let room = (self.learning() == Learn::Done).then(|| self.room.read())?;
        room.iter().all(|r| (0.0..=1.0).contains(r)).then_some(room)
    }

    /// `after` the equaliser, or before it.
    pub fn draw(&self, after: bool, points: &Points) {
        self.spectra[usize::from(after)].write(points);
    }

    pub fn drawn(&self, after: bool) -> Points {
        self.spectra[usize::from(after)].read()
    }

    /// The seat is free again.
    pub fn leave(&self) {
        self.state.store(State::Idle as u32, Ordering::Relaxed);
        self.taken.store(0, Ordering::Release);
    }

    fn read(&self) -> Option<Beat> {
        if self.taken.load(Ordering::Acquire) == 0 {
            return None;
        }
        Some(Beat {
            beats: self.beats.load(Ordering::Acquire),
            state: State::from_code(self.state.load(Ordering::Relaxed)),
            rate: self.rate.load(Ordering::Relaxed),
            channels: self.channels.load(Ordering::Relaxed),
            delay: self.delay.load(Ordering::Relaxed),
            missed: self.missed.load(Ordering::Relaxed),
        })
    }
}

/// See the top of this file. Zeroes: a page nobody has begun.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Page {
    magic: AtomicU32,
    shape: AtomicU32,
    /// Not zero: every effect hands the sound on as it comes, whatever the
    /// settings say (`06` M7).
    stop: AtomicU32,
    pub seats: [Seat; SEATS],
}

impl Page {
    /// Makes a page of zeroes one of this shape. More than one effect may
    /// do it at the same time.
    pub fn begin(&self) {
        self.shape.store(SHAPE, Ordering::Relaxed);
        self.magic.store(MAGIC, Ordering::Release);
    }

    /// Whether it is a page of this shape (another VANTA's may be another).
    pub fn is_ours(&self) -> bool {
        self.magic.load(Ordering::Acquire) == MAGIC && self.shape.load(Ordering::Relaxed) == SHAPE
    }

    pub fn stop(&self, stop: bool) {
        self.stop.store(u32::from(stop), Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) != 0
    }

    /// Settings for every effect there is, and for those that come to its
    /// seat while the page is there.
    pub fn send(&self, words: &crate::settings::Words) {
        self.seats.iter().for_each(|s| s.settings.send(words));
    }

    /// A seat for an effect of the audio engine's process `engine`, for
    /// sound of `rate` and `channels`: a free one, or one of an engine that
    /// is no more. None: all are taken.
    pub fn sit(&self, engine: u32, rate: u32, channels: u32) -> Option<&Seat> {
        let free = |s: &&Seat| s.taken.load(Ordering::Acquire) == 0;
        // A free one first: an engine that seems gone may only be another.
        let mut seats = self.seats.iter().filter(free).chain(&self.seats);
        seats.find(|seat| {
            let held = seat.taken.load(Ordering::Acquire);
            if held == engine {
                return false;
            }
            let mine =
                seat.taken
                    .compare_exchange(held, engine, Ordering::AcqRel, Ordering::Relaxed);
            if mine.is_err() {
                return false;
            }
            seat.state.store(State::Idle as u32, Ordering::Relaxed);
            seat.beats.store(0, Ordering::Relaxed);
            for zero in [
                &seat.delay,
                &seat.cost,
                &seat.missed,
                &seat.asked,
                &seat.learn,
            ] {
                zero.store(0, Ordering::Relaxed);
            }
            seat.meters.begin();
            seat.rate.store(rate, Ordering::Relaxed);
            seat.channels.store(channels, Ordering::Relaxed);
            true
        })
    }

    /// Every taken seat, by its number.
    pub fn beats(&self) -> [Option<Beat>; SEATS] {
        std::array::from_fn(|i| self.seats[i].read())
    }
}

/// The seat whose sound runs: one that handled something between `before`
/// and `now`, the one that handled most.
pub fn running(before: &[Option<Beat>; SEATS], now: &[Option<Beat>; SEATS]) -> Option<Beat> {
    before
        .iter()
        .zip(now)
        .filter_map(|(b, n)| {
            let n = (*n)?;
            // A seat taken since, or taken again, began at nothing.
            let from = b.map_or(0, |b| if b.beats <= n.beats { b.beats } else { 0 });
            (n.beats > from).then_some((n.beats - from, n))
        })
        .max_by_key(|(more, _)| *more)
        .map(|(_, beat)| beat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_zeroes_is_nobodys_until_it_is_begun() {
        let page = Page::default();
        assert!(!page.is_ours());
        assert_eq!(page.beats(), [None; SEATS]);
        page.begin();
        assert!(page.is_ours());
    }

    #[test]
    fn every_effect_has_a_seat_of_its_own() {
        let page = Page::default();
        page.begin();
        let seats: Vec<&Seat> = (0..SEATS)
            .map(|_| page.sit(7, 48_000, 2).expect("a free seat"))
            .collect();
        for (i, a) in seats.iter().enumerate() {
            for b in &seats[i + 1..] {
                assert!(!std::ptr::eq(*a, *b));
            }
        }
        assert!(page.sit(7, 48_000, 2).is_none(), "all are taken");
        seats[2].leave();
        assert!(std::ptr::eq(page.sit(7, 44_100, 1).unwrap(), seats[2]));
    }

    #[test]
    fn a_seat_of_an_engine_that_is_gone_is_taken_again() {
        let page = Page::default();
        page.begin();
        for _ in 0..SEATS {
            page.sit(7, 48_000, 2).unwrap().beat(State::Processed);
        }
        let seat = page.sit(8, 16_000, 1).expect("the old engine's seat");
        seat.beat(State::Format);
        let beat = page.beats()[0].unwrap();
        assert_eq!(
            beat,
            Beat {
                state: State::Format,
                rate: 16_000,
                channels: 1,
                beats: 1,
                delay: 0,
                missed: 0,
            }
        );
    }

    #[test]
    fn settings_wait_in_the_seat_and_the_meters_go_only_while_asked() {
        let page = Page::default();
        page.begin();
        let words = crate::settings::Profile::Streaming.settings().words();
        page.send(&words);
        let seat = page.sit(7, 48_000, 1).unwrap();
        assert_eq!(seat.settings.take(), Some(words));
        seat.leave();
        // The next effect in it begins with them.
        let seat = page.sit(9, 48_000, 1).unwrap();
        assert_eq!(seat.settings.last(), Some(words));

        assert!(!seat.asked());
        seat.ask();
        assert_eq!(
            (0..2 * ASKED).filter(|_| seat.asked()).count(),
            ASKED as usize
        );

        let levels = Levels {
            voice: 0.5,
            whole: -18.0,
            ..Levels::default()
        };
        assert_eq!(Levels::from_numbers(&levels.numbers()), levels);

        seat.learn(Learn::Asked);
        assert_eq!(seat.room(), None);
        seat.learned(&[0.25; quiet::BANDS]);
        assert_eq!(seat.room(), Some([0.25; quiet::BANDS]));
        assert!(!page.stopped());
        page.stop(true);
        assert!(page.stopped());

        for _ in 0..500 {
            seat.took(0.05, 0.2);
        }
        seat.took(0.5, 1.0);
        assert!((0.25..0.3).contains(&seat.cost()));
        assert_eq!(page.beats()[0].unwrap().missed, 0);
        seat.took(1.5, 0.0);
        assert_eq!(page.beats()[0].unwrap().missed, 1);
    }

    #[test]
    fn the_running_seat_is_the_one_that_handles_sound() {
        let page = Page::default();
        page.begin();
        let old = page.sit(7, 44_100, 2).unwrap();
        for _ in 0..100 {
            old.beat(State::Raw);
        }
        let new = page.sit(7, 48_000, 1).unwrap();
        let before = page.beats();
        assert_eq!(running(&before, &page.beats()), None, "nobody moved");
        new.beat(State::Processed);
        let now = running(&before, &page.beats()).unwrap();
        assert_eq!((now.rate, now.state), (48_000, State::Processed));
        // The old one goes, and its seat is taken anew: fewer beats than
        // before, and yet it runs.
        old.leave();
        let again = page.sit(7, 96_000, 1).unwrap();
        for _ in 0..5 {
            again.beat(State::Processed);
        }
        assert_eq!(running(&before, &page.beats()).unwrap().rate, 96_000);
    }

    #[test]
    fn the_name_is_one_for_a_microphone_however_it_is_written() {
        assert_eq!(name("{4ED8903D-0000}"), name("{4ed8903d-0000}"));
        assert!(name("{x}").starts_with("Global\\"));
    }
}
