//! What raises VANTA's alerts (`07` P6), as `vanta_core::alerts` decides
//! them: the readings watched, the alerts shown as toasts
//! ([`super::toasts`]) or kept quiet, and each one remembered.
//!
//! While the alerts are on (the master switch and at least one kind) a
//! watcher of the shared readings' thread ([`crate::sensors`]) reads only
//! what the kinds on need, once a second (`docs/timers.md`). A reading at
//! or over a level goes to the app's thread through the tray's window
//! ([`super::tray::Tray::alerter`]); there the quiet rules are asked
//! (a game: Windows says a Direct3D program fills the screen, or the
//! frame-rate service reads one while the overlay runs; a program filling
//! the screen: the window in front fills it, or Windows' presentation or
//! busy state; VANTA recording; set hours), and the alert is shown or
//! kept quiet, and goes into the history either way.
//!
//! Which kinds this machine has a reading of is read once, when the
//! Alerts page first asks ([`probe`]): the processor's temperature only
//! with the PawnIO driver, the graphics card's with NVIDIA's library, its
//! load when Windows knows the card.
//!
//! `#![allow(unsafe_code)]`: `SHQueryUserNotificationState` has no safe
//! wrapper.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::Timelike;
use vanta_core::alerts::{self, Breach, Given, Kind, Level, Now, Repeats, Seen, Unit, Why};
use vanta_core::settings::Settings;
use vanta_ui::icon::Icon;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use windows::core::Result;

use crate::i18n::{tr, trf};
use crate::sensors::{self, Needs, Reading, Sensors, Watch};

/// How often the readings are looked at for alerts when nothing shows them:
/// a processor's heat is minutes' work, and each look wakes the PC.
const LOOKS: Duration = Duration::from_secs(5);

/// The machine stood in for, in tests: the readings it has and what goes
/// on now.
#[derive(Clone, Debug, Default)]
pub struct Fake {
    pub present: Vec<Kind>,
    pub now: Now,
}

static FAKE: Mutex<Option<Fake>> = Mutex::new(None);
/// The settings the readings' thread checks against.
static WATCHED: Mutex<Option<Settings>> = Mutex::new(None);
static REPEATS: Mutex<Option<Repeats>> = Mutex::new(None);
/// Alerts on their way to the app's thread.
static QUEUE: Mutex<Vec<Breach>> = Mutex::new(Vec::new());
/// The kinds this machine has a reading of, once read.
static PRESENT: Mutex<Option<Vec<Kind>>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static WATCHING: RefCell<Option<(Needs, Watch)>> = const { RefCell::new(None) };
    static PROBE: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Stands in for the machine from here on (`None`: the real one again).
pub fn use_fake(fake: Option<Fake>) {
    *lock(&FAKE) = fake;
    lock(&QUEUE).clear();
    *lock(&REPEATS) = None;
}

fn fake() -> Option<Fake> {
    lock(&FAKE).clone()
}

/// Told by the capture when a recording starts and ends.
pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
}

/// The kinds this machine has a reading of, when known.
pub fn present() -> Option<Vec<Kind>> {
    match fake() {
        Some(f) => Some(f.present),
        None => lock(&PRESENT).clone(),
    }
}

/// What every kind needs read.
fn needs(kinds: &[Kind]) -> Needs {
    let has = |k| kinds.contains(&k);
    Needs {
        cpu: has(Kind::CpuLoad),
        memory: has(Kind::Memory),
        gpu: has(Kind::GpuLoad),
        hardware: Sensors {
            cpu: has(Kind::CpuTemp),
            gpu: vanta_core::nvml::Wanted {
                temp: has(Kind::GpuTemp),
                ..Default::default()
            },
            battery: false,
            zones: false,
        },
        ..Needs::default()
    }
}

fn seen_of(r: &Reading) -> Seen {
    let hw = r.hardware.unwrap_or_default();
    Seen {
        cpu_temp: hw.cpu_temp,
        gpu_temp: hw.gpu_temp,
        cpu_load: r.cpu,
        gpu_load: r.gpu.as_ref().and_then(|g| g.load),
        memory: (r.memory.total > 0).then(|| r.memory.used as f64 * 100.0 / r.memory.total as f64),
    }
}

/// The kinds a reading of everything shows this machine has.
fn present_in(r: &Reading) -> Vec<Kind> {
    let hw = r.hardware.unwrap_or_default();
    Kind::ALL
        .into_iter()
        .filter(|k| match k {
            Kind::CpuTemp => hw.cpu_temp.is_some(),
            Kind::GpuTemp => hw.gpu_temp.is_some(),
            Kind::CpuLoad => true,
            Kind::GpuLoad => r.gpu.is_some(),
            Kind::Memory => r.memory.total > 0,
        })
        .collect()
}

/// How many readings the probe takes before a kind that did not come is
/// one this machine has not: a driver just woken answers the second time.
const LOOKS_FOR: u32 = 3;

/// Adds the kinds of the `readings`th reading to those found; whether that
/// is all there will be.
fn settled(found: &mut Vec<Kind>, seen: &[Kind], readings: u32) -> bool {
    let all = Kind::ALL.into_iter();
    *found = all
        .filter(|k| found.contains(k) || seen.contains(k))
        .collect();
    found.len() == Kind::ALL.len() || readings >= LOOKS_FOR
}

/// Reads which kinds this machine has, if not known yet; `done` is
/// called, on the readings' thread, when they are.
pub fn probe(done: impl Fn() + Send + Sync + 'static) {
    if present().is_some() || PROBE.with(|p| p.borrow().is_some()) {
        return;
    }
    let found = Mutex::new((Vec::new(), 0));
    let watch = sensors::watch_with(needs(&Kind::ALL), move |r| {
        let (kinds, readings) = &mut *lock(&found);
        *readings += 1;
        if !settled(kinds, &present_in(r), *readings) {
            return;
        }
        let mut known = lock(&PRESENT);
        if known.is_none() {
            *known = Some(kinds.clone());
            drop(known);
            done();
        }
    });
    PROBE.with(|p| *p.borrow_mut() = Some(watch));
}

/// What this machine has is not known any more: the processor's driver
/// came or went (General, `07` P8).
pub fn forget() {
    *lock(&PRESENT) = None;
}

/// The probe has read: its watch goes.
pub fn probed() {
    if present().is_some() {
        PROBE.with(|p| p.borrow_mut().take());
    }
}

/// The alerts `seen` raises with `s`, but those repeated too soon.
fn check(seen: &Seen, s: &Settings) -> Vec<Breach> {
    if !s.notifications {
        return Vec::new();
    }
    let now = Instant::now();
    let every = alerts::every(s);
    let mut repeats = lock(&REPEATS);
    let repeats = repeats.get_or_insert_with(Repeats::default);
    alerts::breaches(seen, s)
        .into_iter()
        .filter(|b| repeats.due(b, now, every))
        .collect()
}

/// Watches the readings as the settings say: while the alerts are on, the
/// kinds on; `post` wakes the app's thread when an alert comes.
pub fn follow(post: impl Fn() + Send + Sync + 'static) {
    let s = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default();
    let kinds: Vec<Kind> = Kind::ALL.into_iter().filter(|k| k.on(&s)).collect();
    let wanted = (s.notifications && !kinds.is_empty()).then(|| needs(&kinds));
    *lock(&WATCHED) = Some(s);
    WATCHING.with(|w| {
        let mut w = w.borrow_mut();
        match wanted {
            None => *w = None,
            Some(n) if w.as_ref().is_some_and(|(had, _)| *had == n) => {}
            Some(n) => {
                *w = None;
                let watch = sensors::watch_every(n, LOOKS, move |r| {
                    let s = lock(&WATCHED).clone().unwrap_or_default();
                    let found = check(&seen_of(r), &s);
                    if !found.is_empty() {
                        lock(&QUEUE).extend(found);
                        post();
                    }
                });
                *w = Some((n, watch));
            }
        }
    });
}

/// Whether the readings are watched for alerts now.
pub fn watching() -> bool {
    WATCHING.with(|w| w.borrow().is_some())
}

/// Stops watching (the app ends).
pub fn stop() {
    WATCHING.with(|w| w.borrow_mut().take());
    PROBE.with(|p| p.borrow_mut().take());
}

/// What goes on now, for the quiet rules.
pub fn now() -> Now {
    if let Some(f) = fake() {
        return f.now;
    }
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    // SAFETY: no arguments; it returns the state.
    let state = unsafe { SHQueryUserNotificationState() }.ok();
    let t = chrono::Local::now();
    Now {
        game: state == Some(QUNS_RUNNING_D3D_FULL_SCREEN)
            || super::overlay::playing()
            || crate::hub::front().game,
        recording: RECORDING.load(Ordering::Relaxed),
        fullscreen: matches!(state, Some(QUNS_BUSY | QUNS_PRESENTATION_MODE))
            || super::bar_full::filled().is_some(),
        minute: (t.hour() * 60 + t.minute()) as u16,
    }
}

/// The alerts that came, on the app's thread: each kept quiet or shown
/// with `ui` (made only then), and remembered. True when one showed.
pub fn arrived(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    let came: Vec<Breach> = std::mem::take(&mut *lock(&QUEUE));
    if came.is_empty() {
        return Ok(false);
    }
    let Some(dir) = vanta_core::paths::data_dir() else {
        return Ok(false);
    };
    let s = vanta_core::settings::load_settings(&dir);
    let now = now();
    let at = chrono::Utc::now().timestamp();
    let mut shown = false;
    for b in &came {
        let why = alerts::quiet(&s, &now, b.level);
        if let Err(e) = alerts::remember(&dir, Given::new(b, at, why)) {
            crate::log::error("alerts", &e);
        }
        if why.is_none() {
            // One that cannot show takes none of the others with it.
            match ui().and_then(|ui| super::toasts::show(&ui, message(b))) {
                Ok(_) => shown = true,
                Err(e) => crate::log::error("alerts", &e),
            }
        }
    }
    super::alerts::history_changed();
    Ok(shown)
}

/// A reading, as if the readings' thread had brought it (tests): checked
/// with the settings stored, then shown or kept quiet with `ui`.
pub fn feed(ui: &Rc<Ui>, seen: Seen) -> Result<bool> {
    let s = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default();
    let found = check(&seen, &s);
    lock(&QUEUE).extend(found);
    let ui = Rc::clone(ui);
    arrived(&move || Ok(Rc::clone(&ui)))
}

/// Its name, as the page and the toast say it.
pub fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::CpuTemp => "Processor temperature",
        Kind::GpuTemp => "Graphics card temperature",
        Kind::CpuLoad => "Processor load",
        Kind::GpuLoad => "Graphics card load",
        Kind::Memory => "Memory in use",
    }
}

/// A reading of `kind` with its unit: "86°C", "95%".
pub fn amount(kind: Kind, v: f64) -> String {
    match kind.unit() {
        Unit::Degrees => trf("{}°C", &[&format!("{v:.0}")]),
        Unit::Percent => trf("{}%", &[&format!("{v:.0}")]),
    }
}

/// What the toast says: the reading, and the level it went past.
pub fn sentence(kind: Kind, level: Level, value: f64, limit: u8) -> String {
    let (value, limit) = (amount(kind, value), amount(kind, f64::from(limit)));
    match level {
        Level::Warning => trf("It is at {}; its warning level is {}.", &[&value, &limit]),
        Level::Critical => trf("It is at {}; its critical level is {}.", &[&value, &limit]),
    }
}

/// The toast for `b`: a warning's icon in the warning's colour; a
/// critical one's with the danger bar, which stays.
pub fn message(b: &Breach) -> Message {
    let m = Message::new(
        if b.level == Level::Critical {
            Icon::CircleExclamationPoint
        } else {
            Icon::TriangleExclamationPoint
        },
        tr(name(b.kind)),
        sentence(b.kind, b.level, b.value, b.limit),
    );
    match b.level {
        Level::Critical => m.critical(),
        Level::Warning => m.tone(Tone::Warn),
    }
}

/// The test button's toast: shown now, whatever the quiet rules say, and
/// not remembered.
pub fn test(ui: &Rc<Ui>) -> Result<u64> {
    super::toasts::show(
        ui,
        Message::new(
            Icon::Bell,
            tr("Test alert"),
            tr("Alerts from VANTA show like this."),
        ),
    )
}

/// Why an alert was kept quiet, as the history says it.
pub fn why(w: Why) -> &'static str {
    match w {
        Why::Game => "Kept quiet: a game was playing.",
        Why::Recording => "Kept quiet: VANTA was recording.",
        Why::Fullscreen => "Kept quiet: a program filled the screen.",
        Why::Hours => "Kept quiet: in the quiet hours.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The processor's driver answers a moment after it is asked first: its
    /// alert had no row until VANTA started again.
    #[test]
    fn a_reading_that_comes_late_still_counts() {
        let mut found = Vec::new();
        assert!(!settled(&mut found, &[Kind::CpuLoad, Kind::Memory], 1));
        assert!(!settled(&mut found, &[Kind::CpuTemp, Kind::CpuLoad], 2));
        let there = [Kind::CpuTemp, Kind::CpuLoad, Kind::Memory];
        assert_eq!(found.len(), 3);
        assert!(there.iter().all(|k| found.contains(k)));
        assert!(settled(&mut found, &[Kind::CpuLoad], LOOKS_FOR), "enough");
        assert_eq!(found.len(), 3, "one missed once is not lost");
        assert!(settled(&mut Vec::new(), &Kind::ALL, 1), "all at once");
    }

    #[test]
    fn an_alert_says_its_reading_and_the_level_it_passed_with_units() {
        let b = Breach {
            kind: Kind::CpuTemp,
            level: Level::Warning,
            value: 86.4,
            limit: 80,
        };
        let m = message(&b);
        assert_eq!(m.title, "Processor temperature");
        assert_eq!(m.line, "It is at 86°C; its warning level is 80°C.");
        assert!(!m.critical);
        let crit = message(&Breach {
            kind: Kind::Memory,
            level: Level::Critical,
            value: 97.0,
            limit: 95,
        });
        assert!(crit.critical);
        assert_eq!(crit.line, "It is at 97%; its critical level is 95%.");
    }

    #[test]
    fn an_alert_is_never_cut() {
        for language in ["en", "ar"] {
            crate::i18n::set_language(language);
            for kind in Kind::ALL {
                for level in [Level::Warning, Level::Critical] {
                    let m = message(&Breach {
                        kind,
                        level,
                        value: 100.0,
                        limit: 100,
                    });
                    assert_eq!(super::super::toasts::cut(&m), None);
                }
            }
        }
        crate::i18n::set_language("en");
    }

    #[test]
    fn a_kind_reads_only_what_it_needs() {
        let n = needs(&[Kind::GpuTemp]);
        assert!(n.hardware.gpu.temp && !n.hardware.cpu && !n.cpu && !n.gpu && !n.memory);
        let all = needs(&Kind::ALL);
        assert!(all.cpu && all.gpu && all.memory && all.hardware.cpu);
        assert!(!all.frames && !all.processes && !all.network && !all.drives);
    }
}
