//! The Alerts page (`07` P6) and what raises the alerts, with the machine
//! stood in for ([`vanta::home::alert_watch::use_fake`]): the readings it
//! has and what goes on now are given, and readings are fed as the
//! readings' thread would bring them; nothing reads a sensor. A data
//! folder of its own; the page in a window of its own, off the screen.
//! The toasts show on the main screen, as they do for the user.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use vanta::home::alert_watch::{self, Fake};
use vanta::home::settings::{Place, SettingsWindow};
use vanta::home::{alerts, pages, toasts};
use vanta::i18n::tr;
use vanta_core::alerts::{Kind, Level, Now, Seen, Why};
use vanta_core::settings::Settings;
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Access, Checked, Role};

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

const PAGE: &str = "Alerts";
const MASTER: &str = "VANTA's alerts";
const VK_SPACE: u16 = 0x20;
const VK_RIGHT: u16 = 0x27;

/// Noon, nothing in front.
fn calm() -> Now {
    Now {
        minute: 12 * 60,
        ..Now::default()
    }
}

/// A data folder of the test's own (`VANTA_DATA_DIR`) and the stand-in
/// for the machine while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
}

impl Lab {
    fn new(what: &str, fake: Fake) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-alerts-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        alert_watch::use_fake(Some(fake));
        Lab { dir, before }
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }

    fn save(&self, change: impl FnOnce(&mut Settings)) {
        let mut s = self.stored();
        change(&mut s);
        vanta_core::settings::persist_settings(&self.dir, &s).unwrap();
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        toasts::let_go();
        alert_watch::use_fake(None);
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The page in a window of its own, off the screen.
fn page(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> SettingsWindow {
    let s = SettingsWindow::at_scale(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::index_of(PAGE).unwrap(),
            collapsed: false,
        },
        alerts::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    let view = s.view().clone();
    let shown = ui
        .run_until(
            move || {
                view.snapshot()
                    .is_some_and(|snap| snap.elements.iter().any(|e| e.access.name == tr(MASTER)))
            },
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(shown, "the page is built");
    settle(ui);
    s
}

/// What a row says is read whole in both languages, however long.
#[test]
fn no_caption_is_cut() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (language, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        let _lab = Lab::new(language, Fake::default());
        vanta::i18n::set_language(language);
        let s = page(&ui, Theme::Dark, direction);
        let at = pages::index_of(PAGE).unwrap();
        let cut = common::cut_texts(&ui, || s.frame(at).unwrap().scroll().clone());
        s.window().close();
        assert!(cut.is_empty(), "{language}: {cut:#?}");
    }
    vanta::i18n::set_language("en");
}

/// What `s` tells assistive technology.
fn access(s: &SettingsWindow) -> Vec<Access> {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .map(|e| e.access)
        .collect()
}

/// The element of `role` named `name`.
fn element(s: &SettingsWindow, role: Role, name: &str) -> Access {
    access(s)
        .into_iter()
        .find(|a| a.role == role && a.name == tr(name))
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
}

fn named(s: &SettingsWindow, name: &str) -> bool {
    access(s).iter().any(|a| a.name == name)
}

/// `vk` pressed on the window, as a keyboard does.
fn key(s: &SettingsWindow, vk: u16) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let hwnd = s.window().hwnd().unwrap();
    // SAFETY: messages to this thread's window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(vk))),
            Some(LPARAM(1)),
        );
        SendMessageW(
            hwnd,
            WM_KEYUP,
            Some(WPARAM(usize::from(vk))),
            Some(LPARAM(0xC000_0001_u32 as isize)),
        );
    }
}

/// Space on the element of `role` named `name`, focused first.
fn press(ui: &Rc<Ui>, s: &SettingsWindow, role: Role, name: &str) {
    s.window()
        .focus(Some(element(s, role, name).node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 150);
    settle(ui);
}

/// The wheel turned by `delta` over the page.
fn wheel(s: &SettingsWindow, delta: i16) {
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_MOUSEWHEEL};
    let (w, h) = s.window().size();
    let scale = s.window().scale();
    let hwnd = s.window().hwnd().unwrap();
    let mut p = POINT {
        x: (w * 0.6 * scale) as i32,
        y: (h * 0.7 * scale) as i32,
    };
    // SAFETY: a point of this thread's window to the screen's; a message
    // to the window.
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut p);
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(WPARAM((delta as u16 as usize) << 16)),
            Some(LPARAM(
                ((p.y as u16 as isize) << 16) | (p.x as u16 as isize),
            )),
        );
    }
}

fn on(s: &SettingsWindow, name: &str) -> bool {
    element(s, Role::Switch, name).checked == Some(Checked::On)
}

fn enabled(s: &SettingsWindow, role: Role, name: &str) -> bool {
    element(s, role, name).enabled
}

#[test]
fn only_the_readings_this_machine_has_get_a_row() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new(
        "rows",
        Fake {
            present: vec![Kind::CpuLoad, Kind::Memory],
            now: calm(),
        },
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert!(on(&s, MASTER));
    // The loads are off until turned on; there is no temperature here.
    assert!(!on(&s, "Processor load"));
    assert!(!on(&s, "Memory in use"));
    for gone in [
        "Processor temperature",
        "Graphics card temperature",
        "Graphics card load",
    ] {
        assert!(!named(&s, tr(gone)), "{gone} has no row");
    }
    // Each row's two levels, on one slider, and what they are.
    let thumbs: Vec<Access> = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Slider)
        .collect();
    assert_eq!(thumbs.len(), 4);
    assert_eq!(thumbs[0].name, tr("Warning level"));
    assert_eq!(thumbs[0].value.as_deref(), Some("80%"));
    assert_eq!(thumbs[1].name, tr("Critical level"));
    assert_eq!(thumbs[1].value.as_deref(), Some("95%"));
    // Off, a kind's levels are greyed out.
    assert!(!thumbs[0].enabled);
    assert!(named(&s, "No alerts yet"));
}

#[test]
fn switches_are_saved_and_grey_out_what_depends_on_them() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(
        "switches",
        Fake {
            present: Kind::ALL.to_vec(),
            now: calm(),
        },
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert!(on(&s, "Processor temperature") && on(&s, "Graphics card temperature"));

    // A load turned on: saved, its levels live.
    press(&ui, &s, Role::Switch, "Processor load");
    assert!(lab.stored().alert_kinds.iter().any(|k| k == "cpu_load"));
    let thumbs: Vec<Access> = access(&s)
        .into_iter()
        .filter(|a| a.role == Role::Slider)
        .collect();
    assert_eq!(thumbs.len(), 10);
    assert!(thumbs[4].enabled, "the processor load's levels are live");

    // The master switch off: saved; all but itself greyed out.
    press(&ui, &s, Role::Switch, MASTER);
    assert!(!lab.stored().notifications);
    assert!(!enabled(&s, Role::Switch, "Processor temperature"));
    assert!(!enabled(&s, Role::Switch, "While a game plays"));
    assert!(!enabled(&s, Role::Button, "Show now"));
    assert!(access(&s)
        .iter()
        .filter(|a| a.role == Role::Slider)
        .all(|a| !a.enabled));
    press(&ui, &s, Role::Switch, MASTER);
    assert!(lab.stored().notifications);
    assert!(enabled(&s, Role::Switch, "While a game plays"));

    // Quiet hours: their hours live only while they are on.
    let starts = |s: &SettingsWindow| {
        access(s)
            .into_iter()
            .find(|a| a.name == tr("Starts") && a.role != Role::Text)
            .expect("the start's choice")
            .enabled
    };
    assert!(!starts(&s));
    press(&ui, &s, Role::Switch, "Quiet hours");
    assert!(lab.stored().quiet_hours);
    assert!(starts(&s));

    // Critical alerts still show while any rule keeps alerts quiet.
    for rule in [
        "While a game plays",
        "While VANTA records",
        "While a program fills the screen",
        "Quiet hours",
    ] {
        assert!(enabled(&s, Role::Switch, "Critical alerts still show"));
        press(&ui, &s, Role::Switch, rule);
    }
    let st = lab.stored();
    assert!(!st.quiet_in_games && !st.quiet_while_recording && !st.quiet_fullscreen);
    assert!(!st.quiet_hours);
    assert!(!enabled(&s, Role::Switch, "Critical alerts still show"));
}

/// Two sliders moved one after the other at once: the first showed its new
/// level, and it was never saved.
#[test]
fn levels_moved_at_once_are_all_saved() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(
        "levels",
        Fake {
            present: Kind::ALL.to_vec(),
            now: calm(),
        },
    );
    lab.save(|s| {
        for kind in [Kind::CpuTemp, Kind::GpuTemp] {
            vanta_core::alerts::set_levels(s, kind, 80, 90);
        }
    });
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let thumbs = |s: &SettingsWindow| -> Vec<Access> {
        let all = access(s).into_iter();
        all.filter(|a| a.role == Role::Slider).collect()
    };
    let nodes = thumbs(&s);
    for thumb in [&nodes[0], &nodes[2]] {
        s.window().focus(Some(thumb.node), Some(true));
        key(&s, VK_RIGHT);
    }
    // An alert comes meanwhile: the page is built again, with them.
    alerts::history_changed();
    wait(&ui, 1500);
    settle(&ui);
    let stored = lab.stored();
    for (at, kind) in [(0, Kind::CpuTemp), (2, Kind::GpuTemp)] {
        assert_eq!(kind.levels(&stored).warn, Some(81), "{kind:?}");
        let shown = thumbs(&s)[at].value.clone().unwrap_or_default();
        assert!(shown.starts_with("81"), "{shown}");
    }
}

#[test]
fn an_alert_shows_or_waits_and_each_is_remembered() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(
        "feed",
        Fake {
            present: Kind::ALL.to_vec(),
            now: calm(),
        },
    );
    let ui = Ui::new().unwrap();
    let hot = Seen {
        cpu_temp: Some(92.0),
        ..Seen::default()
    };
    // Critical: a toast, which stays.
    assert!(alert_watch::feed(&ui, hot).unwrap());
    let toaster = toasts::toaster().expect("the toasts' window");
    assert_eq!(toaster.showing().len(), 1);
    assert!(toasts::showing());
    let history = vanta_core::alerts::history(&lab.dir);
    assert_eq!(history.len(), 1);
    assert_eq!(
        (history[0].kind.as_str(), history[0].level, history[0].quiet),
        ("cpu", Level::Critical, None)
    );
    // The same again at once: not repeated.
    assert!(!alert_watch::feed(&ui, hot).unwrap());
    assert_eq!(vanta_core::alerts::history(&lab.dir).len(), 1);

    // In a game a warning waits; a critical one still shows.
    alert_watch::use_fake(Some(Fake {
        present: Kind::ALL.to_vec(),
        now: Now {
            game: true,
            ..calm()
        },
    }));
    let warm = Seen {
        gpu_temp: Some(85.0),
        ..Seen::default()
    };
    assert!(!alert_watch::feed(&ui, warm).unwrap());
    assert!(alert_watch::feed(&ui, hot).unwrap());
    let history = vanta_core::alerts::history(&lab.dir);
    assert_eq!(history.len(), 3);
    assert_eq!(history[1].quiet, Some(Why::Game));
    assert_eq!(history[1].level, Level::Warning);
    assert_eq!(history[0].quiet, None);

    // Off, nothing comes.
    lab.save(|s| s.notifications = false);
    alert_watch::use_fake(Some(Fake {
        present: Kind::ALL.to_vec(),
        now: calm(),
    }));
    assert!(!alert_watch::feed(&ui, hot).unwrap());
    assert_eq!(vanta_core::alerts::history(&lab.dir).len(), 3);
    lab.save(|s| s.notifications = true);

    // The page lists them, the newest first, and forgets them.
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let rows: Vec<Access> = access(&s)
        .into_iter()
        .filter(|a| a.name.starts_with("Processor temperature:") || a.name.starts_with("Graphics"))
        .filter(|a| a.role != Role::Switch)
        .collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[1].name, "Graphics card temperature: 85°C");
    assert!(rows[1]
        .description
        .contains("Kept quiet: a game was playing."));
    assert!(rows[0].description.starts_with("Critical · Today, "));
    press(&ui, &s, Role::Button, "Clear list");
    wait(&ui, 300);
    settle(&ui);
    assert!(vanta_core::alerts::history(&lab.dir).is_empty());
    assert!(named(&s, "No alerts yet"));
}

/// What goes wrong away from the app's thread is said in a toast: those
/// notices once went to a list nothing drew.
#[test]
fn what_went_wrong_on_another_thread_is_said_in_a_toast() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let woken = Arc::new(AtomicUsize::new(0));
    toasts::follow({
        let woken = Arc::clone(&woken);
        move || {
            woken.fetch_add(1, Ordering::SeqCst);
        }
    });
    std::thread::spawn(|| toasts::say("Report not saved", "The disk is full"))
        .join()
        .unwrap();
    assert_eq!(woken.load(Ordering::SeqCst), 1, "the app's thread is woken");
    assert!(!toasts::showing(), "nothing shows from another thread");

    assert!(toasts::arrived(&|| Ok(Rc::clone(&ui))).unwrap());
    assert_eq!(toasts::toaster().expect("the toasts").showing().len(), 1);
    // Said once; with nothing said no UI is made.
    let none = toasts::arrived(&|| panic!("nothing was said")).unwrap();
    assert!(!none);
    toasts::let_go();
    toasts::follow(|| ());
}

#[test]
fn the_test_button_shows_a_toast_and_remembers_nothing() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(
        "test",
        Fake {
            present: vec![Kind::CpuLoad, Kind::Memory],
            now: Now {
                game: true,
                ..calm()
            },
        },
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    press(&ui, &s, Role::Button, "Show now");
    let toaster = toasts::toaster().expect("the toasts' window");
    assert_eq!(toaster.showing().len(), 1);
    assert!(vanta_core::alerts::history(&lab.dir).is_empty());
    // The repeats' choice is saved.
    assert_eq!(lab.stored().alert_cooldown_secs, 60);
}

#[test]
#[ignore = "pictures for the design review: VANTA_SHOTS=<folder>"]
fn alerts_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let ui = Ui::new().unwrap();
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        for theme in [Theme::Dark, Theme::Light] {
            let look = if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            };
            let lab = Lab::new(
                "shots",
                Fake {
                    present: Kind::ALL.to_vec(),
                    now: Now {
                        game: true,
                        ..calm()
                    },
                },
            );
            lab.save(|s| s.quiet_hours = true);
            // A few alerts given: a critical one shown, a warning kept
            // quiet in a game.
            let now = chrono::Utc::now().timestamp();
            for (kind, level, value, limit, quiet, ago) in [
                (
                    Kind::GpuTemp,
                    Level::Warning,
                    84.0,
                    80,
                    Some(Why::Game),
                    7200,
                ),
                (Kind::CpuTemp, Level::Critical, 93.0, 90, None, 60),
            ] {
                let b = vanta_core::alerts::Breach {
                    kind,
                    level,
                    value,
                    limit,
                };
                vanta_core::alerts::remember(
                    &lab.dir,
                    vanta_core::alerts::Given::new(&b, now - ago, quiet),
                )
                .unwrap();
            }
            let s = page(&ui, theme, direction);
            let shot = |name: &str| {
                wait(&ui, 300);
                settle(&ui);
                let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
                std::fs::write(
                    out.join(format!("alerts-{name}-{lang}-{look}.bmp")),
                    image.bmp(),
                )
                .unwrap();
            };
            shot("page");
            // The rest of the page, scrolled down by the wheel.
            for part in ["quiet", "history"] {
                wheel(&s, -900);
                shot(part);
            }
            // The toasts: the test, a critical one, a warning.
            alert_watch::test(&ui).unwrap();
            let hot = Seen {
                cpu_temp: Some(93.0),
                ..Seen::default()
            };
            alert_watch::feed(&ui, hot).unwrap();
            alert_watch::use_fake(Some(Fake {
                present: Kind::ALL.to_vec(),
                now: calm(),
            }));
            let warm = Seen {
                gpu_temp: Some(84.0),
                ..Seen::default()
            };
            alert_watch::feed(&ui, warm).unwrap();
            wait(&ui, 600);
            settle(&ui);
            let host = toasts::host_window().unwrap().hwnd().unwrap();
            for (i, popup) in common::owned(host).into_iter().enumerate() {
                let image = common::capture(popup, false).unwrap();
                std::fs::write(
                    out.join(format!("alerts-toasts{}-{lang}-{look}.bmp", i + 1)),
                    image.bmp(),
                )
                .unwrap();
            }
            drop(s);
            drop(lab);
        }
    }
}
