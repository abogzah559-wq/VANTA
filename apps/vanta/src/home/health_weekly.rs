//! The weekly health check (`07` P7: "a weekly background check, off by
//! default, that only raises an alert on a real problem").
//!
//! While it is on, a thread waits, without waking, until a week after the
//! last check: an absolute time, so that a computer asleep then is checked
//! when it wakes (`docs/timers.md`). A check that fell due while VANTA was
//! not running waits [`AFTER_START`] more, away from the sign-in. It reads
//! the drives' health and the errors Windows logged, and nothing else: the
//! only things of the score that can be a real problem
//! ([`vanta_health::score::Factor::serious`]). Turned on, the first check
//! is a week away: the page has just read everything.
//!
//! An alert is a critical one of the Alerts page's (`07` P6): it follows
//! the master switch and the quiet rules; kept quiet, it is tried again
//! after [`LATER`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use vanta_core::alerts::Level;
use vanta_health::drives::Drive;
use vanta_health::integrity::{Errors, Integrity};
use vanta_health::score::{Factor, Facts, Score};
use vanta_ui::icon::Icon;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::toast::Message;
use windows::core::Result;

use super::later::{now, Wait};
use crate::i18n::{tr, trn};

/// How often it checks, seconds.
pub const EVERY: i64 = 7 * 24 * 3600;
/// How long after VANTA starts a check that is due waits, seconds.
pub const AFTER_START: i64 = 10 * 60;
/// How long an alert kept quiet waits before the next try, seconds.
pub const LATER: i64 = 3600;

/// When the last check was, beside the settings.
const FILE: &str = "health-check.json";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Stored {
    version: u8,
    /// Seconds since 1970.
    checked: i64,
}

/// What a check reads.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub drives: Vec<Drive>,
    pub errors: Errors,
}

/// What reads (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Seen + Send + Sync>;

static READER: Mutex<Option<Reader>> = Mutex::new(None);
/// The problems found, on their way to the app's thread.
static FOUND: Mutex<Vec<Factor>> = Mutex::new(Vec::new());

thread_local! {
    static WAIT: RefCell<Option<Wait>> = const { RefCell::new(None) };
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: what reads (none: the machine's).
pub fn use_fake(reader: Option<Reader>) {
    *lock(&READER) = reader;
}

/// Whether the check is on.
pub fn on() -> bool {
    vanta_core::paths::data_dir()
        .is_some_and(|dir| vanta_core::settings::load_settings(&dir).health_weekly)
}

/// What the switch's row says.
pub fn caption() -> String {
    let what = tr("Reads the drives' health and the errors Windows logged, and alerts you only when something is failing.");
    let silent = vanta_core::paths::data_dir()
        .is_some_and(|dir| !vanta_core::settings::load_settings(&dir).notifications);
    if silent {
        format!(
            "{what} {}",
            tr("VANTA's alerts are off now: it would say nothing.")
        )
    } else {
        what.to_owned()
    }
}

/// The switch turned: saved, and the wait follows.
pub fn set(on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.health_weekly = on;
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("health", &e);
    }
    if on {
        keep(now());
    }
    if let Some(app) = super::App::running() {
        app.follow_weekly_check();
    }
}

/// `at` kept as the last check's time.
fn keep(at: i64) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let stored = Stored {
        version: 1,
        checked: at,
    };
    let written = serde_json::to_vec_pretty(&stored)
        .map_err(std::io::Error::other)
        .and_then(|bytes| vanta_core::settings::write_whole(dir.join(FILE), bytes));
    if let Err(e) = written {
        crate::log::error("health", &e);
    }
}

/// When the last check was, if there was one.
fn checked() -> Option<i64> {
    let bytes = std::fs::read(vanta_core::paths::data_dir()?.join(FILE)).ok()?;
    serde_json::from_slice::<Stored>(&bytes)
        .ok()
        .map(|s| s.checked)
}

/// When the next check is, VANTA following it from `now`: a week after the
/// last one, and never within [`AFTER_START`]. A last check in the future
/// (the clock was set back) counts as now.
pub fn due(checked: Option<i64>, now: i64) -> i64 {
    let last = checked.unwrap_or(now).min(now);
    (last + EVERY).max(now + AFTER_START)
}

/// The real problems in what was read.
pub fn serious(seen: &Seen) -> Vec<Factor> {
    let integrity = Integrity {
        errors: Some(seen.errors.clone()),
        ..Integrity::default()
    };
    Score::of(&Facts {
        drives: &seen.drives,
        integrity: Some(&integrity),
        ..Facts::default()
    })
    .factors
    .into_iter()
    .filter(Factor::serious)
    .collect()
}

/// Reads now and gives what is failing to the app's thread. True when
/// something is.
pub fn check() -> bool {
    let reader = lock(&READER).clone();
    let seen = match reader {
        Some(f) => f(),
        None => {
            let errors = vanta_health::integrity::read_errors();
            Seen {
                drives: vanta_health::drives::read(),
                errors: errors
                    .map(|(events, oldest)| Errors::of(&events, oldest, now()))
                    .unwrap_or_default(),
            }
        }
    };
    let found = serious(&seen);
    let any = !found.is_empty();
    *lock(&FOUND) = found;
    any
}

/// The alert's words for what was found: the worst is its title; how many
/// more, and where they are told, its line. Both fit whole: a drive's
/// model may be longer than an alert, so its page names it.
pub fn message(found: &[Factor]) -> Option<Message> {
    let (first, more) = found.split_first()?;
    let title = match first {
        Factor::Replace(_) => tr("Replace a drive soon").to_owned(),
        other => super::health_score::words(other),
    };
    let see = tr("See Device health.");
    let line = if more.is_empty() {
        see.to_owned()
    } else {
        let more = trn("And {} more.", more.len() as u64, &[&more.len()]);
        format!("{more} {see}")
    };
    Some(Message::new(Icon::CircleExclamationPoint, title, line).critical())
}

/// What a check found, on the app's thread: shown with `ui` (made only
/// then), or tried again later when the quiet rules hold it. True when an
/// alert showed.
pub fn arrived(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let found = std::mem::take(&mut *lock(&FOUND));
    let Some(message) = message(&found) else {
        return Ok(false);
    };
    let s = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default();
    if !s.notifications || !s.health_weekly {
        return Ok(false);
    }
    if vanta_core::alerts::quiet(&s, &super::alert_watch::now(), Level::Critical).is_some() {
        // As if checked so long ago that the next one is due in an hour.
        keep(now() + LATER - EVERY);
        if let Some(app) = super::App::running() {
            app.follow_weekly_check();
        }
        return Ok(false);
    }
    super::toasts::show(&ui()?, message)?;
    Ok(true)
}

/// Waits for the checks while the setting is on; `post` wakes the app's
/// thread when one found something.
pub fn follow(post: impl Fn() + Send + 'static) {
    stop();
    if on() {
        let wait = Wait::start(
            "vanta-health-weekly",
            || due(checked(), now()),
            move || {
                keep(now());
                if check() {
                    post();
                }
            },
        );
        WAIT.with(|w| *w.borrow_mut() = wait);
    }
}

/// Whether a check is waited for (tests).
pub fn waiting() -> bool {
    WAIT.with(|w| w.borrow().is_some())
}

/// Waits no more (the switch turned off, the app ends).
pub fn stop() {
    WAIT.with(|w| w.borrow_mut().take());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vanta_health::drives::{Bus, Health, Verdict};
    use vanta_health::integrity::DriveError;

    fn drive(verdict: Verdict) -> Drive {
        Drive {
            number: 0,
            model: "Disk".into(),
            bus: Bus::Nvme,
            solid: Some(true),
            size: 1,
            volumes: Vec::new(),
            health: Some(Health {
                verdict: Some(verdict),
                ..Health::default()
            }),
            trim: None,
        }
    }

    #[test]
    fn a_check_comes_a_week_after_the_last_and_not_at_the_sign_in() {
        let now = 1_000_000_000;
        assert_eq!(due(None, now), now + EVERY);
        assert_eq!(due(Some(now - 3600), now), now - 3600 + EVERY);
        // Due while VANTA was not running: ten minutes after it starts.
        assert_eq!(due(Some(now - 2 * EVERY), now), now + AFTER_START);
        // The clock was set back.
        assert_eq!(due(Some(now + 3 * EVERY), now), now + EVERY);
        // Kept quiet: an hour later.
        assert_eq!(due(Some(now + LATER - EVERY), now), now + LATER);
    }

    #[test]
    fn only_what_is_failing_is_a_real_problem() {
        let seen = |verdict, errors: &[(DriveError, u32)], uncorrected| Seen {
            drives: vec![drive(verdict)],
            errors: Errors {
                drives: BTreeMap::from_iter(errors.iter().copied()),
                uncorrected,
                ..Errors::default()
            },
        };
        let watch = seen(Verdict::Watch, &[(DriveError::BadBlock, 9)], 0);
        assert_eq!(serious(&watch), []);
        assert!(message(&serious(&watch)).is_none());
        let failing = seen(Verdict::ReplaceSoon, &[(DriveError::Failing, 1)], 2);
        assert_eq!(
            serious(&failing),
            [
                Factor::Replace("Disk".into()),
                Factor::Failing,
                Factor::HardwareErrors(2)
            ]
        );
        crate::i18n::set_language("en");
        let m = message(&serious(&failing)).unwrap();
        assert!(m.critical);
        assert_eq!(m.title, "Replace a drive soon");
        assert_eq!(m.line, "And 2 more. See Device health.");
        let m = message(&[Factor::Failing]).unwrap();
        assert_eq!(m.title, "A drive warned that it will fail");
        assert_eq!(m.line, "See Device health.");
    }

    /// An alert's title and its line each have one line of its width.
    #[test]
    fn an_alert_is_never_cut() {
        let long = "Samsung SSD 970 EVO Plus 1TB".to_owned();
        for language in ["en", "ar"] {
            crate::i18n::set_language(language);
            for first in [
                Factor::Replace(long.clone()),
                Factor::Failing,
                Factor::HardwareErrors(1),
                Factor::HardwareErrors(2),
                Factor::HardwareErrors(10),
                Factor::HardwareErrors(1234),
            ] {
                assert!(first.serious());
                let m = message(&[&[first][..], &vec![Factor::Failing; 12]].concat()).unwrap();
                assert_eq!(super::super::toasts::cut(&m), None);
            }
        }
        crate::i18n::set_language("en");
    }
}
