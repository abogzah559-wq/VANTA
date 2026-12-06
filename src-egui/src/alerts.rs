//! Threshold-breach alert detection — pure comparison logic, no I/O.
//!
//! [`pending_alerts`] only decides whether a component's current reading has
//! crossed its configured warn/crit threshold. It does not consult
//! `notify_on_warn`/`notify_on_crit`, does not track per-alert cooldowns, and
//! never sends a notification — all of that is the caller's job (`main.rs`),
//! kept separate so the comparison logic itself stays trivially unit-testable.

use crate::poll::PollStats;
use std::sync::atomic::{AtomicBool, Ordering};
use tzt_core::settings::Settings;

/// The master switch (Settings → Notifications, and the tray menu): off,
/// nothing VANTA would notify of is shown — Windows notifications and the
/// on-screen notices alike.
static ALL_ON: AtomicBool = AtomicBool::new(true);

/// Sets the master switch, from the settings.
pub fn set_all(on: bool) {
    ALL_ON.store(on, Ordering::Relaxed);
}

/// True while VANTA may show notifications at all.
pub fn all_on() -> bool {
    ALL_ON.load(Ordering::Relaxed)
}

/// Do not disturb by itself: the three choices on the Alerts page, and
/// whether VANTA is recording a video now.
static QUIET_GAMES: AtomicBool = AtomicBool::new(true);
static QUIET_RECORDING: AtomicBool = AtomicBool::new(true);
static QUIET_BUT_CRITICAL: AtomicBool = AtomicBool::new(true);
static RECORDING: AtomicBool = AtomicBool::new(false);

/// Sets the do-not-disturb choices, from the settings.
pub fn set_quiet(in_games: bool, while_recording: bool, but_critical: bool) {
    QUIET_GAMES.store(in_games, Ordering::Relaxed);
    QUIET_RECORDING.store(while_recording, Ordering::Relaxed);
    QUIET_BUT_CRITICAL.store(but_critical, Ordering::Relaxed);
}

/// Told by the capture when a video recording starts and ends.
pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
}

/// True while a recording is on and VANTA keeps quiet for it.
pub fn quiet_for_recording() -> bool {
    RECORDING.load(Ordering::Relaxed) && QUIET_RECORDING.load(Ordering::Relaxed)
}

/// What becomes of something VANTA has to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Say {
    /// VANTA's card, as always.
    Card,
    /// The notice drawn over games: a card would not be seen there.
    OverGame,
    /// Nothing on the screen: it waits in Windows' notification centre.
    Wait,
}

/// What is going on, for [`say`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// A game (or a presentation) fills the screen.
    pub game: bool,
    pub recording: bool,
    pub quiet_games: bool,
    pub quiet_recording: bool,
    pub but_critical: bool,
}

/// Decides where something goes. `critical`: a critical alert.
pub fn say(now: Now, critical: bool) -> Say {
    let quiet = (now.game && now.quiet_games) || (now.recording && now.quiet_recording);
    if quiet && !(critical && now.but_critical) {
        return Say::Wait;
    }
    // Over a game a card is not seen (and must not take the game out of
    // full screen): the notice drawn over games says it.
    if now.game {
        Say::OverGame
    } else {
        Say::Card
    }
}

/// [`say`] for right now.
pub fn say_now(critical: bool) -> Say {
    say(
        Now {
            game: !crate::banner::taking_notifications(),
            recording: RECORDING.load(Ordering::Relaxed),
            quiet_games: QUIET_GAMES.load(Ordering::Relaxed),
            quiet_recording: QUIET_RECORDING.load(Ordering::Relaxed),
            but_critical: QUIET_BUT_CRITICAL.load(Ordering::Relaxed),
        },
        critical,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertLevel {
    Warn,
    Crit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingAlert {
    /// Threshold-map key + cooldown-tracking key prefix, e.g. `"cpu"`, `"disk"`.
    pub component: String,
    pub level: AlertLevel,
    /// The drive ("D:") when the alert is about one.
    pub drive: Option<String>,
    pub value: f64,
}

impl PendingAlert {
    /// The notification's text in the UI language: what is hot and how hot,
    /// as a whole phrase ("CPU temperature 86°C").
    pub fn message(&self) -> String {
        let degrees = format!("{:.0}", self.value);
        match (self.component.as_str(), &self.drive) {
            ("cpu", _) => crate::i18n::trf("CPU temperature {}°C", &[&degrees]),
            ("gpu", _) => crate::i18n::trf("Graphics card temperature {}°C", &[&degrees]),
            ("ram", _) => crate::i18n::trf("Memory temperature {}°C", &[&degrees]),
            (_, Some(drive)) => crate::i18n::trf("Drive {} temperature {}°C", &[drive, &degrees]),
            _ => crate::i18n::trf("Temperature {}°C", &[&degrees]),
        }
    }
}

/// Checks a single "fires when reading **exceeds** the threshold" component
/// (the temperatures) and returns the most severe breach, if
/// any. Crit takes precedence over warn.
fn check_above(
    settings: &Settings,
    component: &str,
    drive: Option<String>,
    value: Option<f64>,
) -> Option<PendingAlert> {
    let v = value?;
    let t = settings.thresholds.get(component)?;
    if let Some(crit) = t.crit {
        if v >= crit as f64 {
            return Some(PendingAlert {
                component: component.to_string(),
                level: AlertLevel::Crit,
                drive,
                value: v,
            });
        }
    }
    if let Some(warn) = t.warn {
        if v >= warn as f64 {
            return Some(PendingAlert {
                component: component.to_string(),
                level: AlertLevel::Warn,
                drive,
                value: v,
            });
        }
    }
    None
}

/// Returns every threshold currently breached by `stats`. Crit takes
/// precedence over warn for the same component (only one alert per
/// component per call, the more severe one).
pub fn pending_alerts(stats: &PollStats, settings: &Settings) -> Vec<PendingAlert> {
    let mut out = Vec::new();

    out.extend(check_above(settings, "cpu", None, stats.cpu_temp));
    out.extend(check_above(settings, "gpu", None, stats.gpu_temp));
    out.extend(check_above(settings, "ram", None, stats.ram_temp));
    for drive in &stats.disk_drives {
        out.extend(check_above(
            settings,
            "disk",
            Some(drive.fs.clone()),
            drive.temp,
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanta_keeps_quiet_in_a_game_or_a_recording_but_for_what_is_critical() {
        let calm = Now {
            game: false,
            recording: false,
            quiet_games: true,
            quiet_recording: true,
            but_critical: true,
        };
        assert_eq!(say(calm, false), Say::Card);
        let game = Now { game: true, ..calm };
        assert_eq!(say(game, false), Say::Wait);
        // Critical is said over the game, where it is seen.
        assert_eq!(say(game, true), Say::OverGame);
        let recording = Now {
            recording: true,
            ..calm
        };
        assert_eq!(say(recording, false), Say::Wait);
        assert_eq!(say(recording, true), Say::Card);
        // Critical too can be kept quiet.
        let strict = Now {
            but_critical: false,
            ..recording
        };
        assert_eq!(say(strict, true), Say::Wait);
        // Switched off: alerts go over the game, and cards show while recording.
        let loud = Now {
            quiet_games: false,
            quiet_recording: false,
            game: true,
            recording: true,
            ..calm
        };
        assert_eq!(say(loud, false), Say::OverGame);
        assert_eq!(
            say(
                Now {
                    game: false,
                    ..loud
                },
                false
            ),
            Say::Card
        );
    }
    use std::collections::HashMap;
    use tzt_core::settings::ComponentThresholds;

    fn settings_with(thresholds: &[(&str, Option<u8>, Option<u8>)]) -> Settings {
        let mut s = Settings::default();
        let mut map = HashMap::new();
        for (k, warn, crit) in thresholds {
            map.insert(
                k.to_string(),
                ComponentThresholds {
                    warn: *warn,
                    crit: *crit,
                },
            );
        }
        s.thresholds = map;
        s
    }

    fn stats_with_cpu_temp(v: f64) -> PollStats {
        PollStats {
            cpu_temp: Some(v),
            ..Default::default()
        }
    }

    #[test]
    fn below_warn_fires_nothing() {
        let s = settings_with(&[("cpu", Some(80), Some(90))]);
        let stats = stats_with_cpu_temp(70.0);
        assert!(pending_alerts(&stats, &s).is_empty());
    }

    #[test]
    fn at_warn_fires_warn() {
        let s = settings_with(&[("cpu", Some(80), Some(90))]);
        let stats = stats_with_cpu_temp(80.0);
        let alerts = pending_alerts(&stats, &s);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].level, AlertLevel::Warn);
        assert_eq!(alerts[0].component, "cpu");
    }

    #[test]
    fn at_crit_fires_crit_not_warn() {
        let s = settings_with(&[("cpu", Some(80), Some(90))]);
        let stats = stats_with_cpu_temp(90.0);
        let alerts = pending_alerts(&stats, &s);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].level, AlertLevel::Crit);
    }

    #[test]
    fn missing_value_fires_nothing() {
        let s = settings_with(&[("cpu", Some(80), Some(90))]);
        let stats = PollStats::default();
        assert!(pending_alerts(&stats, &s).is_empty());
    }

    #[test]
    fn missing_threshold_entry_fires_nothing() {
        let s = settings_with(&[]);
        let stats = stats_with_cpu_temp(200.0);
        assert!(pending_alerts(&stats, &s).is_empty());
    }

    #[test]
    fn blank_threshold_field_disables_that_level() {
        // warn disabled, crit set — a value that would breach warn shouldn't
        // fire until it actually reaches crit.
        let s = settings_with(&[("cpu", None, Some(90))]);
        let stats = stats_with_cpu_temp(85.0);
        assert!(pending_alerts(&stats, &s).is_empty());
    }

    #[test]
    fn multiple_drives_each_checked_independently() {
        let s = settings_with(&[("disk", Some(50), Some(70))]);
        let stats = PollStats {
            disk_drives: vec![
                crate::poll::DriveInfo {
                    fs: "C:".to_string(),
                    temp: Some(40.0),
                    ..Default::default()
                },
                crate::poll::DriveInfo {
                    fs: "D:".to_string(),
                    temp: Some(75.0),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let alerts = pending_alerts(&stats, &s);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].drive.as_deref(), Some("D:"));
        assert_eq!(alerts[0].level, AlertLevel::Crit);
        assert_eq!(alerts[0].message(), "Drive D: temperature 75°C");
    }

    #[test]
    fn an_alert_says_what_is_hot_as_a_whole_phrase_with_its_unit() {
        let s = settings_with(&[("cpu", Some(80), Some(90))]);
        let alerts = pending_alerts(&stats_with_cpu_temp(86.4), &s);
        assert_eq!(alerts[0].message(), "CPU temperature 86°C");
    }
}
