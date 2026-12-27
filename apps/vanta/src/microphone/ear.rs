//! What the page's meters show (`06` M5): the readings the effect left
//! since the last look, put together.

use vanta_audio::chain::{Levels, STAGES};
use vanta_audio::level::SILENCE;
use vanta_audio::link::{Beat, Page, Seat, State, SEATS};
use vanta_audio::spectrum::Points;

/// Between two looks the loudest counts, and the furthest down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    pub levels: Levels,
    pub before: Points,
    pub after: Points,
    pub state: State,
    /// How late the sound is, s; how much of the time there is it takes;
    /// the blocks that took more since the microphone was opened.
    pub delay: f32,
    pub cost: f32,
    pub missed: u32,
}

/// Follows the seat whose sound runs.
#[derive(Debug, Default)]
pub struct Ear {
    seat: Option<usize>,
    beats: [u64; SEATS],
    seen: u32,
    /// The loudest of each reading as it came in, while they are kept.
    kept: Option<Vec<f32>>,
}

/// As many readings as are kept: half a minute of them.
const KEPT: usize = 3000;

impl Ear {
    /// The seat it follows.
    pub fn seat<'a>(&self, page: &'a Page) -> Option<&'a Seat> {
        page.seats.get(self.seat?)
    }

    /// Keeps how loud each reading came in, from now on.
    pub fn keep(&mut self) {
        self.kept = Some(Vec::new());
    }

    /// What was kept; no more is.
    pub fn kept(&mut self) -> Vec<f32> {
        self.kept.take().unwrap_or_default()
    }

    /// What came since the last time; none: no sound runs. Asks for more.
    pub fn hear(&mut self, page: &Page) -> Option<Heard> {
        let beats = page.beats();
        let went: [u64; SEATS] = std::array::from_fn(|i| {
            let now = beats[i].map_or(0, |b| b.beats);
            now.saturating_sub(std::mem::replace(&mut self.beats[i], now))
        });
        // The one it follows, as long as that runs; else the one that ran
        // most.
        let kept = self.seat.filter(|i| went[*i] > 0);
        let most = (0..SEATS).max_by_key(|i| went[*i]).filter(|i| went[*i] > 0);
        let i = kept.or(most)?;
        let seat = &page.seats[i];
        if self.seat.replace(i) != Some(i) {
            self.seen = 0;
            // What it left before is not of now.
            seat.meters.read(&mut self.seen, |_| ());
        }
        seat.ask();
        let mut all: Option<Levels> = None;
        seat.meters.read(&mut self.seen, |numbers| {
            let new = Levels::from_numbers(numbers);
            if let Some(kept) = self.kept.as_mut().filter(|k| k.len() < KEPT) {
                kept.push(new.peaks[0]);
            }
            all = Some(match all {
                Some(old) => both(&old, &new),
                None => new,
            });
        });
        let beat = beats[i]?;
        Some(Heard {
            levels: all?,
            before: seat.drawn(false),
            after: seat.drawn(true),
            state: beat.state,
            delay: beat.delay as f32 / beat.rate.max(1) as f32,
            cost: seat.cost(),
            missed: beat.missed,
        })
    }
}

/// The sound that comes, when it is of a kind the effect only hands on: its
/// samples a second, and its channels. None too while none comes.
pub fn unfit(beats: &[Option<Beat>; SEATS]) -> Option<(u32, u32)> {
    let come = || beats.iter().flatten().filter(|b| b.state != State::Idle);
    // The format may just be changing: one that it works on counts.
    let all = come().all(|b| b.state == State::Format);
    let first = come().next().filter(|_| all)?;
    Some((first.rate, first.channels))
}

fn both(old: &Levels, new: &Levels) -> Levels {
    Levels {
        peaks: std::array::from_fn::<f32, STAGES, _>(|i| old.peaks[i].max(new.peaks[i])),
        clicks: old.clicks.max(new.clicks),
        gate: old.gate.max(new.gate),
        soft: old.soft.max(new.soft),
        compressor: old.compressor.max(new.compressor),
        limiter: old.limiter.max(new.limiter),
        voice: old.voice.max(new.voice),
        ..*new
    }
}

/// A meter falls no faster than this, decibels a second.
const FALLS: f32 = 26.0;
/// The mark at its loudest stays so long, s.
const STAYS: f32 = 1.2;

/// One meter's needle: up at once, down slowly; and the mark it left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Needle {
    pub at: f32,
    pub mark: f32,
    left: f32,
}

impl Default for Needle {
    fn default() -> Self {
        Needle {
            at: SILENCE,
            mark: SILENCE,
            left: 0.0,
        }
    }
}

impl Needle {
    /// `secs` later the level is `level`.
    pub fn go(&mut self, level: f32, secs: f32) {
        self.at = level.max(self.at - FALLS * secs).max(SILENCE);
        self.left -= secs;
        if self.at >= self.mark {
            (self.mark, self.left) = (self.at, STAYS);
        } else if self.left <= 0.0 {
            self.mark = (self.mark - FALLS * secs).max(self.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::link::ASKED;

    #[test]
    fn the_loudest_since_the_last_look_is_shown() {
        let page = Page::default();
        page.begin();
        let mut ear = Ear::default();
        assert_eq!(ear.hear(&page), None, "nobody listens");
        let seat = page.sit(1, 48_000, 1).unwrap();
        seat.late(480);
        let say = |peak: f32, down: f32| {
            let mut levels = Levels {
                compressor: down,
                ..Levels::default()
            };
            levels.peaks[0] = peak;
            seat.meters.write(&levels.numbers());
            seat.beat(State::Processed);
        };
        say(-3.0, 9.0);
        assert_eq!(ear.hear(&page), None, "from before the page was seen");
        assert!((0..ASKED).all(|_| seat.asked()), "it asks for more");
        for (peak, down) in [(-30.0, 1.0), (-12.0, 4.0), (-20.0, 2.0)] {
            say(peak, down);
        }
        let heard = ear.hear(&page).expect("it runs");
        assert_eq!(heard.levels.peaks[0], -12.0);
        assert!(ear.kept().is_empty(), "nobody asked");
        assert_eq!(heard.levels.compressor, 4.0);
        assert!((heard.delay - 0.01).abs() < 1e-6);
        assert_eq!(ear.hear(&page), None, "nothing new");
        ear.keep();
        say(-30.0, 0.0);
        say(-25.0, 0.0);
        ear.hear(&page);
        assert_eq!(ear.kept(), [-30.0, -25.0]);
        assert!(ear.seat(&page).is_some());
    }

    #[test]
    fn it_follows_the_sound_that_runs() {
        let page = Page::default();
        page.begin();
        let mut ear = Ear::default();
        let seats = [page.sit(1, 48_000, 1), page.sit(1, 44_100, 2)].map(Option::unwrap);
        let say = |i: usize, peak: f32| {
            let mut levels = Levels::default();
            levels.peaks[0] = peak;
            seats[i].meters.write(&levels.numbers());
            seats[i].beat(State::Raw);
        };
        say(0, -1.0);
        ear.hear(&page);
        for _ in 0..3 {
            say(0, -10.0);
            (0..5).for_each(|_| say(1, -20.0));
            assert_eq!(ear.hear(&page).unwrap().levels.peaks[0], -10.0);
        }
        // Its program closed the microphone; another still has it.
        say(1, -20.0);
        ear.hear(&page);
        say(1, -21.0);
        assert_eq!(ear.hear(&page).unwrap().levels.peaks[0], -21.0);
    }

    #[test]
    fn a_sound_the_effect_only_hands_on_is_known() {
        let page = Page::default();
        page.begin();
        assert_eq!(unfit(&page.beats()), None, "nobody listens");
        let seat = page.sit(1, 16_000, 1).unwrap();
        assert_eq!(unfit(&page.beats()), None, "no sound yet");
        seat.beat(State::Format);
        assert_eq!(unfit(&page.beats()), Some((16_000, 1)));
        // Another format was chosen in Windows.
        let new = page.sit(1, 48_000, 2).unwrap();
        new.beat(State::Processed);
        assert_eq!(unfit(&page.beats()), None);
        seat.leave();
        new.beat(State::Raw);
        assert_eq!(unfit(&page.beats()), None, "bypassed");
    }

    #[test]
    fn a_needle_is_up_at_once_and_falls_slowly() {
        let mut n = Needle::default();
        n.go(-10.0, 0.03);
        assert_eq!((n.at, n.mark), (-10.0, -10.0));
        n.go(-60.0, 0.5);
        assert_eq!((n.at, n.mark), (-23.0, -10.0));
        n.go(-60.0, 0.5);
        n.go(-60.0, 0.5);
        assert!(n.at < -45.0 && n.mark < -10.0);
    }
}
