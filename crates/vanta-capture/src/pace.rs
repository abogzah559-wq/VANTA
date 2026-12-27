//! When a picture goes into the video (`05` C1): the video runs at a
//! constant rate, so every picture lands on one of its places, and what a
//! game draws at another rate, or a little off the same one, still moves
//! evenly.

/// 100 ns units in a second, as Windows counts.
const SECOND: i64 = 10_000_000;

/// The places of a constant rate, and the last one taken.
#[derive(Debug, Clone)]
pub struct Pace {
    fps: i64,
    /// The time of place 0.
    start: i64,
    last: Option<i64>,
}

impl Pace {
    pub fn new(fps: u32, start: i64) -> Self {
        Self {
            fps: i64::from(fps.max(1)),
            start,
            last: None,
        }
    }

    /// The time of a place. Worked out from the start each time: adding a
    /// rounded length 60 times a second would drift.
    pub fn time(&self, place: i64) -> i64 {
        self.start + place * SECOND / self.fps
    }

    /// The time of the next free place.
    pub fn next(&self) -> i64 {
        self.time(self.after_last())
    }

    /// The next free place.
    pub fn after_last(&self) -> i64 {
        self.last.map_or(0, |l| l + 1)
    }

    /// The time of the last place taken.
    pub fn last(&self) -> Option<i64> {
        self.last.map(|l| self.time(l))
    }

    /// The place for a picture drawn at `at`, or `None` when it came too
    /// soon after the last one: it waits, and a newer one may take its place.
    ///
    /// The next place is taken while the picture is within three quarters of
    /// a frame of it. Going to the nearest place instead would make a game
    /// running at the video's own rate, half way between two places, jump
    /// back and forth: one frame twice, one lost, many times a second.
    pub fn place(&self, at: i64) -> Option<i64> {
        let Some(last) = self.last else {
            return Some(self.nearest(at).max(0));
        };
        let next = last + 1;
        // In quarters of a frame, from the next place.
        let off = (at - self.time(next)) * self.fps * 4;
        if off < -3 * SECOND {
            None
        } else if off <= 3 * SECOND {
            Some(next)
        } else {
            Some(self.nearest(at).max(next))
        }
    }

    fn nearest(&self, at: i64) -> i64 {
        ((at - self.start) * self.fps + SECOND / 2).div_euclid(SECOND)
    }

    /// Takes a place and says its time.
    pub fn take(&mut self, place: i64) -> i64 {
        self.last = Some(place);
        self.time(place)
    }
}

/// The least time Windows should leave between two pictures it hands over,
/// 100 ns units, so that it makes few copies that would not be recorded.
///
/// A picture that comes sooner is not lost: Windows hands over the newest
/// one at the next refresh after this time (measured, `research/capture.md`).
/// So with half a frame the wait is never over a whole one, whatever the
/// game's rate and the screen's, one that follows the game included: at 60 a
/// second, a game drawing 300 is copied 75 times. The hundredth more keeps a
/// screen that refreshes exactly twice a frame from being copied twice.
pub fn least_between(fps: u32) -> i64 {
    SECOND / i64::from(fps.max(1)) * 51 / 100
}

/// The recorder's time from the performance counter's: the sound's clock is
/// the one everything keeps to, and the two do not count a second alike.
#[derive(Debug, Clone, Copy)]
pub struct Course {
    /// Where it was last bent: the counter's reading and the time then.
    from: i64,
    to: i64,
    /// How much faster it goes.
    bend: f64,
}

impl Course {
    pub const STRAIGHT: Self = Self {
        from: 0,
        to: 0,
        bend: 0.0,
    };

    pub fn at(&self, reading: i64) -> i64 {
        let gone = reading - self.from;
        self.to + gone + (gone as f64 * self.bend).round() as i64
    }

    /// Goes on from `reading` as much faster as `bend` says, without a jump.
    pub fn bend(&mut self, reading: i64, bend: f64) {
        *self = Self {
            from: reading,
            to: self.at(reading),
            bend,
        };
    }
}

/// The performance counter with the PC's sleeps taken out. It counts on
/// while the PC sleeps: an hour of that was an hour of silence and of one
/// still picture, made all at once.
#[derive(Debug)]
pub struct Awake {
    /// The counter, and the time awake, when they were last looked at.
    seen: Option<(i64, i64)>,
    /// All the sleeps, added up.
    slept: i64,
    /// The last one: from when on the counter, and how long.
    last: (i64, i64),
}

impl Awake {
    /// Shorter is the two counters' own difference, not a sleep.
    const NAP: i64 = 2 * SECOND;

    pub const NEW: Self = Self {
        seen: None,
        slept: 0,
        last: (0, 0),
    };

    /// The counter reads `counter` now, and Windows' time awake `awake`.
    /// Looked at every second or so: a sleep is known to that.
    pub fn look(&mut self, counter: i64, awake: i64) {
        if let Some((c, a)) = self.seen {
            let nap = (counter - c) - (awake - a);
            if nap >= Self::NAP {
                self.slept += nap;
                self.last = (c, nap);
            }
        }
        self.seen = Some((counter, awake));
    }

    /// A reading of the counter without the sleeps. One from before the last
    /// sleep keeps its place: sound taken then is handed over after it.
    pub fn at(&self, counter: i64) -> i64 {
        let (from, nap) = self.last;
        counter - self.slept + (nap - (counter - from).max(0)).max(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_the_pc_slept_is_not_there() {
        const HOUR: i64 = 3600 * SECOND;
        let mut a = Awake::NEW;
        a.look(100 * SECOND, 7 * SECOND);
        assert_eq!(a.at(100 * SECOND), 100 * SECOND);
        // The two never count quite alike.
        a.look(101 * SECOND + 9_000, 8 * SECOND);
        assert_eq!(a.at(101 * SECOND), 101 * SECOND);
        // Half a second of work, eight hours of sleep, a tenth of work.
        let woke = 101 * SECOND + 9_000 + 8 * HOUR + 6_000_000;
        a.look(woke, 8 * SECOND + 6_000_000);
        assert_eq!(a.at(woke), 101 * SECOND + 9_000 + 6_000_000);
        // What came before it is where it was, in its order.
        assert_eq!(a.at(100 * SECOND), 100 * SECOND);
        let mut before = i64::MIN;
        for t in [99, 100, 101, 102, 5_000, 28_000, 28_902].map(|s| s * SECOND) {
            assert!(a.at(t) >= before, "{t}");
            before = a.at(t);
        }
        // A second one.
        a.look(woke + HOUR + SECOND, 9 * SECOND + 6_000_000);
        let now = woke + HOUR + SECOND;
        assert_eq!(a.at(now), 102 * SECOND + 9_000 + 6_000_000);
        assert_eq!(a.at(woke), 101 * SECOND + 9_000 + 6_000_000);
    }

    #[test]
    fn time_goes_faster_or_slower_without_a_jump() {
        let mut c = Course::STRAIGHT;
        assert_eq!(c.at(5 * SECOND), 5 * SECOND);
        c.bend(10 * SECOND, 100e-6);
        assert_eq!(c.at(10 * SECOND), 10 * SECOND);
        assert_eq!(c.at(20 * SECOND), 20 * SECOND + 10_000);
        c.bend(20 * SECOND, -50e-6);
        assert_eq!(c.at(20 * SECOND), 20 * SECOND + 10_000);
        assert_eq!(c.at(40 * SECOND), 40 * SECOND);
    }
    use proptest::prelude::*;

    /// Runs pictures drawn every `every` (100 ns, moved by `off` and by the
    /// jitter given) through a 60 fps video; the places they took.
    fn run(count: i64, every: f64, off: f64, jitter: impl Fn(i64) -> f64) -> Vec<i64> {
        let mut p = Pace::new(60, 0);
        let mut places = Vec::new();
        for i in 0..count {
            let at = (i as f64 * every + off + jitter(i)) as i64;
            if let Some(n) = p.place(at) {
                p.take(n);
                places.push(n);
            }
        }
        places
    }

    const SIXTIETH: f64 = SECOND as f64 / 60.0;

    #[test]
    fn places_do_not_drift() {
        let p = Pace::new(60, 500);
        assert_eq!(p.time(60), 500 + SECOND);
        // An hour on, to the unit.
        assert_eq!(p.time(60 * 3600), 500 + 3600 * SECOND);
        let p = Pace::new(144, 0);
        assert_eq!(p.time(144 * 3600), 3600 * SECOND);
    }

    #[test]
    fn a_game_at_the_video_s_rate_gives_every_frame_once_wherever_it_starts() {
        // A millisecond of unevenness either way, and the worst places to
        // start: half way between two places among them.
        for off in 0..20 {
            let off = f64::from(off) / 20.0 * SIXTIETH;
            let places = run(3600, SIXTIETH, off, |i| {
                if i % 2 == 0 {
                    -10_000.0
                } else {
                    10_000.0
                }
            });
            assert_eq!(places.len(), 3600, "started {off} in");
            assert!(places.windows(2).all(|w| w[1] == w[0] + 1), "{off}");
        }
    }

    #[test]
    fn a_game_a_little_off_the_rate_misses_or_repeats_one_now_and_then_only() {
        // 59.94 a second: in a minute, 3.6 places have no picture.
        let places = run(3596, SECOND as f64 / 59.94, 0.0, |i| {
            if i % 2 == 0 {
                -10_000.0
            } else {
                10_000.0
            }
        });
        let gaps = places.windows(2).filter(|w| w[1] != w[0] + 1).count();
        assert_eq!(places.len(), 3596);
        assert!((2..=5).contains(&gaps), "{gaps}");
    }

    #[test]
    fn a_faster_game_fills_every_place_and_a_slower_one_keeps_its_time() {
        let places = run(720, SECOND as f64 / 72.0, 0.0, |_| 0.0);
        assert!(places.windows(2).all(|w| w[1] == w[0] + 1));
        assert!((598..=602).contains(&places.len()), "{}", places.len());
        // 30 a second: every other place, evenly.
        let places = run(300, SECOND as f64 / 30.0, 0.0, |_| 0.0);
        assert_eq!(places.len(), 300);
        assert!(places.windows(2).all(|w| w[1] == w[0] + 2));
    }

    #[test]
    fn after_a_still_screen_the_next_picture_goes_where_its_time_is() {
        let mut p = Pace::new(60, 0);
        let n = p.place(0).unwrap();
        p.take(n);
        let n = p.place(10 * SECOND).unwrap();
        assert_eq!(p.take(n), 10 * SECOND);
        assert_eq!(p.last(), Some(10 * SECOND));
        assert_eq!(p.next(), p.time(601));
    }

    /// How long Windows leaves between two pictures of something drawn every
    /// `every`: up to the first after the least time.
    fn given(every: f64, least: i64) -> f64 {
        (least as f64 / every).ceil().max(1.0) * every
    }

    #[test]
    fn windows_copies_no_more_than_needed_and_never_less() {
        let rate =
            |hz: f64, fps: u32| SECOND as f64 / given(SECOND as f64 / hz, least_between(fps));
        let near = |a: f64, b: f64| (a - b).abs() < 0.1;
        // As often as the video needs it, on screens of these rates.
        assert!(near(rate(60.0, 60), 60.0));
        assert!(near(rate(60.0, 30), 30.0));
        assert!(near(rate(120.0, 60), 60.0));
        assert!(near(rate(144.0, 60), 72.0));
        assert!(near(rate(165.0, 60), 82.5));
        assert!(near(rate(240.0, 60), 80.0));
        // A game slower than the video: every picture of it.
        assert!(near(rate(45.0, 60), 45.0));
        assert!(near(rate(90.0, 60), 90.0));
    }

    proptest! {
        #[test]
        fn a_game_of_any_rate_has_a_picture_for_every_frame(
            fps in 15u32..=144, hz in 20.0f64..1000.0,
        ) {
            let every = SECOND as f64 / hz;
            let gap = given(every, least_between(fps));
            let frame = SECOND as f64 / f64::from(fps);
            // Its own rate, or the video's (to the hundredth).
            prop_assert!(gap <= every.max(frame * 1.021), "{gap}");
        }

        #[test]
        fn places_only_go_up_and_a_picture_is_never_far_from_its_time(
            fps in 15u32..=240,
            steps in proptest::collection::vec(0i64..500_000, 1..300),
        ) {
            let mut p = Pace::new(fps, 1_000);
            let mut at = 1_000;
            let mut last = -1;
            for s in steps {
                at += s;
                if let Some(n) = p.place(at) {
                    prop_assert!(n > last);
                    last = n;
                    let t = p.take(n);
                    let frame = SECOND / i64::from(fps);
                    prop_assert!((t - at).abs() <= frame, "{t} for {at}");
                }
            }
        }
    }
}
