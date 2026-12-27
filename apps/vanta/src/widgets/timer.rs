//! The stopwatch, and how a timer's length reads. It only remembers when it
//! was started: nothing ticks while the panel is closed, and what it shows
//! is worked out from the clock when it is looked at.

use std::time::{Duration, Instant};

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
