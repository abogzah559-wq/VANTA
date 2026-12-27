//! General's "Start with Windows" and "Updates" (`07` P8), in the app
//! itself: a data folder of the test's own, the settings window off the
//! screen. The Task Scheduler, GitHub, the installer and the game in front
//! are stand-ins ([`starts::use_fake`], [`updates::use_fakes`]): nothing is
//! registered, asked for or started.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta::home::settings::SettingsWindow;
use vanta::home::{general, pages, starts, toasts, updates, App};
use vanta::i18n::tr;
use vanta::update_check::{CheckResult, UpdateInfo, APP_VERSION};
use vanta_core::settings::{Settings, UpdateChannel};
use vanta_ui::layout::NodeId;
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

/// Windows' side of "Start with Windows".
#[derive(Default)]
struct SignIn {
    on: AtomicBool,
    refuses: AtomicBool,
}

impl starts::Keeper for SignIn {
    fn starts(&self) -> Result<bool, String> {
        Ok(self.on.load(Ordering::SeqCst))
    }

    fn set(&self, on: bool) -> Result<(), String> {
        if self.refuses.load(Ordering::SeqCst) {
            return Err("access denied".into());
        }
        self.on.store(on, Ordering::SeqCst);
        Ok(())
    }
}

/// GitHub, the installer and the game in front.
#[derive(Default)]
struct World {
    /// The newest version there (none: this one).
    newest: Mutex<Option<String>>,
    /// What a look answers instead.
    fails: Mutex<Option<String>>,
    /// What a download answers instead.
    breaks: Mutex<Option<String>>,
    game: AtomicBool,
    /// A look waits here while true.
    slow: AtomicBool,
    /// A download waits here while true.
    held: AtomicBool,
    looks: AtomicUsize,
    downloads: AtomicUsize,
    installs: AtomicUsize,
    /// Windows does not start the installer.
    broken: AtomicBool,
    pages: Mutex<Vec<String>>,
    channels: Mutex<Vec<UpdateChannel>>,
}

const NOTES: &str = "## [9.9.9](https://x)\n\n### Highlights\n\n- **Replay** — the last minutes, always ready.\n\n### أبرز الجديد\n\n- **الإعادة** — آخر الدقائق جاهزة دائمًا.\n";

fn world() -> Arc<World> {
    let w = Arc::new(World::default());
    let (look, fetch, game, install, page) = (
        Arc::clone(&w),
        Arc::clone(&w),
        Arc::clone(&w),
        Arc::clone(&w),
        Arc::clone(&w),
    );
    updates::use_fakes(Some(updates::Fakes {
        look: Arc::new(move |channel| {
            look.looks.fetch_add(1, Ordering::SeqCst);
            look.channels.lock().unwrap().push(channel);
            while look.slow.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Some(e) = look.fails.lock().unwrap().clone() {
                return Err(e);
            }
            Ok(match look.newest.lock().unwrap().clone() {
                Some(version) => CheckResult::UpdateAvailable(UpdateInfo {
                    version,
                    notes: NOTES.into(),
                    url: "https://example.invalid/setup.exe".into(),
                    sha256: String::new(),
                }),
                None => CheckResult::UpToDate,
            })
        }),
        fetch: Arc::new(move |_, progress| {
            fetch.downloads.fetch_add(1, Ordering::SeqCst);
            while fetch.held.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(110));
                if !progress(12 << 20, 48 << 20) {
                    return Err("stopped".into());
                }
            }
            match fetch.breaks.lock().unwrap().clone() {
                Some(e) => Err(e),
                None => Ok(None),
            }
        }),
        game: Arc::new(move || game.game.load(Ordering::SeqCst)),
        install: Arc::new(move |_| {
            install.installs.fetch_add(1, Ordering::SeqCst);
            if install.broken.load(Ordering::SeqCst) {
                return Err("no such file".into());
            }
            Ok(())
        }),
        page: Arc::new(move |url| page.pages.lock().unwrap().push(url.to_owned())),
    }));
    w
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
    sign_in: Arc<SignIn>,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings, &World, &SignIn)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-updates-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let world = world();
        let sign_in = Arc::new(SignIn::default());
        starts::use_fake(Some(Arc::clone(&sign_in) as Arc<dyn starts::Keeper>));
        let mut s = Settings::default();
        s.language = "en".into();
        s.appearance = "dark".into();
        change(&mut s, &world, &sign_in);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        vanta::i18n::set_language(&s.language);
        App::start(general::content(), Duration::from_secs(30)).unwrap();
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
            sign_in,
        }
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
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

    fn until_said(&self, text: &str) {
        let done = self
            .ui
            .run_until(|| self.says(text), Duration::from_secs(5))
            .unwrap();
        let all: Vec<_> = self
            .access()
            .into_iter()
            .map(|a| (a.name, a.description))
            .collect();
        assert!(done, "the page never said {text:?}: {all:?}");
        settle(&self.ui);
        wait(&self.ui, 100);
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

    /// The daily look's time comes, on a thread as its own; `done` tells
    /// when it is over.
    fn a_day_passes(&self) {
        let alerter = self.app.alerter().unwrap();
        let over = Arc::new(AtomicBool::new(false));
        let theirs = Arc::clone(&over);
        std::thread::spawn(move || {
            updates::come(&*alerter);
            theirs.store(true, Ordering::SeqCst);
        });
        let done = self
            .ui
            .run_until(|| over.load(Ordering::SeqCst), Duration::from_secs(10))
            .unwrap();
        assert!(done);
        wait(&self.ui, 200);
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.world.held.store(false, Ordering::SeqCst);
        self.world.slow.store(false, Ordering::SeqCst);
        self.app.quit();
        self.app.end();
        updates::use_fakes(None);
        starts::use_fake(None);
        vanta::i18n::set_language("en");
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn windows_starts_vanta_as_the_switch_says() {
    let _only = common::exclusive();
    let lab = Lab::new("starts", |_, _, sign_in| {
        sign_in.on.store(true, Ordering::SeqCst);
    });
    let name = tr("Start with Windows");
    // As Windows has it, whatever VANTA's settings say.
    assert_eq!(lab.element(Role::Switch, name).checked, Some(Checked::On));
    lab.press(Role::Switch, name, VK_SPACE);
    wait(&lab.ui, 200);
    assert!(!lab.sign_in.on.load(Ordering::SeqCst));
    lab.key(VK_SPACE);
    wait(&lab.ui, 200);
    assert!(lab.sign_in.on.load(Ordering::SeqCst));
    assert!(lab.stored().autostart_enabled);

    // Refused: the switch goes back, and the row says why.
    lab.sign_in.refuses.store(true, Ordering::SeqCst);
    lab.key(VK_SPACE);
    wait(&lab.ui, 200);
    assert_eq!(lab.element(Role::Switch, name).checked, Some(Checked::On));
    let why = tr("Windows did not allow the change. Try again.");
    assert!(lab.says(why));
    lab.sign_in.refuses.store(false, Ordering::SeqCst);
    lab.key(VK_SPACE);
    wait(&lab.ui, 200);
    assert!(!lab.says(why));
    assert_eq!(lab.element(Role::Switch, name).checked, Some(Checked::Off));
}

#[test]
fn a_newer_version_comes_and_is_installed_when_asked() {
    let _only = common::exclusive();
    let lab = Lab::new("newer", |_, _, _| {});
    assert!(lab.says(&format!("VANTA {APP_VERSION}")));
    lab.until_said(tr("Not checked yet"));

    // This one is the newest.
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    lab.until_said("Today");
    assert_eq!(lab.world.looks.load(Ordering::SeqCst), 1);
    assert_eq!(lab.focused().as_deref(), Some(tr("Check now")));

    // A newer one: its bar, then its buttons, the keyboard with them.
    *lab.world.newest.lock().unwrap() = Some("9.9.9".into());
    lab.world.held.store(true, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said("Downloading VANTA 9.9.9");
    lab.until_said("12.0 of 48.0 MB");
    assert!(lab.find(Role::Button, tr("Check now")).is_none());
    lab.world.held.store(false, Ordering::SeqCst);
    lab.until_said("VANTA 9.9.9 is ready");
    assert_eq!(lab.focused().as_deref(), Some(tr("Install now")));

    // It cannot start: it stays ready, and says so.
    lab.world.broken.store(true, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(tr("The installer did not start. Try again."));
    // It starts: whether Windows lets it go on is the installer's to say.
    lab.world.broken.store(false, Ordering::SeqCst);
    lab.key(VK_RETURN);
    wait(&lab.ui, 200);
    assert_eq!(lab.world.installs.load(Ordering::SeqCst), 2);
    assert!(!lab.says(tr("The installer did not start. Try again.")));
    assert!(lab.says("VANTA 9.9.9 is ready"));

    // What it brings, and the way to all of it.
    lab.press(Role::Button, tr("What's new"), VK_RETURN);
    lab.until_said("What's new in VANTA 9.9.9");
    assert!(lab.says("The last minutes, always ready."));
    lab.press(Role::Button, tr("Every change on GitHub"), VK_RETURN);
    let pages = lab.world.pages.lock().unwrap().clone();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].ends_with("/releases/tag/v9.9.9"), "{pages:?}");
    lab.key(VK_ESCAPE);
    assert_eq!(
        lab.stored().last_seen_version,
        "",
        "not this version's news"
    );
}

#[test]
fn a_failure_says_what_to_do() {
    let _only = common::exclusive();
    let lab = Lab::new("fails", |_, world, _| {
        *world.fails.lock().unwrap() = Some("HTTP error: no route".into());
    });
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    lab.until_said(tr("GitHub could not be reached. Check your connection."));
    assert_eq!(lab.focused().as_deref(), Some(tr("Try again")));

    *lab.world.fails.lock().unwrap() = None;
    *lab.world.newest.lock().unwrap() = Some("9.9.9".into());
    *lab.world.breaks.lock().unwrap() =
        Some("Update refused: the download does not match the published checksum".into());
    lab.key(VK_RETURN);
    lab.until_said(tr("What came was not VANTA's own, so it was thrown away."));
    *lab.world.breaks.lock().unwrap() = Some("Read error: reset".into());
    lab.key(VK_RETURN);
    lab.until_said(tr("The download stopped before its end."));
    assert_eq!(lab.focused().as_deref(), Some(tr("Try again")));
    *lab.world.breaks.lock().unwrap() = None;
    lab.key(VK_RETURN);
    lab.until_said("VANTA 9.9.9 is ready");
}

#[test]
fn the_daily_look_gives_way_to_a_game_and_tells_of_a_version_once() {
    let _only = common::exclusive();
    let lab = Lab::new("daily", |s, world, _| {
        s.quiet_in_games = false;
        *world.newest.lock().unwrap() = Some("9.9.9".into());
        world.game.store(true, Ordering::SeqCst);
    });
    // A game in front: nothing is asked.
    lab.a_day_passes();
    assert_eq!(lab.world.looks.load(Ordering::SeqCst), 0);
    assert!(!toasts::showing());

    // One that comes during the download stops it.
    lab.world.game.store(false, Ordering::SeqCst);
    lab.world.held.store(true, Ordering::SeqCst);
    let world = Arc::clone(&lab.world);
    let starts = std::thread::spawn(move || {
        while world.downloads.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        world.game.store(true, Ordering::SeqCst);
    });
    lab.a_day_passes();
    starts.join().unwrap();
    assert!(matches!(updates::status(), updates::Status::Idle));
    assert!(!toasts::showing());
    assert!(lab.says("VANTA 9.9.9 is out"));

    // It left: the version comes and is told of.
    lab.world.game.store(false, Ordering::SeqCst);
    lab.world.held.store(false, Ordering::SeqCst);
    lab.a_day_passes();
    assert!(toasts::showing());
    assert!(lab.says("VANTA 9.9.9 is ready"));
    // The toast's button leads to it.
    lab.s.choose(0).unwrap();
    let toaster = toasts::toaster().unwrap();
    toaster.act(toaster.showing()[0]);
    wait(&lab.ui, 400);
    settle(&lab.ui);
    assert_eq!(lab.s.place().page, pages::general());
    assert_eq!(lab.focused().as_deref(), Some(tr("Install now")));

    // The next day, and after VANTA was started again, it is not told of
    // or fetched again.
    wait(&lab.ui, 400);
    let fetched = lab.world.downloads.load(Ordering::SeqCst);
    let world = Arc::clone(&lab.world);
    lab.a_day_passes();
    assert_eq!(world.downloads.load(Ordering::SeqCst), fetched);
    assert!(!toasts::showing());
}

/// A PC whose firewall blocks GitHub read "You're up to date · Today" each
/// day, for months.
#[test]
fn a_look_that_got_no_answer_does_not_say_up_to_date() {
    let _only = common::exclusive();
    let lab = Lab::new("blocked", |_, world, _| {
        *world.fails.lock().unwrap() = Some("HTTP error: no route".into());
    });
    lab.a_day_passes();
    assert_eq!(lab.world.looks.load(Ordering::SeqCst), 1);
    assert_eq!(updates::checked(), None);
    assert!(!lab.says(tr("You're up to date")));
    assert!(lab.says(tr("Not checked yet")));
    *lab.world.fails.lock().unwrap() = None;
    lab.a_day_passes();
    assert!(updates::checked().is_some());
    lab.until_said(tr("You're up to date"));
}

/// "Check now" while the daily look ran did nothing that showed.
#[test]
fn check_now_shows_the_daily_look_that_runs() {
    let _only = common::exclusive();
    let lab = Lab::new("joined", |_, world, _| {
        *world.fails.lock().unwrap() = Some("HTTP error: no route".into());
        world.slow.store(true, Ordering::SeqCst);
    });
    let alerter = lab.app.alerter().unwrap();
    let daily = std::thread::spawn(move || updates::come(&*alerter));
    let looks = || lab.world.looks.load(Ordering::SeqCst) == 1;
    assert!(lab.ui.run_until(looks, Duration::from_secs(5)).unwrap());
    assert!(!lab.says(tr("Checking for updates…")), "silent by itself");
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    lab.until_said(tr("Checking for updates…"));
    lab.world.slow.store(false, Ordering::SeqCst);
    lab.until_said(tr("GitHub could not be reached. Check your connection."));
    assert!(looks(), "one look for both");
    daily.join().unwrap();
}

#[test]
fn the_daily_look_is_a_setting_and_so_are_the_candidates() {
    let _only = common::exclusive();
    let lab = Lab::new("setting", |_, _, _| {});
    lab.app.follow_updates();
    assert!(updates::waiting(), "on from the start");
    let daily = tr("Check for updates every day");
    lab.press(Role::Switch, daily, VK_SPACE);
    assert!(!lab.stored().update_checks);
    assert!(!updates::waiting());
    lab.key(VK_SPACE);
    assert!(lab.stored().update_checks && updates::waiting());

    lab.press(Role::Switch, tr("Release candidates too"), VK_SPACE);
    assert_eq!(
        lab.stored().update_channel,
        UpdateChannel::ReleaseCandidates
    );
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    lab.until_said("Today");
    assert_eq!(
        *lab.world.channels.lock().unwrap(),
        [UpdateChannel::ReleaseCandidates]
    );
    // Off again, only what is released is asked for.
    lab.press(Role::Switch, tr("Release candidates too"), VK_SPACE);
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    let asked = |n: usize| lab.world.channels.lock().unwrap().len() == n;
    for _ in 0..50 {
        if asked(2) {
            break;
        }
        wait(&lab.ui, 100);
    }
    assert_eq!(
        *lab.world.channels.lock().unwrap(),
        [UpdateChannel::ReleaseCandidates, UpdateChannel::Stable]
    );
}

#[test]
fn what_is_new_opens_by_itself_once_after_an_update() {
    let _only = common::exclusive();
    // Started after an update, its window opens with the sheet.
    let lab = Lab::new("news", |_, _, _| vanta::home::general_updates::tell_news());
    let title = format!("What's new in VANTA {APP_VERSION}");
    lab.until_said(&title);
    assert_eq!(lab.focused().as_deref(), Some(tr("Close")));
    lab.key(VK_ESCAPE);
    wait(&lab.ui, 200);
    assert!(!lab.says(&title));
    assert_eq!(lab.stored().last_seen_version, APP_VERSION);

    // From its row, in Arabic too.
    lab.app.set_language("ar").unwrap();
    wait(&lab.ui, 300);
    let row = lab.node(Role::Button, tr("What's new"));
    lab.s.window().focus(Some(row), Some(true));
    lab.key(VK_RETURN);
    lab.until_said(APP_VERSION);
    let sheet = |lab: &Lab| {
        lab.access()
            .iter()
            .any(|a| a.role == Role::Dialog && a.name.contains(APP_VERSION))
    };
    assert!(sheet(&lab));
    // Closed, the keyboard is on the row again: Enter opens it again.
    lab.key(VK_ESCAPE);
    wait(&lab.ui, 400);
    assert!(!sheet(&lab));
    assert_eq!(lab.focused().as_deref(), Some(tr("What's new")));
    lab.key(VK_RETURN);
    wait(&lab.ui, 400);
    assert!(sheet(&lab));
}

/// The page's pictures, in `VANTA_SHOTS`: run with `cargo test -p vanta
/// --test updates updates_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn updates_shots() {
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
    let lab = Lab::new(&look, |s, _, sign_in| {
        s.language = language.into();
        s.appearance = theme.into();
        sign_in.on.store(true, Ordering::SeqCst);
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    write("top");
    // Its last row brought into sight by the keyboard, then its button.
    let last = lab.node(Role::Button, tr("What's new"));
    lab.s.window().focus(Some(last), Some(true));
    write("never");
    lab.press(Role::Button, tr("Check now"), VK_RETURN);
    lab.until_said(tr("You're up to date"));
    write("newest");
    *lab.world.fails.lock().unwrap() = Some("HTTP error: no route".into());
    lab.key(VK_RETURN);
    lab.until_said(tr("GitHub could not be reached. Check your connection."));
    write("failed");
    *lab.world.fails.lock().unwrap() = None;
    *lab.world.newest.lock().unwrap() = Some("0.2.0".into());
    lab.world.held.store(true, Ordering::SeqCst);
    lab.key(VK_RETURN);
    wait(&lab.ui, 600);
    write("coming");
    lab.world.held.store(false, Ordering::SeqCst);
    wait(&lab.ui, 600);
    write("ready");
    lab.press(Role::Button, tr("What's new"), VK_RETURN);
    write("sheet-next");
    lab.key(VK_ESCAPE);
    lab.world.broken.store(true, Ordering::SeqCst);
    lab.press(Role::Button, tr("Install now"), VK_RETURN);
    write("not-started");
    vanta::home::general_updates::tell_news();
    lab.app.rebuild().unwrap();
    write("sheet");
    lab.key(VK_ESCAPE);
    // The toast.
    toasts::show(&lab.ui, updates::message("0.2.0")).unwrap();
    wait(&lab.ui, 600);
    let host = toasts::host_window().unwrap().hwnd().unwrap();
    for popup in common::owned(host) {
        let image = common::capture(popup, false).unwrap();
        std::fs::write(format!("{dir}/toast-{look}.bmp"), image.bmp()).unwrap();
    }
    toasts::let_go();
}
