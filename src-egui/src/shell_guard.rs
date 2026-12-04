//! The safety breaker of the taskbar engine.
//!
//! The engine runs inside Explorer, so a fault there takes the taskbar
//! down, and loading it again into every new Explorer would do so forever.
//! Two guards keep that from happening:
//!
//! * the engine is only loaded on Windows builds it was tried on
//!   ([`TESTED_BUILDS`], the one place they are listed);
//! * when Explorer dies within [`WINDOW_SECS`] of the engine being loaded,
//!   [`LIMIT`] times in a row, the breaker trips: nothing is loaded any more
//!   until the user asks for another try. The count is kept on disk, so it
//!   survives VANTA starting again.
//!
//! An Explorer that VANTA itself started over (to show a changed setting)
//! is not a fault and is not counted.

use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// An Explorer that dies this soon after the engine was loaded counts
/// against the engine.
pub const WINDOW_SECS: u64 = 60;
/// This many early deaths in a row trip the breaker.
pub const LIMIT: u32 = 2;
/// How long after VANTA's own restart of Explorer its going away is
/// expected.
const EXPECTED_SECS: u64 = 30;

/// The Windows builds the engine was tried on. Explorer's XAML changes
/// between builds, so any other build gets no engine until it is added
/// here after a trial on a real machine.
pub const TESTED_BUILDS: &[u32] = &[26300];

/// Why the engine isn't loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Windows 10: its taskbar isn't XAML.
    Windows10,
    /// A Windows 11 build the engine wasn't tried on.
    UntestedBuild(u32),
    /// The breaker tripped.
    Tripped,
}

/// What a Windows build gets, before the breaker is looked at.
pub fn build_gate(build: u32) -> Result<(), Blocked> {
    if build < 22000 {
        Err(Blocked::Windows10)
    } else if TESTED_BUILDS.contains(&build) {
        Ok(())
    } else {
        Err(Blocked::UntestedBuild(build))
    }
}

/// The build the gate goes by. A debug build can pretend to be another one
/// (`TZT_RIG_FAKE_BUILD`), to see the page as that Windows shows it.
pub fn build() -> u32 {
    #[cfg(debug_assertions)]
    if let Some(b) = std::env::var("TZT_RIG_FAKE_BUILD")
        .ok()
        .and_then(|b| b.parse().ok())
    {
        return b;
    }
    crate::tweaks::windows_build()
}

/// The breaker's record, as kept on disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Breaker {
    /// The Explorer the engine was last loaded into (0: none), and when
    /// (seconds since 1970).
    pub pid: u32,
    pub at: u64,
    /// Early deaths in a row.
    pub strikes: u32,
    pub tripped: bool,
}

impl Breaker {
    /// The engine was loaded into Explorer `pid`.
    pub fn loaded(&mut self, pid: u32, now: u64) {
        self.pid = pid;
        self.at = now;
    }

    /// The Explorer the engine was in is gone. `expected`: VANTA started it
    /// over itself. True when this trips the breaker.
    pub fn gone(&mut self, now: u64, expected: bool) -> bool {
        if self.pid == 0 {
            return false;
        }
        let early = now.saturating_sub(self.at) <= WINDOW_SECS;
        self.pid = 0;
        if expected {
            return false;
        }
        if early {
            self.strikes += 1;
        } else {
            self.strikes = 0;
        }
        if self.strikes >= LIMIT && !self.tripped {
            self.tripped = true;
            return true;
        }
        false
    }

    /// The Explorer with the engine is still there: once it has lived past
    /// the window, earlier deaths are forgotten. True when that changed
    /// the record.
    pub fn alive(&mut self, now: u64) -> bool {
        if self.pid != 0 && self.strikes != 0 && now.saturating_sub(self.at) > WINDOW_SECS {
            self.strikes = 0;
            return true;
        }
        false
    }

    /// The user asks for another try.
    pub fn retry(&mut self) {
        *self = Self::default();
    }
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("shell-guard.json"))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

static STATE: Mutex<Option<Breaker>> = Mutex::new(None);

/// Runs `f` on the record (read from disk the first time) and writes it
/// back when `f` changed it.
fn with<R>(f: impl FnOnce(&mut Breaker) -> R) -> R {
    let mut guard = STATE.lock_safe();
    let b = guard.get_or_insert_with(|| {
        path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    let before = b.clone();
    let out = f(b);
    if *b != before {
        if let Some(p) = path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(json) = serde_json::to_vec_pretty(b) {
                let _ = std::fs::write(p, json);
            }
        }
    }
    out
}

/// Whether the engine may be loaded now.
pub fn allowed() -> Result<(), Blocked> {
    build_gate(build())?;
    if with(|b| b.tripped) {
        return Err(Blocked::Tripped);
    }
    Ok(())
}

/// True while the breaker is tripped.
pub fn tripped() -> bool {
    with(|b| b.tripped)
}

/// On VANTA's start: a load recorded by an earlier run says nothing about
/// when its Explorer went, so it is dropped (the strikes stay).
pub fn start(explorer_now: Option<u32>) {
    with(|b| {
        if b.pid != 0 && explorer_now != Some(b.pid) {
            b.pid = 0;
        }
    });
}

/// The engine was loaded into Explorer `pid`.
pub fn loaded(pid: u32) {
    with(|b| b.loaded(pid, now()));
}

/// The Explorer with the engine is gone. True when the breaker trips.
pub fn gone() -> bool {
    let t = now();
    let expected = t.saturating_sub(tzt_core::tweaks::explorer_restarted_at()) <= EXPECTED_SECS;
    with(|b| b.gone(t, expected))
}

/// The Explorer with the engine is still running.
pub fn alive() {
    with(|b| {
        b.alive(now());
    });
}

/// Another try: the breaker is set again and the count starts over.
pub fn retry() {
    with(Breaker::retry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_early_deaths_in_a_row_trip_it() {
        let mut b = Breaker::default();
        b.loaded(100, 1000);
        assert!(!b.gone(1010, false));
        assert_eq!(b.strikes, 1);
        b.loaded(200, 1020);
        assert!(b.gone(1040, false));
        assert!(b.tripped);
        // Tripped once: a later death doesn't trip it again.
        b.loaded(300, 1050);
        assert!(!b.gone(1055, false));
    }

    #[test]
    fn a_late_death_starts_the_count_over() {
        let mut b = Breaker::default();
        b.loaded(100, 1000);
        assert!(!b.gone(1010, false));
        b.loaded(200, 1020);
        // An hour later: not the engine's doing.
        assert!(!b.gone(4620, false));
        assert_eq!(b.strikes, 0);
        b.loaded(300, 5000);
        assert!(!b.gone(5005, false));
        assert_eq!(b.strikes, 1);
        assert!(!b.tripped);
    }

    #[test]
    fn living_past_the_window_forgets_earlier_deaths() {
        let mut b = Breaker::default();
        b.loaded(100, 1000);
        b.gone(1010, false);
        b.loaded(200, 1020);
        assert!(!b.alive(1030));
        assert_eq!(b.strikes, 1);
        assert!(b.alive(1020 + WINDOW_SECS + 1));
        assert_eq!(b.strikes, 0);
    }

    #[test]
    fn vantas_own_restart_of_explorer_is_not_counted() {
        let mut b = Breaker::default();
        for i in 0..5 {
            b.loaded(100 + i, 1000 + u64::from(i) * 10);
            assert!(!b.gone(1005 + u64::from(i) * 10, true));
        }
        assert_eq!(b.strikes, 0);
        assert!(!b.tripped);
    }

    #[test]
    fn a_death_with_nothing_loaded_is_nobodys_fault() {
        let mut b = Breaker::default();
        assert!(!b.gone(1000, false));
        assert!(!b.gone(1001, false));
        assert_eq!(b.strikes, 0);
    }

    #[test]
    fn retry_sets_it_again() {
        let mut b = Breaker::default();
        b.loaded(1, 0);
        b.gone(1, false);
        b.loaded(2, 2);
        assert!(b.gone(3, false));
        b.retry();
        assert_eq!(b, Breaker::default());
    }

    #[test]
    fn the_record_survives_being_written_and_read() {
        let mut b = Breaker::default();
        b.loaded(42, 1234);
        b.strikes = 1;
        let json = serde_json::to_vec(&b).expect("json");
        let back: Breaker = serde_json::from_slice(&json).expect("read");
        assert_eq!(back, b);
    }

    #[test]
    fn only_tried_builds_of_windows_11_get_the_engine() {
        assert_eq!(build_gate(19045), Err(Blocked::Windows10));
        assert_eq!(build_gate(22631), Err(Blocked::UntestedBuild(22631)));
        for b in TESTED_BUILDS {
            assert_eq!(build_gate(*b), Ok(()));
        }
    }
}
