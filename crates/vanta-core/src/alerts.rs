//! Alerts (`07` P6): the readings VANTA watches, when one has gone past
//! its warning or critical level, when VANTA keeps quiet about it, and the
//! alerts given so far.
//!
//! The app reads the sensors and shows the toasts; this module decides.
//! A kind alerts while it is on (`Settings::alert_kinds`) and its reading
//! is at or over a level (`Settings::thresholds`, the overlay's colours'
//! levels too), the worse level first; the same kind and level again only
//! after `Settings::alert_cooldown_secs` (0.1.0's rule). Quiet rules: a
//! game, VANTA recording a video, any program filling the screen, set
//! hours; critical alerts still show unless `quiet_but_critical` is off.
//! The last [`KEPT`] alerts are kept in `alerts.json` beside the settings,
//! the newest first, each with why it was kept quiet if it was.

use crate::settings::{ComponentThresholds, Settings};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A reading VANTA can alert about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    CpuTemp,
    GpuTemp,
    CpuLoad,
    GpuLoad,
    Memory,
}

/// What a reading is counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Degrees Celsius.
    Degrees,
    Percent,
}

/// The kinds on when nothing says otherwise: the temperatures, which
/// 0.1.0 alerted for (its loads only coloured the overlay).
pub const ON_BY_DEFAULT: [Kind; 2] = [Kind::CpuTemp, Kind::GpuTemp];

impl Kind {
    /// In the order the page lists them.
    pub const ALL: [Kind; 5] = [
        Kind::CpuTemp,
        Kind::GpuTemp,
        Kind::CpuLoad,
        Kind::GpuLoad,
        Kind::Memory,
    ];

    /// Its key in `Settings::thresholds` and `Settings::alert_kinds`.
    pub fn key(self) -> &'static str {
        match self {
            Kind::CpuTemp => "cpu",
            Kind::GpuTemp => "gpu",
            Kind::CpuLoad => "cpu_load",
            Kind::GpuLoad => "gpu_load",
            Kind::Memory => "ram_load",
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }

    pub fn unit(self) -> Unit {
        match self {
            Kind::CpuTemp | Kind::GpuTemp => Unit::Degrees,
            _ => Unit::Percent,
        }
    }

    /// Where its levels can be set: a temperature from 40 to 110 °C, a
    /// share from 10 to 100 %.
    pub fn span(self) -> (u8, u8) {
        match self.unit() {
            Unit::Degrees => (40, 110),
            Unit::Percent => (10, 100),
        }
    }

    /// Its levels as the settings have them, else as VANTA came.
    pub fn levels(self, s: &Settings) -> ComponentThresholds {
        s.thresholds
            .get(self.key())
            .cloned()
            .or_else(|| crate::settings::default_thresholds().remove(self.key()))
            .unwrap_or_default()
    }

    /// Whether it alerts with `s`.
    pub fn on(self, s: &Settings) -> bool {
        s.alert_kinds.iter().any(|k| k == self.key())
    }
}

/// Turns `kind`'s alerts on or off in `s`.
pub fn set_on(s: &mut Settings, kind: Kind, on: bool) {
    s.alert_kinds.retain(|k| k != kind.key());
    if on {
        s.alert_kinds.push(kind.key().to_owned());
    }
}

/// Gives `kind` the levels `warn` and `crit` in `s`.
pub fn set_levels(s: &mut Settings, kind: Kind, warn: u8, crit: u8) {
    s.thresholds.insert(
        kind.key().to_owned(),
        ComponentThresholds {
            warn: Some(warn),
            crit: Some(crit),
        },
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Warning,
    Critical,
}

/// One reading of each kind, when this machine gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub cpu_temp: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub cpu_load: Option<f64>,
    pub gpu_load: Option<f64>,
    pub memory: Option<f64>,
}

impl Seen {
    pub fn get(&self, kind: Kind) -> Option<f64> {
        match kind {
            Kind::CpuTemp => self.cpu_temp,
            Kind::GpuTemp => self.gpu_temp,
            Kind::CpuLoad => self.cpu_load,
            Kind::GpuLoad => self.gpu_load,
            Kind::Memory => self.memory,
        }
    }
}

/// A reading at or over one of its levels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Breach {
    pub kind: Kind,
    pub level: Level,
    pub value: f64,
    /// The level it reached.
    pub limit: u8,
}

/// The levels `seen` has reached, of the kinds on in `s`: the worse one
/// for each kind.
pub fn breaches(seen: &Seen, s: &Settings) -> Vec<Breach> {
    Kind::ALL
        .into_iter()
        .filter(|k| k.on(s))
        .filter_map(|kind| {
            let value = seen.get(kind)?;
            let levels = kind.levels(s);
            [
                (Level::Critical, levels.crit),
                (Level::Warning, levels.warn),
            ]
            .into_iter()
            .find_map(|(level, limit)| {
                let limit = limit?;
                (value >= f64::from(limit)).then_some(Breach {
                    kind,
                    level,
                    value,
                    limit,
                })
            })
        })
        .collect()
}

/// When each kind last alerted at each level: the same again only after
/// the time between repeats.
#[derive(Debug, Default)]
pub struct Repeats {
    last: HashMap<(Kind, Level), Instant>,
}

impl Repeats {
    /// Whether `b` alerts at `now`, given `every` between repeats; it is
    /// counted when it does.
    pub fn due(&mut self, b: &Breach, now: Instant, every: Duration) -> bool {
        let key = (b.kind, b.level);
        let due = self
            .last
            .get(&key)
            .is_none_or(|t| now.saturating_duration_since(*t) >= every);
        if due {
            self.last.insert(key, now);
        }
        due
    }
}

/// The time between repeats `s` asks for: a minute at least.
pub fn every(s: &Settings) -> Duration {
    Duration::from_secs(s.alert_cooldown_secs.max(60))
}

/// What goes on now, for the quiet rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    /// A game plays in front.
    pub game: bool,
    /// VANTA records a video.
    pub recording: bool,
    /// A program fills the screen.
    pub fullscreen: bool,
    /// Minutes into the day, local time.
    pub minute: u16,
}

/// Why an alert was kept quiet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    Game,
    Recording,
    Fullscreen,
    Hours,
}

/// Whether `minute` (into the day) is from `from` up to `to`, across
/// midnight when `to` comes first; the whole day when they are the same.
pub fn in_hours(from: u16, to: u16, minute: u16) -> bool {
    match from.cmp(&to) {
        std::cmp::Ordering::Less => (from..to).contains(&minute),
        std::cmp::Ordering::Greater => minute >= from || minute < to,
        std::cmp::Ordering::Equal => true,
    }
}

/// Why VANTA keeps quiet now about an alert at `level`, if it does.
pub fn quiet(s: &Settings, now: &Now, level: Level) -> Option<Why> {
    if level == Level::Critical && s.quiet_but_critical {
        return None;
    }
    if now.game && s.quiet_in_games {
        Some(Why::Game)
    } else if now.recording && s.quiet_while_recording {
        Some(Why::Recording)
    } else if now.fullscreen && s.quiet_fullscreen {
        Some(Why::Fullscreen)
    } else if s.quiet_hours && in_hours(s.quiet_from, s.quiet_to, now.minute) {
        Some(Why::Hours)
    } else {
        None
    }
}

/// An alert given: what, when, and whether it showed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Given {
    /// Seconds since 1970 (UTC).
    pub at: i64,
    /// Its kind's key.
    pub kind: String,
    pub level: Level,
    pub value: f64,
    pub limit: u8,
    /// Why it did not show, if it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Why>,
}

impl Given {
    pub fn new(b: &Breach, at: i64, quiet: Option<Why>) -> Self {
        Self {
            at,
            kind: b.kind.key().to_owned(),
            level: b.level,
            value: b.value,
            limit: b.limit,
            quiet,
        }
    }
}

/// How many alerts the history keeps.
pub const KEPT: usize = 20;

pub fn history_path(dir: &Path) -> PathBuf {
    dir.join("alerts.json")
}

/// The alerts given, the newest first; none when there is no file or it
/// cannot be read.
pub fn history(dir: &Path) -> Vec<Given> {
    std::fs::read_to_string(history_path(dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Puts `given` first in the history, which keeps [`KEPT`].
pub fn remember(dir: &Path, given: Given) -> Result<(), String> {
    let mut all = history(dir);
    all.insert(0, given);
    all.truncate(KEPT);
    let raw = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    crate::settings::atomic_write(&history_path(dir), &raw)
}

/// Empties the history.
pub fn forget(dir: &Path) -> Result<(), String> {
    match std::fs::remove_file(history_path(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(cpu: f64) -> Seen {
        Seen {
            cpu_temp: Some(cpu),
            cpu_load: Some(10.0),
            memory: Some(40.0),
            ..Seen::default()
        }
    }

    #[test]
    fn a_kind_alerts_at_its_worse_level_only_while_it_is_on() {
        let mut s = Settings::default();
        set_levels(&mut s, Kind::CpuTemp, 80, 90);
        assert!(breaches(&seen(79.9), &s).is_empty());
        let warn = breaches(&seen(80.0), &s);
        assert_eq!(warn.len(), 1);
        assert_eq!((warn[0].level, warn[0].limit), (Level::Warning, 80));
        let crit = breaches(&seen(95.0), &s);
        assert_eq!((crit[0].level, crit[0].limit), (Level::Critical, 90));
        // Off, it says nothing; loads are off until turned on.
        set_on(&mut s, Kind::CpuTemp, false);
        assert!(breaches(&seen(95.0), &s).is_empty());
        set_levels(&mut s, Kind::Memory, 30, 95);
        assert!(breaches(&seen(20.0), &s).is_empty());
        set_on(&mut s, Kind::Memory, true);
        assert_eq!(breaches(&seen(20.0), &s)[0].kind, Kind::Memory);
        // A reading this machine does not give never alerts.
        set_on(&mut s, Kind::GpuTemp, true);
        assert!(breaches(&seen(20.0), &s)
            .iter()
            .all(|b| b.kind != Kind::GpuTemp));
    }

    #[test]
    fn every_kind_alerts_on_its_own_reading() {
        for kind in Kind::ALL {
            let mut s = Settings::default();
            for k in Kind::ALL {
                set_on(&mut s, k, false);
            }
            set_levels(&mut s, kind, 70, 90);
            let high = Seen {
                cpu_temp: Some(75.0),
                gpu_temp: Some(75.0),
                cpu_load: Some(75.0),
                gpu_load: Some(75.0),
                memory: Some(75.0),
            };
            assert!(breaches(&high, &s).is_empty(), "{kind:?} is off");
            set_on(&mut s, kind, true);
            let one = breaches(&high, &s);
            assert_eq!(one.len(), 1, "{kind:?}");
            assert_eq!((one[0].kind, one[0].level), (kind, Level::Warning));
            // Its own reading, not another's.
            let mut without = high;
            *match kind {
                Kind::CpuTemp => &mut without.cpu_temp,
                Kind::GpuTemp => &mut without.gpu_temp,
                Kind::CpuLoad => &mut without.cpu_load,
                Kind::GpuLoad => &mut without.gpu_load,
                Kind::Memory => &mut without.memory,
            } = Some(20.0);
            assert!(breaches(&without, &s).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn the_same_alert_comes_again_only_after_its_time() {
        let s = Settings::default();
        let mut r = Repeats::default();
        let t = Instant::now();
        let b = Breach {
            kind: Kind::CpuTemp,
            level: Level::Warning,
            value: 85.0,
            limit: 80,
        };
        let every = every(&s);
        assert_eq!(every, Duration::from_secs(60));
        assert!(r.due(&b, t, every));
        assert!(!r.due(&b, t + Duration::from_secs(30), every));
        // Critical is another alert.
        let crit = Breach {
            level: Level::Critical,
            ..b
        };
        assert!(r.due(&crit, t + Duration::from_secs(30), every));
        assert!(r.due(&b, t + Duration::from_secs(60), every));
    }

    #[test]
    fn quiet_rules_keep_alerts_back_but_critical_ones() {
        let mut s = Settings::default();
        let calm = Now {
            minute: 12 * 60,
            ..Now::default()
        };
        assert_eq!(quiet(&s, &calm, Level::Warning), None);
        let game = Now { game: true, ..calm };
        assert_eq!(quiet(&s, &game, Level::Warning), Some(Why::Game));
        assert_eq!(quiet(&s, &game, Level::Critical), None);
        s.quiet_in_games = false;
        assert_eq!(quiet(&s, &game, Level::Warning), None);
        let video = Now {
            fullscreen: true,
            ..calm
        };
        assert_eq!(quiet(&s, &video, Level::Warning), Some(Why::Fullscreen));
        s.quiet_fullscreen = false;
        assert_eq!(quiet(&s, &video, Level::Warning), None);
        let recording = Now {
            recording: true,
            ..calm
        };
        assert_eq!(quiet(&s, &recording, Level::Warning), Some(Why::Recording));
        s.quiet_while_recording = false;
        assert_eq!(quiet(&s, &recording, Level::Warning), None);
        // Hours, across midnight.
        s.quiet_hours = true;
        let night = Now {
            minute: 23 * 60,
            ..calm
        };
        assert_eq!(quiet(&s, &night, Level::Warning), Some(Why::Hours));
        assert_eq!(quiet(&s, &calm, Level::Warning), None);
        s.quiet_but_critical = false;
        assert_eq!(quiet(&s, &night, Level::Critical), Some(Why::Hours));
    }

    #[test]
    fn hours_run_from_their_start_to_their_end() {
        assert!(in_hours(22 * 60, 7 * 60, 22 * 60));
        assert!(in_hours(22 * 60, 7 * 60, 3 * 60));
        assert!(!in_hours(22 * 60, 7 * 60, 7 * 60));
        assert!(in_hours(9 * 60, 17 * 60, 12 * 60));
        assert!(!in_hours(9 * 60, 17 * 60, 17 * 60));
        // From eight to eight is all day, as a clock has it: on, they were
        // never quiet.
        assert!(in_hours(8 * 60, 8 * 60, 8 * 60));
        assert!(in_hours(8 * 60, 8 * 60, 7 * 60));
    }

    #[test]
    fn the_history_keeps_the_newest_first_and_forgets() {
        let dir = tempfile::tempdir().unwrap();
        assert!(history(dir.path()).is_empty());
        let b = Breach {
            kind: Kind::GpuTemp,
            level: Level::Critical,
            value: 97.0,
            limit: 90,
        };
        for at in 0..(KEPT as i64 + 3) {
            let quiet = (at % 2 == 0).then_some(Why::Game);
            remember(dir.path(), Given::new(&b, at, quiet)).unwrap();
        }
        let all = history(dir.path());
        assert_eq!(all.len(), KEPT);
        assert_eq!(all[0].at, KEPT as i64 + 2);
        assert_eq!(all[0].quiet, Some(Why::Game));
        assert_eq!(all[1].quiet, None);
        assert_eq!(all[0].kind, "gpu");
        forget(dir.path()).unwrap();
        assert!(history(dir.path()).is_empty());
        forget(dir.path()).unwrap();
    }

    #[test]
    fn levels_for_readings_vanta_has_no_source_for_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Settings::default();
        for key in ["ram", "disk"] {
            s.thresholds
                .insert(key.to_owned(), ComponentThresholds::default());
        }
        crate::settings::persist_settings(dir.path(), &s).unwrap();
        let read = crate::settings::load_settings(dir.path());
        assert!(!read.thresholds.contains_key("ram"));
        assert!(!read.thresholds.contains_key("disk"));
        assert!(read.thresholds.contains_key("cpu"));
        // Every kind the page shows has its levels.
        for kind in Kind::ALL {
            let l = kind.levels(&Settings::default());
            assert!(l.warn.is_some() && l.crit.is_some(), "{kind:?}");
        }
    }

    #[test]
    fn the_temperatures_alert_by_default() {
        let s = Settings::default();
        let on: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.on(&s)).collect();
        assert_eq!(on, ON_BY_DEFAULT);
        // Settings saved before these options read them as VANTA came.
        let mut saved = serde_json::to_value(&s).unwrap();
        let fields = saved.as_object_mut().unwrap();
        for key in [
            "alertKinds",
            "quietFullscreen",
            "quietHours",
            "quietFrom",
            "quietTo",
        ] {
            assert!(fields.remove(key).is_some(), "{key}");
        }
        let old: Settings = serde_json::from_value(saved).unwrap();
        assert_eq!(old.alert_kinds, s.alert_kinds);
        assert!(old.quiet_fullscreen && !old.quiet_hours);
        assert_eq!((old.quiet_from, old.quiet_to), (22 * 60, 7 * 60));
    }
}
