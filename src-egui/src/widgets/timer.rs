//! The focus timer (work, then a short break, a long one after four) and
//! the stopwatch. Both only remember when they were started: nothing ticks
//! while the panel is closed, and what they show is worked out from the
//! clock when it is looked at.

use std::time::{Duration, Instant};

/// What part of a focus round is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Work,
    Break,
    LongBreak,
}

impl Part {
    pub fn name(self) -> &'static str {
        match self {
            Part::Work => "Focus",
            Part::Break => "Break",
            Part::LongBreak => "Long break",
        }
    }
}

/// How long each part lasts, in minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lengths {
    pub work: u32,
    pub rest: u32,
    pub long_rest: u32,
}

impl Default for Lengths {
    fn default() -> Self {
        Self {
            work: 25,
            rest: 5,
            long_rest: 15,
        }
    }
}

impl Lengths {
    fn of(self, part: Part) -> Duration {
        let minutes = match part {
            Part::Work => self.work,
            Part::Break => self.rest,
            Part::LongBreak => self.long_rest,
        };
        Duration::from_secs(u64::from(minutes.clamp(1, 180)) * 60)
    }
}

/// The focus timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    pub part: Part,
    /// Work parts finished since the last long break.
    pub done: u32,
    /// Running since then, with this much already behind it.
    started: Option<Instant>,
    behind: Duration,
}

impl Default for Focus {
    fn default() -> Self {
        Self {
            part: Part::Work,
            done: 0,
            started: None,
            behind: Duration::ZERO,
        }
    }
}

impl Focus {
    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    fn spent(&self, now: Instant) -> Duration {
        self.behind
            + self
                .started
                .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
    }

    /// What is left of the part.
    pub fn left(&self, lengths: Lengths, now: Instant) -> Duration {
        lengths.of(self.part).saturating_sub(self.spent(now))
    }

    /// How much of the part is behind, 0–1.
    pub fn progress(&self, lengths: Lengths, now: Instant) -> f32 {
        let whole = lengths.of(self.part).as_secs_f32();
        (self.spent(now).as_secs_f32() / whole).clamp(0.0, 1.0)
    }

    pub fn start(&mut self, now: Instant) {
        if self.started.is_none() {
            self.started = Some(now);
        }
    }

    pub fn pause(&mut self, now: Instant) {
        self.behind = self.spent(now);
        self.started = None;
    }

    /// Back to the start of the part, stopped.
    pub fn reset(&mut self) {
        self.started = None;
        self.behind = Duration::ZERO;
    }

    /// Moves on when the part is over; returns the part that just ended.
    /// The next part waits to be started.
    pub fn step(&mut self, lengths: Lengths, now: Instant) -> Option<Part> {
        if !self.running() || !self.left(lengths, now).is_zero() {
            return None;
        }
        let ended = self.part;
        self.skip();
        Some(ended)
    }

    /// On to the next part, stopped.
    pub fn skip(&mut self) {
        self.part = match self.part {
            Part::Work => {
                self.done += 1;
                if self.done.is_multiple_of(4) {
                    Part::LongBreak
                } else {
                    Part::Break
                }
            }
            Part::Break | Part::LongBreak => Part::Work,
        };
        self.reset();
    }
}

/// The stopwatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stopwatch {
    started: Option<Instant>,
    behind: Duration,
}

impl Stopwatch {
    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    pub fn shown(&self, now: Instant) -> Duration {
        self.behind
            + self
                .started
                .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
    }

    pub fn toggle(&mut self, now: Instant) {
        match self.started.take() {
            Some(since) => self.behind += now.saturating_duration_since(since),
            None => self.started = Some(now),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// A length of time as a timer shows it: "24:59", or "1:02:03" past an hour.
pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_goes_work_break_and_a_long_break_after_four() {
        let l = Lengths::default();
        let t0 = Instant::now();
        let mut f = Focus::default();
        assert_eq!(f.left(l, t0), Duration::from_secs(25 * 60));
        f.start(t0);
        assert_eq!(f.step(l, t0 + Duration::from_secs(60)), None);
        assert_eq!(
            f.step(l, t0 + Duration::from_secs(25 * 60)),
            Some(Part::Work)
        );
        assert_eq!((f.part, f.running()), (Part::Break, false));
        let mut parts = Vec::new();
        for _ in 0..7 {
            f.skip();
            parts.push(f.part);
        }
        assert_eq!(
            parts,
            [
                Part::Work,
                Part::Break,
                Part::Work,
                Part::Break,
                Part::Work,
                Part::LongBreak,
                Part::Work
            ]
        );
    }

    #[test]
    fn a_pause_keeps_what_is_behind() {
        let l = Lengths::default();
        let t0 = Instant::now();
        let mut f = Focus::default();
        f.start(t0);
        f.pause(t0 + Duration::from_secs(100));
        // Time passing while paused changes nothing.
        let later = t0 + Duration::from_secs(5000);
        assert_eq!(f.left(l, later), Duration::from_secs(25 * 60 - 100));
        f.start(later);
        assert_eq!(
            f.left(l, later + Duration::from_secs(50)),
            Duration::from_secs(25 * 60 - 150)
        );
        f.reset();
        assert_eq!(f.progress(l, later), 0.0);
    }

    #[test]
    fn the_stopwatch_stops_and_goes_on() {
        let t0 = Instant::now();
        let mut s = Stopwatch::default();
        s.toggle(t0);
        assert_eq!(s.shown(t0 + Duration::from_secs(5)), Duration::from_secs(5));
        s.toggle(t0 + Duration::from_secs(5));
        assert_eq!(
            s.shown(t0 + Duration::from_secs(60)),
            Duration::from_secs(5)
        );
        s.toggle(t0 + Duration::from_secs(60));
        assert_eq!(
            s.shown(t0 + Duration::from_secs(62)),
            Duration::from_secs(7)
        );
        s.reset();
        assert_eq!(s.shown(t0 + Duration::from_secs(99)), Duration::ZERO);
    }

    #[test]
    fn lengths_read_as_a_timer_shows_them() {
        assert_eq!(clock(Duration::from_secs(1499)), "24:59");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(clock(Duration::ZERO), "0:00");
    }
}
