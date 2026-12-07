//! The safety breaker of the taskbar engine.
//!
//! The engine runs inside Explorer, so a fault there takes the taskbar
//! down, and loading it again into every new Explorer would do so forever.
//! Two guards keep that from happening:
//!
//! * the engine is only loaded on Windows builds it was tried on
//!   ([`TESTED_BUILDS`], the one place they are listed), or on the one
//!   build the user said to try it on, at their own risk: there the
//!   breaker's trip also takes that word back;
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
/// `own_risk`: the build the user said to try the engine on (0: none). A
/// Windows update is another build, and asks again.
pub fn build_gate(build: u32, own_risk: u32) -> Result<(), Blocked> {
    if build < 22000 {
        Err(Blocked::Windows10)
    } else if TESTED_BUILDS.contains(&build) || own_risk == build {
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
    /// The untried Windows build the user said to try the engine on (0:
    /// none), and whether such a try ended with the breaker tripping.
    pub own_risk: u32,
    pub own_risk_failed: bool,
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
            if self.own_risk != 0 {
                // A try on an untried build that went wrong: off again,
                // as it was, until the user asks once more.
                self.own_risk = 0;
                self.own_risk_failed = true;
                self.strikes = 0;
            } else {
                self.tripped = true;
            }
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
        *self = Self {
            own_risk: self.own_risk,
            ..Self::default()
        };
    }

    /// The user says to try the engine on `build`, which it was not tried
    /// on. The count starts over.
    pub fn try_on(&mut self, build: u32) {
        *self = Self {
            own_risk: build,
            ..Self::default()
        };
    }

    /// The user takes that word back.
    pub fn stop_trying(&mut self) {
        self.own_risk = 0;
        self.own_risk_failed = false;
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
                let _ = tzt_core::settings::write_whole(p, json);
            }
        }
    }
    out
}

/// Whether the engine may be loaded now.
pub fn allowed() -> Result<(), Blocked> {
    let (own_risk, tripped) = with(|b| (b.own_risk, b.tripped));
    build_gate(build(), own_risk)?;
    if tripped {
        return Err(Blocked::Tripped);
    }
    Ok(())
}

/// True while the engine runs on a build it was not tried on, because the
/// user said so.
pub fn at_own_risk() -> bool {
    let b = build();
    !TESTED_BUILDS.contains(&b) && with(|r| r.own_risk) == b
}

/// True when a try on an untried build ended with the breaker stopping it.
pub fn own_risk_failed() -> bool {
    with(|b| b.own_risk_failed)
}

/// The user says to try the engine on this Windows build.
pub fn try_at_own_risk() {
    let b = build();
    with(|r| r.try_on(b));
}

/// The user takes that back: the engine is off on this build again.
pub fn stop_trying() {
    with(Breaker::stop_trying);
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
        assert_eq!(build_gate(19045, 0), Err(Blocked::Windows10));
        assert_eq!(build_gate(22631, 0), Err(Blocked::UntestedBuild(22631)));
        for b in TESTED_BUILDS {
            assert_eq!(build_gate(*b, 0), Ok(()));
        }
    }

    #[test]
    fn an_untried_build_gets_the_engine_only_when_the_user_said_to_try_that_build() {
        assert_eq!(build_gate(22631, 22631), Ok(()));
        // After a Windows update the build is another one: asked again.
        assert_eq!(build_gate(26100, 22631), Err(Blocked::UntestedBuild(26100)));
        // Never on Windows 10, whatever was said.
        assert_eq!(build_gate(19045, 19045), Err(Blocked::Windows10));
    }

    #[test]
    fn a_try_on_an_untried_build_that_goes_wrong_is_off_again_by_itself() {
        let mut b = Breaker::default();
        b.try_on(22631);
        b.loaded(100, 1000);
        assert!(!b.gone(1010, false));
        b.loaded(200, 1020);
        assert!(b.gone(1030, false));
        // Not tripped for good: simply not tried any more, and it says why.
        assert_eq!(b.own_risk, 0);
        assert!(b.own_risk_failed);
        assert!(!b.tripped);
        assert_eq!(
            build_gate(22631, b.own_risk),
            Err(Blocked::UntestedBuild(22631))
        );
        // Asking once more starts clean.
        b.try_on(22631);
        assert!(!b.own_risk_failed);
        assert_eq!(b.strikes, 0);
    }

    proptest::proptest! {
        /// Whatever happens in whatever order, the breaker trips exactly
        /// when Explorer died early, unexpectedly, LIMIT times in a row,
        /// and never a second time until another try is asked for.
        #[test]
        fn the_breaker_trips_only_on_enough_early_deaths_in_a_row(
            ops in proptest::collection::vec((0u8..4, 0u64..200, proptest::bool::ANY), 0..80)
        ) {
            let mut b = Breaker::default();
            let mut now = 1000u64;
            // The model: early unexpected deaths in a row.
            let mut run = 0u32;
            let mut tripped = false;
            for (op, dt, flag) in ops {
                now += dt;
                match op {
                    0 => b.loaded(u32::try_from(now).unwrap_or(1), now),
                    1 => {
                        let had = b.pid != 0;
                        let early = now.saturating_sub(b.at) <= WINDOW_SECS;
                        let was_tripped = b.tripped;
                        let tripped_now = b.gone(now, flag);
                        if had && !flag {
                            run = if early { run + 1 } else { 0 };
                        }
                        let should = had && !flag && run >= LIMIT && !was_tripped;
                        proptest::prop_assert_eq!(tripped_now, should);
                        tripped |= should;
                        proptest::prop_assert_eq!(b.pid, 0);
                    }
                    2 => {
                        if b.alive(now) {
                            run = 0;
                        }
                    }
                    _ => {
                        b.retry();
                        run = 0;
                        tripped = false;
                    }
                }
                proptest::prop_assert_eq!(b.strikes, run);
                // Once tripped it stays so, whatever comes after, until
                // another try is asked for.
                proptest::prop_assert_eq!(b.tripped, tripped);
                proptest::prop_assert_eq!(b.own_risk, 0);
            }
        }

        /// On a build the user said to try, things going wrong never trip
        /// the breaker for good: the try is simply over, and says so.
        #[test]
        fn a_try_at_ones_own_risk_ends_itself_and_never_trips_for_good(
            build in 22000u32..30000,
            deaths in proptest::collection::vec((0u64..120, proptest::bool::ANY), 1..40)
        ) {
            let mut b = Breaker::default();
            b.try_on(build);
            let mut now = 1000u64;
            for (lived, expected) in deaths {
                if b.own_risk == 0 {
                    break;
                }
                b.loaded(7, now);
                now += lived;
                let ended = b.gone(now, expected);
                proptest::prop_assert!(!b.tripped);
                proptest::prop_assert_eq!(ended, b.own_risk == 0);
                proptest::prop_assert_eq!(b.own_risk_failed, b.own_risk == 0);
                now += 5;
            }
            proptest::prop_assert!(b.own_risk == 0 || b.own_risk == build);
        }
    }

    #[test]
    fn another_try_after_a_trip_keeps_the_word_given_for_this_build() {
        let mut b = Breaker {
            own_risk: 22631,
            tripped: true,
            strikes: 2,
            ..Breaker::default()
        };
        b.retry();
        assert_eq!(b.own_risk, 22631);
        assert!(!b.tripped);
        b.stop_trying();
        assert_eq!(b.own_risk, 0);
    }
}
