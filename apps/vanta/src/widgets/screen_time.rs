//! Screen time: how long each program was in front today. Windows says when
//! another window comes to the front, and the time since the last look goes
//! to the program that was in front; it looks once a minute besides, for
//! the time with no keyboard or mouse use, which is left out, is known only
//! as it passes. Off, nothing is counted and nothing is kept.
//!
//! Kept on this PC only, a week of days, in `screen-time.json`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// After this long with no keyboard or mouse use, time stops counting.
pub const AWAY_AFTER: Duration = Duration::from_secs(180);
/// How many days are kept.
pub const DAYS: usize = 7;

/// One day's seconds per program (file name, lower case).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// "2026-12-07".
    pub date: String,
    pub apps: BTreeMap<String, u64>,
}

impl Day {
    pub fn total(&self) -> u64 {
        self.apps.values().sum()
    }

    /// The programs, most used first.
    pub fn most_used(&self) -> Vec<(&str, u64)> {
        let mut list: Vec<(&str, u64)> = self.apps.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        list
    }
}

/// The count as it stands.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    /// Oldest first; the last is today.
    pub days: Vec<Day>,
    /// The program in front, and since when.
    front: Option<(String, Instant)>,
}

/// How much of `passed` counts when the keyboard and mouse have been still
/// for `idle`: all of it while the user is there; once they have been away
/// longer than [`AWAY_AFTER`], only what came before they left.
pub fn counted(passed: Duration, idle: Duration) -> Duration {
    if idle < AWAY_AFTER {
        passed
    } else {
        passed.saturating_sub(idle)
    }
}

impl Tally {
    pub fn from_days(mut days: Vec<Day>) -> Self {
        days.retain(|d| d.date.len() == 10);
        days.sort_by(|a, b| a.date.cmp(&b.date));
        let extra = days.len().saturating_sub(DAYS);
        days.drain(..extra);
        Self { days, front: None }
    }

    pub fn today(&self, date: &str) -> Day {
        self.days
            .iter()
            .find(|d| d.date == date)
            .cloned()
            .unwrap_or_else(|| Day {
                date: date.to_owned(),
                ..Day::default()
            })
    }

    /// The window in front changed (or is asked about again): what passed
    /// since the last time goes to the program that was in front, on
    /// `date`; `exe` is in front from `now` (empty: nothing to count).
    pub fn switch(&mut self, exe: &str, now: Instant, idle: Duration, date: &str) {
        if let Some((was, since)) = self.front.take() {
            let passed = counted(now.saturating_duration_since(since), idle);
            // To the nearest second: it is asked often.
            let seconds = passed.as_secs_f64().round() as u64;
            if seconds > 0 && date.len() == 10 {
                if self.days.last().is_none_or(|d| d.date != date) {
                    self.days.push(Day {
                        date: date.to_owned(),
                        ..Day::default()
                    });
                    let extra = self.days.len().saturating_sub(DAYS);
                    self.days.drain(..extra);
                }
                if let Some(day) = self.days.last_mut() {
                    *day.apps.entry(was).or_default() += seconds;
                }
            }
        }
        if !exe.is_empty() {
            self.front = Some((exe.to_owned(), now));
        }
    }

    /// Stops counting (the option was turned off, or VANTA is closing).
    pub fn stop(&mut self) {
        self.front = None;
    }
}

/// Seconds as "2 h 05 min" or "12 min" numbers: (hours, minutes).
pub fn hours_minutes(seconds: u64) -> (u64, u64) {
    (seconds / 3600, seconds / 60 % 60)
}

/// A program's file name as a title: "chrome.exe" → "Chrome".
pub fn title(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = "2026-12-07";

    #[test]
    fn time_goes_to_the_program_that_was_in_front() {
        let t0 = Instant::now();
        let mut t = Tally::default();
        t.switch("chrome.exe", t0, Duration::ZERO, D);
        t.switch("code.exe", t0 + Duration::from_secs(60), Duration::ZERO, D);
        t.switch(
            "chrome.exe",
            t0 + Duration::from_secs(90),
            Duration::ZERO,
            D,
        );
        t.switch("", t0 + Duration::from_secs(100), Duration::ZERO, D);
        // Nothing in front: nothing counted until something is.
        t.switch("code.exe", t0 + Duration::from_secs(500), Duration::ZERO, D);
        let day = t.today(D);
        assert_eq!(day.apps["chrome.exe"], 70);
        assert_eq!(day.apps["code.exe"], 30);
        assert_eq!(day.total(), 100);
        assert_eq!(day.most_used()[0].0, "chrome.exe");
    }

    #[test]
    fn time_away_is_left_out() {
        assert_eq!(
            counted(Duration::from_secs(600), Duration::from_secs(10)),
            Duration::from_secs(600)
        );
        // Away for 400 of the last 600 seconds: 200 count.
        assert_eq!(
            counted(Duration::from_secs(600), Duration::from_secs(400)),
            Duration::from_secs(200)
        );
        // Away longer than the stretch itself: none of it.
        assert_eq!(
            counted(Duration::from_secs(600), Duration::from_secs(9000)),
            Duration::ZERO
        );
    }

    /// The PC left on over night with a window in front: looked at once a
    /// minute, only the minutes before "away" count, whatever is done in
    /// the morning.
    #[test]
    fn a_night_away_in_the_middle_is_left_out() {
        let t0 = Instant::now();
        let mut t = Tally::default();
        let minute = |n: u64| t0 + Duration::from_secs(60 * n);
        t.switch("chrome.exe", t0, Duration::ZERO, D);
        for n in 1..=600 {
            t.switch("chrome.exe", minute(n), Duration::from_secs(60 * n), D);
        }
        for n in 601..=605 {
            t.switch("chrome.exe", minute(n), Duration::ZERO, D);
        }
        assert_eq!(t.today(D).apps["chrome.exe"], 2 * 60 + 5 * 60);
    }

    #[test]
    fn a_week_is_kept_and_a_new_day_starts_clean() {
        let t0 = Instant::now();
        let mut t = Tally::default();
        for day in 1..=9 {
            let date = format!("2026-12-{day:02}");
            let at = t0 + Duration::from_secs(day * 100);
            t.switch("a.exe", at, Duration::ZERO, &date);
            t.switch("a.exe", at + Duration::from_secs(10), Duration::ZERO, &date);
            t.stop();
        }
        assert_eq!(t.days.len(), DAYS);
        assert_eq!(t.days[0].date, "2026-12-03");
        assert_eq!(t.today("2026-12-09").total(), 10);
        assert_eq!(t.today("2026-12-10").total(), 0);
        // Read back from a file: sorted, trimmed, odd dates dropped.
        let mut days = t.days.clone();
        days.reverse();
        days.push(Day {
            date: "x".into(),
            ..Day::default()
        });
        assert_eq!(Tally::from_days(days).days, t.days);
    }

    #[test]
    fn names_and_lengths_read_well() {
        assert_eq!(title("chrome.exe"), "Chrome");
        assert_eq!(title(""), "");
        assert_eq!(hours_minutes(7500), (2, 5));
    }
}
