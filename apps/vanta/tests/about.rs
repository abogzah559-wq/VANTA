//! General's "Diagnostics" and "About" (`07` P8, `08` §5), in the app
//! itself: a data folder of the test's own, the settings window off the
//! screen. What opens a link, a folder or a check is a stand-in: nothing
//! is opened or started, and nothing goes to the network.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta::home::settings::SettingsWindow;
use vanta::home::{general, general_about, pages, self_test, App};
use vanta::i18n::{tr, trf};
use vanta_core::island::Page;
use vanta_core::settings::Settings;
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

/// What a stand-in was asked for, in order.
type Told<T> = Arc<Mutex<Vec<T>>>;

/// The app with the General page open, in a data folder of its own
/// (`VANTA_DATA_DIR`), while it lives; what was opened or started.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    app: Rc<App>,
    ui: Rc<Ui>,
    s: SettingsWindow,
    opened: Told<String>,
    shown: Told<PathBuf>,
    started: Told<Vec<String>>,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings, &std::path::Path)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-about-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let opened: Told<String> = Arc::default();
        let shown: Told<PathBuf> = Arc::default();
        let started: Told<Vec<String>> = Arc::default();
        let (o, h, r) = (
            Arc::clone(&opened),
            Arc::clone(&shown),
            Arc::clone(&started),
        );
        general_about::use_opener(Some(Arc::new(move |l| o.lock().unwrap().push(l.into()))));
        vanta::report::use_shower(Some(Arc::new(move |p| h.lock().unwrap().push(p.into()))));
        self_test::use_starter(Some(Arc::new(move |a| r.lock().unwrap().push(a.to_vec()))));
        let mut s = Settings::default();
        s.language = "en".into();
        s.appearance = "dark".into();
        change(&mut s, &dir);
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
            opened,
            shown,
            started,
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

    fn find(&self, role: Role, name: &str) -> Option<Access> {
        self.access()
            .into_iter()
            .find(|a| a.role == role && a.name == name)
    }

    fn node(&self, role: Role, name: &str) -> NodeId {
        self.find(role, name)
            .unwrap_or_else(|| panic!("no {role:?} named {name}"))
            .node
    }

    fn is_on(&self, name: &str) -> bool {
        self.find(Role::Switch, name)
            .unwrap_or_else(|| panic!("no switch {name}"))
            .checked
            == Some(Checked::On)
    }

    fn says(&self, text: &str) -> bool {
        self.access().iter().any(|a| {
            let value = a.value.as_deref().unwrap_or_default();
            [&a.name, &a.description, value]
                .iter()
                .any(|t| t.contains(text))
        })
    }

    fn until_said(&self, text: &str) {
        let said = self
            .ui
            .run_until(|| self.says(text), Duration::from_secs(5))
            .unwrap();
        assert!(said, "never said: {text}");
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

    fn opened(&self) -> Vec<String> {
        std::mem::take(&mut *self.opened.lock().unwrap())
    }

    /// Writes a shape by a maker who asks to be named, worn by an app.
    fn wears_a_credited_shape(dir: &std::path::Path) {
        use vanta::app_choice::{Choice, Choices, Cut, Shape, Source, Styled};
        let mut choices = Choices::default();
        choices.0.insert(
            "app".into(),
            Choice::Styled(Styled {
                source: Source::Library(Shape {
                    id: "test:mark".into(),
                    palette: false,
                    credit: Some(Box::new(vanta::iconify::Credit {
                        set: "Test Marks".into(),
                        author: "Test Author".into(),
                        author_url: "https://example.com/marks".into(),
                        licence: "CC BY 4.0".into(),
                        licence_url: "https://creativecommons.org/licenses/by/4.0/".into(),
                    })),
                }),
                style: Default::default(),
                size: None,
                cut: Cut::default(),
            }),
        );
        choices.save(dir).unwrap();
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.app.quit();
        self.app.end();
        general_about::use_opener(None);
        vanta::report::use_shower(None);
        self_test::use_starter(None);
        vanta::i18n::set_language("en");
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn about_names_the_version_its_pages_and_whose_work_it_is() {
    let _only = common::exclusive();
    let lab = Lab::new("credits", |_, dir| Lab::wears_a_credited_shape(dir));
    let version = trf("VANTA {}", &[&vanta::update_check::APP_VERSION]);
    assert!(lab.says(&version), "{version}");
    for (name, link) in [
        ("Website", "https://3zt.pages.dev"),
        ("Source code", "https://github.com/abogzah559-wq/VANTA"),
        ("Discord", "https://discord.gg/87m"),
    ] {
        lab.press(Role::Button, tr(name), VK_RETURN);
        assert_eq!(lab.opened(), [link]);
    }

    // The credits, over the window; each leads to its page.
    let row = tr("Credits and licences");
    lab.press(Role::Button, row, VK_RETURN);
    lab.until_said("RIGStats");
    assert_eq!(lab.focused().as_deref(), Some(tr("Close")));
    for c in general_about::CREDITS {
        assert!(lab.says(c.name) && lab.says(c.licence), "{}", c.name);
    }
    lab.press(Role::Button, "Lucide", VK_RETURN);
    assert_eq!(lab.opened(), ["https://lucide.dev"]);
    // A shape worn whose maker asks for it.
    assert!(lab.says("By Test Author"));
    lab.press(Role::Button, "Test Marks", VK_RETURN);
    assert_eq!(lab.opened(), ["https://example.com/marks"]);
    lab.press(Role::Button, tr("Every licence's text"), VK_RETURN);
    let notices = lab.opened();
    assert!(notices[0].ends_with("THIRD_PARTY.md") || notices[0].ends_with(".txt"));
    // Made again in another language, it stands.
    lab.app.set_language("ar").unwrap();
    lab.until_said("ما بدأ منه VANTA");
    lab.app.set_language("en").unwrap();
    lab.until_said("Where VANTA started from");
    lab.key(VK_ESCAPE);
    assert!(!lab.says("RIGStats"));
    assert_eq!(lab.focused().as_deref(), Some(row));
}

#[test]
fn a_connections_switch_is_the_option_itself() {
    let _only = common::exclusive();
    let lab = Lab::new("connections", |s, _| {
        s.weather.on = false;
    });
    let [github, meteo, iconify, discord] =
        general_about::Connection::ALL.map(general_about::Connection::name);
    for c in general_about::Connection::ALL {
        for host in c.hosts() {
            assert!(lab.says(host), "{host}");
        }
    }
    // Updates: its own row on the page follows, and the other way round.
    assert!(lab.is_on(github));
    lab.press(Role::Switch, github, VK_SPACE);
    assert!(!lab.stored().update_checks);
    assert!(!lab.is_on("Check for updates every day"));
    lab.press(Role::Switch, "Check for updates every day", VK_SPACE);
    assert!(lab.stored().update_checks && lab.is_on(github));

    assert!(!lab.is_on(meteo));
    lab.press(Role::Switch, meteo, VK_SPACE);
    assert!(lab.stored().weather.on && lab.is_on(meteo));
    lab.press(Role::Switch, meteo, VK_SPACE);
    assert!(!lab.stored().weather.on);

    // The island's page of Discord is what goes there.
    assert!(lab.is_on(discord));
    lab.press(Role::Switch, discord, VK_SPACE);
    assert_eq!(lab.stored().island.shown(), [Page::Music]);
    lab.press(Role::Switch, discord, VK_SPACE);
    assert_eq!(lab.stored().island.shown(), [Page::Music, Page::Discord]);

    // The library: off, nothing is asked, and what is kept still comes.
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = lab.dir.join("iconify");
    vanta::iconify::use_dir(Some(kept));
    let to = Arc::clone(&asked);
    vanta::iconify::use_library(Some(Box::new(move |url: &str| {
        to.lock().unwrap().push(url.to_owned());
        Err(vanta::iconify::Failed::Offline)
    })));
    assert!(vanta::iconify::search("anything").is_err());
    assert_eq!(asked.lock().unwrap().len(), 1);
    lab.press(Role::Switch, iconify, VK_SPACE);
    assert!(!lab.stored().icon_library);
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"M4 4h16v16z\"/></svg>";
    assert!(vanta::iconify::keep_svg("mdi:home", svg));
    assert!(vanta::iconify::search("anything").is_err());
    assert!(vanta::iconify::svg("mdi:account").is_err());
    assert!(vanta::iconify::svg("mdi:home").is_ok());
    assert_eq!(asked.lock().unwrap().len(), 1, "nothing went out");
    vanta::iconify::use_library(None);
    vanta::iconify::use_dir(None);
}

#[test]
fn the_logs_and_the_self_test_are_in_diagnostics() {
    let _only = common::exclusive();
    let lab = Lab::new("diagnostics", |_, _| {});
    // The logs: the folder while there is no log, then the log itself.
    let log = lab.dir.join("vanta-debug.log");
    let _ = std::fs::remove_file(&log);
    lab.press(Role::Button, tr("Open the folder"), VK_RETURN);
    std::fs::write(&log, "x\n").unwrap();
    lab.key(VK_RETURN);
    assert_eq!(*lab.shown.lock().unwrap(), [lab.dir.clone(), log]);

    // The sidebar's foot leads here, from another page.
    lab.s.choose(pages::overview()).unwrap();
    settle(&lab.ui);
    let foot = lab.node(Role::Button, tr("Diagnostics"));
    lab.s.window().focus(Some(foot), Some(true));
    lab.key(VK_RETURN);
    let there = || lab.focused().as_deref() == Some(tr("Export…"));
    assert!(lab.ui.run_until(there, Duration::from_secs(3)).unwrap());
    assert_eq!(lab.s.place().page, pages::general());
    settle(&lab.ui);
    wait(&lab.ui, 200);
    // The whole group shows, its last row too.
    let last = lab.node(Role::Button, tr("Self-test"));
    let scroll = lab.s.frame(pages::general()).unwrap().scroll().clone();
    let (top, row) = lab
        .s
        .view()
        .with_tree(|t| (t.absolute(scroll.scroll_node()), t.absolute(last)))
        .unwrap();
    assert!(row.y >= top.y && row.y + row.h <= top.y + top.h, "{row:?}");

    // The checks; one that ran says how it went.
    let done = lab.dir.join("checks").join("overlay");
    std::fs::create_dir_all(&done).unwrap();
    std::fs::write(done.join("report.json"), r#"{"verdict":{"passed":true}}"#).unwrap();
    lab.press(Role::Button, tr("Self-test"), VK_RETURN);
    lab.until_said("Passed");
    assert!(lab.says("Not run yet"));
    let bar = trf("Start the check: {}", &[&tr("VANTA bar in a game")]);
    lab.press(Role::Button, &bar, VK_RETURN);
    let dir = lab.dir.join("checks").join("bar");
    assert_eq!(
        *lab.started.lock().unwrap(),
        [vec![
            "--self-test".to_owned(),
            "bar".to_owned(),
            dir.to_string_lossy().into_owned(),
            "--back".to_owned()
        ]]
    );
    lab.shown.lock().unwrap().clear();
    lab.press(Role::Button, tr("Show the reports"), VK_RETURN);
    assert_eq!(*lab.shown.lock().unwrap(), [lab.dir.join("checks")]);
    lab.key(VK_ESCAPE);
    assert_eq!(lab.focused().as_deref(), Some(tr("Self-test")));
}

/// The gate's pictures (`02` §12): Diagnostics and About, and their sheets,
/// in ar/en and dark/light. `VANTA_SHOTS=<folder> cargo test -p vanta
/// --test about about_shots -- --ignored` (`VANTA_SHOTS_FEW`: two looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn about_shots() {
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
    let lab = Lab::new(&look, |s, dir| {
        s.language = language.into();
        s.appearance = theme.into();
        s.weather.on = true;
        Lab::wears_a_credited_shape(dir);
        let done = dir.join("checks").join("overlay");
        std::fs::create_dir_all(&done).unwrap();
        std::fs::write(done.join("report.json"), r#"{"verdict":{"passed":true}}"#).unwrap();
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    // Its last row brought into sight by the keyboard.
    lab.s
        .window()
        .focus(Some(lab.node(Role::Button, tr("Self-test"))), Some(true));
    write("diagnostics");
    lab.s.window().focus(None, Some(false));
    let scroll = lab.s.frame(pages::general()).unwrap().scroll().clone();
    scroll.scroll_to((0.0, 100_000.0), false);
    write("about");
    lab.press(Role::Button, tr("Credits and licences"), VK_RETURN);
    lab.until_said("RIGStats");
    write("credits");
    lab.key(VK_ESCAPE);
    lab.press(Role::Button, tr("Self-test"), VK_RETURN);
    lab.until_said(tr("Passed"));
    write("self-test");
}
