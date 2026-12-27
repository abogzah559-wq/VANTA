//! General's "Backup" and "Optional components" (`07` P8), in the app
//! itself: a data folder of the test's own, the settings window off the
//! screen. The file dialogs, the restart and the driver's setup are
//! stand-ins ([`general_backup::use_fake`], [`general_parts::use_fake`]):
//! nothing is asked for, started or installed.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta::backup;
use vanta::file_dialog::Owner;
use vanta::home::general_parts::{Driver, Installed};
use vanta::home::settings::{Content, Place, SettingsWindow};
use vanta::home::{aesthetics, general, general_backup, general_parts, pages, toasts, App};
use vanta::i18n::tr;
use vanta::shell_guard::TESTED_BUILDS;
use vanta_core::settings::Settings;
use vanta_ui::layout::{Direction, NodeId};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Access, Checked, Role};

const VK_SPACE: u16 = 0x20;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// The dialogs and the restart.
#[derive(Default)]
struct World {
    /// What a dialog gives (none: it was left).
    chosen: Mutex<Option<PathBuf>>,
    offered: Mutex<Vec<String>>,
    shown: Mutex<Vec<PathBuf>>,
    starts: AtomicUsize,
}

impl general_backup::Files for World {
    fn save_as(&self, name: &str, _: Option<Owner>) -> Option<PathBuf> {
        self.offered.lock().unwrap().push(name.to_owned());
        self.chosen.lock().unwrap().clone()
    }

    fn choose(&self, _: Option<Owner>) -> Option<PathBuf> {
        self.chosen.lock().unwrap().clone()
    }

    fn show(&self, file: &Path) {
        self.shown.lock().unwrap().push(file.to_owned());
    }

    fn start_again(&self) {
        self.starts.fetch_add(1, Ordering::SeqCst);
    }
}

/// The driver and its setup.
#[derive(Default)]
struct Setup {
    there: AtomicBool,
    /// What the setup ends with (none: done).
    ends: Mutex<Option<Installed>>,
    /// It waits here while true.
    held: AtomicBool,
    runs: AtomicUsize,
}

impl Driver for Setup {
    fn there(&self) -> bool {
        self.there.load(Ordering::SeqCst)
    }

    fn install(&self) -> Installed {
        self.runs.fetch_add(1, Ordering::SeqCst);
        while self.held.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let how = self.ends.lock().unwrap().unwrap_or(Installed::Done);
        if how == Installed::Done {
            self.there.store(true, Ordering::SeqCst);
        }
        how
    }
}

/// The app with the General page open, in a data folder of its own
/// (`VANTA_DATA_DIR`), while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    app: Rc<App>,
    ui: Rc<Ui>,
    s: SettingsWindow,
    world: Arc<World>,
    setup: Arc<Setup>,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings, &Setup)) -> Lab {
        Self::with(what, general::content(), change)
    }

    fn with(what: &str, content: Content, change: impl FnOnce(&mut Settings, &Setup)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-backup-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let world = Arc::new(World::default());
        general_backup::use_fake(Some(Arc::clone(&world) as Arc<dyn general_backup::Files>));
        let setup = Arc::new(Setup::default());
        general_parts::use_fake(Some(Arc::clone(&setup) as Arc<dyn Driver>));
        let mut s = Settings::default();
        s.language = "en".into();
        s.appearance = "dark".into();
        change(&mut s, &setup);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        vanta::i18n::set_language(&s.language);
        App::start(content, Duration::from_secs(30)).unwrap();
        let app = App::running().unwrap();
        app.set_settings_position(common::offscreen());
        app.open_settings().unwrap();
        let ui = app.ui().unwrap();
        ui.motion().force_reduced(Some(true));
        let s = app.settings().unwrap();
        s.choose(pages::general()).unwrap();
        settle(&ui);
        wait(&ui, 200);
        Lab {
            dir,
            before,
            app,
            ui,
            s,
            world,
            setup,
        }
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }

    fn choose(&self, file: Option<&Path>) {
        *self.world.chosen.lock().unwrap() = file.map(Path::to_owned);
    }

    fn access(&self) -> Vec<Access> {
        self.s
            .view()
            .snapshot()
            .expect("the page is shown")
            .elements
            .into_iter()
            .map(|e| e.access)
            .collect()
    }

    fn element(&self, role: Role, name: &str) -> Access {
        self.find(role, name)
            .unwrap_or_else(|| panic!("no {role:?} named {name}"))
    }

    fn find(&self, role: Role, name: &str) -> Option<Access> {
        self.access()
            .into_iter()
            .find(|a| a.role == role && a.name == name)
    }

    fn node(&self, role: Role, name: &str) -> NodeId {
        self.element(role, name).node
    }

    /// Whether `text` is said anywhere on the page.
    fn says(&self, text: &str) -> bool {
        self.access()
            .iter()
            .any(|a| a.name.contains(text) || a.description.contains(text))
    }

    fn until(&self, what: &str, done: impl Fn(&Lab) -> bool) {
        let done = self
            .ui
            .run_until(|| done(self), Duration::from_secs(5))
            .unwrap();
        let all: Vec<_> = self
            .access()
            .into_iter()
            .map(|a| (a.name, a.description))
            .collect();
        assert!(done, "never {what}: {all:?}");
        settle(&self.ui);
        wait(&self.ui, 100);
    }

    fn until_said(&self, text: &str) {
        self.until(text, |lab| lab.says(text));
    }

    fn focused(&self) -> Option<String> {
        let on = self.s.window().focused()?;
        self.access()
            .into_iter()
            .find(|a| a.node == on)
            .map(|a| a.name)
    }

    fn key(&self, vk: u16) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
        let hwnd = self.s.window().hwnd().unwrap();
        // SAFETY: messages to this thread's window.
        unsafe {
            for (msg, bits) in [(WM_KEYDOWN, 1_u32), (WM_KEYUP, 0xC000_0001)] {
                SendMessageW(
                    hwnd,
                    msg,
                    Some(WPARAM(usize::from(vk))),
                    Some(LPARAM(bits as i32 as isize)),
                );
            }
        }
        wait(&self.ui, 150);
        settle(&self.ui);
    }

    fn press(&self, role: Role, name: &str, vk: u16) {
        self.s
            .window()
            .focus(Some(self.node(role, name)), Some(true));
        settle(&self.ui);
        self.key(vk);
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.setup.held.store(false, Ordering::SeqCst);
        self.app.quit();
        self.app.end();
        general_backup::use_fake(None);
        general_parts::use_fake(None);
        vanta::sensors::use_driver(false);
        vanta::i18n::set_language("en");
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_backup_is_saved_and_brought_back() {
    let _only = common::exclusive();
    let lab = Lab::new("round", |s, _| s.vanta_bar = false);
    let file = lab.dir.join("mine.vanta");

    // The dialog left: nothing is written, nothing went wrong.
    lab.press(Role::Button, tr("Save…"), VK_RETURN);
    wait(&lab.ui, 200);
    let offered = lab.world.offered.lock().unwrap().clone();
    assert_eq!(offered.len(), 1);
    assert!(offered[0].starts_with("VANTA-backup-") && offered[0].ends_with(".vanta"));
    assert!(lab.world.shown.lock().unwrap().is_empty());

    lab.choose(Some(&file));
    lab.key(VK_RETURN);
    lab.until("shown", |lab| !lab.world.shown.lock().unwrap().is_empty());
    assert_eq!(
        *lab.world.shown.lock().unwrap(),
        std::slice::from_ref(&file)
    );
    assert!(backup::read_from(&file).is_ok());

    // Something else is chosen since; the backup is asked about first.
    let mut now = lab.stored();
    now.language = "ar".into();
    vanta_core::settings::persist_settings(&lab.dir, &now).unwrap();
    lab.press(Role::Button, tr("Choose a file…"), VK_RETURN);
    lab.until_said(tr("Restore this backup?"));
    assert!(lab.says("It was made on"));
    lab.key(VK_ESCAPE);
    lab.until("closed", |lab| !lab.says(tr("Restore this backup?")));
    assert_eq!(lab.focused().as_deref(), Some(tr("Choose a file…")));
    assert_eq!(lab.world.starts.load(Ordering::SeqCst), 0);
    assert!(!lab.dir.join("restore-pending").exists());

    lab.key(VK_RETURN);
    lab.until_said(tr("Restore this backup?"));
    lab.press(Role::Button, tr("Restore and restart"), VK_RETURN);
    lab.until("started again", |lab| {
        lab.world.starts.load(Ordering::SeqCst) == 1
    });
    // The next start takes it in; what was chosen before it is kept.
    assert_eq!(lab.stored().language, "ar");
    let restored = backup::take_staged(&lab.dir).unwrap();
    assert!(restored.undo);
    assert_eq!(lab.stored().language, "en");

    // And undone the same way.
    general_backup::restored(&lab.app, &restored).unwrap();
    backup::undo_restore().unwrap();
    let undone = backup::take_staged(&lab.dir).unwrap();
    assert!(!undone.undo);
    assert_eq!(lab.stored().language, "ar");
    toasts::let_go();
}

/// The settings window closed over the question: the next window does not
/// ask it again.
#[test]
fn a_question_goes_with_its_window() {
    let _only = common::exclusive();
    let lab = Lab::new("asked", |_, _| {});
    let file = lab.dir.join("mine.vanta");
    lab.choose(Some(&file));
    lab.press(Role::Button, tr("Save…"), VK_RETURN);
    lab.until("shown", |lab| !lab.world.shown.lock().unwrap().is_empty());
    lab.press(Role::Button, tr("Choose a file…"), VK_RETURN);
    lab.until_said(tr("Restore this backup?"));
    lab.s.window().close();
    wait(&lab.ui, 100);

    let next = SettingsWindow::new(
        &lab.ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: pages::general(),
            collapsed: false,
        },
        general::content(),
    )
    .unwrap();
    next.window().show(false);
    settle(&lab.ui);
    wait(&lab.ui, 300);
    let says = |text: &str| {
        let all = next.view().snapshot().expect("the page is shown").elements;
        all.iter()
            .any(|e| e.access.name.contains(text) || e.access.description.contains(text))
    };
    assert!(says(tr("Choose a file…")), "the page is there");
    assert!(!says(tr("Restore this backup?")), "not asked again");
    next.window().close();
    wait(&lab.ui, 100);
}

#[test]
fn a_file_that_is_no_backup_says_so() {
    let _only = common::exclusive();
    let lab = Lab::new("other", |_, _| {});
    let file = lab.dir.join("other.vanta");
    std::fs::write(&file, "not a backup").unwrap();
    lab.choose(Some(&file));
    lab.press(Role::Button, tr("Choose a file…"), VK_RETURN);
    lab.until_said(tr("This file is not a VANTA backup."));
    assert!(!lab.says(tr("Restore this backup?")));

    // A folder that is not there: the row that saves says so, alone.
    lab.choose(Some(&lab.dir.join("nowhere").join("x.vanta")));
    lab.press(Role::Button, tr("Save…"), VK_RETURN);
    lab.until_said(tr("The file could not be read or written."));
    assert!(!lab.says(tr("This file is not a VANTA backup.")));
}

#[test]
fn the_processors_readings_bring_their_driver() {
    let _only = common::exclusive();
    let lab = Lab::new("driver", |_, _| {});
    let name = tr(general_parts::PROCESSOR);
    let checked = |lab: &Lab| lab.element(Role::Switch, name).checked;
    assert_eq!(checked(&lab), Some(Checked::Off));
    assert!(lab.says("Turning this on installs PawnIO"));

    // It says what is on its way; another press changes nothing.
    lab.setup.held.store(true, Ordering::SeqCst);
    lab.press(Role::Switch, name, VK_SPACE);
    lab.until_said(tr("Installing PawnIO…"));
    lab.key(VK_SPACE);
    assert_eq!(checked(&lab), Some(Checked::On));
    // A no to the prompt is an answer: back off, nothing failed.
    *lab.setup.ends.lock().unwrap() = Some(Installed::Declined);
    lab.setup.held.store(false, Ordering::SeqCst);
    lab.until("off", |lab| checked(lab) == Some(Checked::Off));
    let failed = tr("PawnIO was not installed. Try again.");
    assert!(!lab.says(failed));
    assert!(!lab.stored().cpu_driver);

    *lab.setup.ends.lock().unwrap() = Some(Installed::Failed);
    lab.key(VK_SPACE);
    lab.until_said(failed);
    assert_eq!(checked(&lab), Some(Checked::Off));

    *lab.setup.ends.lock().unwrap() = None;
    lab.key(VK_SPACE);
    lab.until("on", |lab| lab.stored().cpu_driver);
    assert_eq!(checked(&lab), Some(Checked::On));
    assert!(!lab.says(failed));
    assert!(vanta::sensors::driver_used());
    assert_eq!(lab.setup.runs.load(Ordering::SeqCst), 3);

    // Off and on again: the driver stays, no setup runs.
    lab.key(VK_SPACE);
    lab.until("off", |lab| !lab.stored().cpu_driver);
    assert!(lab.says("a small driver on this PC"));
    assert!(!vanta::sensors::driver_used());
    lab.key(VK_SPACE);
    lab.until("on", |lab| lab.stored().cpu_driver);
    assert_eq!(lab.setup.runs.load(Ordering::SeqCst), 3);
}

/// Wanted, but the driver was taken away (Windows' own list of apps): the
/// switch says what is so, and turning it on brings it again.
#[test]
fn a_driver_taken_away_is_brought_again() {
    let _only = common::exclusive();
    let lab = Lab::new("gone", |s, _| s.cpu_driver = true);
    let name = tr(general_parts::PROCESSOR);
    assert_eq!(lab.element(Role::Switch, name).checked, Some(Checked::Off));
    lab.press(Role::Switch, name, VK_SPACE);
    lab.until("on", |lab| {
        lab.element(Role::Switch, name).checked == Some(Checked::On)
            && lab.setup.there.load(Ordering::SeqCst)
    });
    assert_eq!(lab.setup.runs.load(Ordering::SeqCst), 1);
}

#[test]
fn the_experimental_styling_is_found_in_aesthetics() {
    let _only = common::exclusive();
    let both: Content = Rc::new(|b, frames, index| {
        general::content()(b, frames, index)?;
        aesthetics::content()(b, frames, index)
    });
    // As on a Windows it is offered on, then on one it is not.
    std::env::set_var("TZT_RIG_FAKE_BUILD", TESTED_BUILDS[0].to_string());
    let lab = Lab::with("styling", Rc::clone(&both), |_, _| {});
    lab.press(Role::Button, tr("Experimental Explorer styling"), VK_RETURN);
    lab.until("in Aesthetics", |lab| {
        lab.find(Role::Switch, tr("Experimental Explorer styling"))
            .is_some()
    });
    assert_eq!(
        lab.focused().as_deref(),
        Some(tr("Experimental Explorer styling"))
    );
    drop(lab);

    // There the row leads to why, in view: it did nothing.
    std::env::set_var("TZT_RIG_FAKE_BUILD", "22631");
    let lab = Lab::with("styling", both, |_, _| {});
    lab.press(Role::Button, tr("Experimental Explorer styling"), VK_RETURN);
    lab.until("why it is not offered", |lab| {
        let snapshot = lab.s.view().snapshot().unwrap();
        let why = snapshot
            .elements
            .iter()
            .find(|e| e.access.name.contains("(build 22631)"));
        why.is_some_and(|e| e.shows())
    });
    std::env::remove_var("TZT_RIG_FAKE_BUILD");
}

/// The page's pictures, in `VANTA_SHOTS`: run with `cargo test -p vanta
/// --test backup backup_shots -- --ignored`.
/// The palette takes the focus to a row's switch; the row shows whole all
/// the same, its caption with it.
#[test]
fn a_jump_shows_the_whole_row() {
    let _only = common::exclusive();
    let lab = Lab::new("jump", |_, _| {});
    let (i, row) = lab
        .s
        .with_index(|index| {
            let i = index.named(general_parts::PROCESSOR, general_parts::PAGE)?;
            Some((i, index.get(i)?.at.row))
        })
        .unwrap();
    let (_, height) = lab.s.window().size();
    let bottom = || {
        lab.s
            .view()
            .with_tree(|t| t.absolute(row))
            .map(|r| r.y + r.h)
            .unwrap()
    };
    assert!(bottom() > height, "it showed before the jump");
    lab.s.jump(i).unwrap();
    wait(&lab.ui, 600);
    assert!(bottom() <= height, "{} of {height}", bottom());
}

#[test]
#[ignore = "writes pictures; run by hand"]
fn backup_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = Lab::new(&look, |s, _| {
        s.language = language.into();
        s.appearance = theme.into();
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    let styling = tr("Experimental Explorer styling");
    let processor = tr(general_parts::PROCESSOR);
    // Its last row brought into sight by the keyboard.
    lab.s
        .window()
        .focus(Some(lab.node(Role::Button, styling)), Some(true));
    write("parts-off");
    lab.setup.held.store(true, Ordering::SeqCst);
    lab.press(Role::Switch, processor, VK_SPACE);
    write("parts-installing");
    *lab.setup.ends.lock().unwrap() = Some(Installed::Failed);
    lab.setup.held.store(false, Ordering::SeqCst);
    lab.until_said(tr("PawnIO was not installed. Try again."));
    write("parts-failed");
    *lab.setup.ends.lock().unwrap() = None;
    lab.key(VK_SPACE);
    lab.until("on", |lab| lab.stored().cpu_driver);
    write("parts-on");

    let file = lab.dir.join("mine.vanta");
    lab.choose(Some(&file));
    lab.press(Role::Button, tr("Save…"), VK_RETURN);
    lab.until("shown", |lab| !lab.world.shown.lock().unwrap().is_empty());
    write("backup");
    lab.press(Role::Button, tr("Choose a file…"), VK_RETURN);
    lab.until_said(tr("Restore this backup?"));
    write("ask");
    lab.key(VK_ESCAPE);
    std::fs::write(&file, "x").unwrap();
    lab.press(Role::Button, tr("Choose a file…"), VK_RETURN);
    lab.until_said(tr("This file is not a VANTA backup."));
    write("not-a-backup");
    // The toast after the restart.
    let restored = backup::Restored {
        made: "2026-12-05".into(),
        undo: true,
        ..backup::Restored::default()
    };
    general_backup::restored(&lab.app, &restored).unwrap();
    wait(&lab.ui, 600);
    let host = toasts::host_window().unwrap().hwnd().unwrap();
    for popup in common::owned(host) {
        let image = common::capture(popup, false).unwrap();
        std::fs::write(format!("{dir}/toast-{look}.bmp"), image.bmp()).unwrap();
    }
}
