//! The installer's window (`03` F5) with stand-ins for its work: nothing of
//! this PC is installed, changed or taken off, and the window is off the
//! screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use vanta::i18n::{is_arabic, set_language, tr};
use vanta_setup::args::Args;
use vanta_setup::flow::{Installed, Removed};
use vanta_setup::install::{Failure, Note, Step};
use vanta_setup::journal::Back;
use vanta_setup::options::{Found, Options};
use vanta_setup::window::{self, Doing, Face, Open, Start, Work};
use vanta_ui::layout::{NodeId, Rect};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Access, Checked, Role};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SendMessageW, SC_MAXIMIZE, SC_SIZE, WM_CLOSE, WM_KEYDOWN, WM_KEYUP,
    WM_SYSCOMMAND,
};

const VK_RETURN: u16 = 0x0D;
const VK_SPACE: u16 = 0x20;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;

/// What the stand-ins were asked for, and what they answer.
struct World {
    installed: Mutex<Vec<Options>>,
    /// Windows put back, the settings kept.
    removed: Mutex<Vec<(bool, bool)>>,
    opened: Mutex<Vec<(PathBuf, Vec<String>)>>,
    copied: Mutex<Vec<String>>,
    /// The work waits at its second step while this is set.
    held: AtomicBool,
    /// 0: it goes well; 1: Windows' question is answered with no; 2: it
    /// fails; 3: the installer itself is wrong.
    ends: AtomicUsize,
}

static WORLD: World = World {
    installed: Mutex::new(Vec::new()),
    removed: Mutex::new(Vec::new()),
    opened: Mutex::new(Vec::new()),
    copied: Mutex::new(Vec::new()),
    held: AtomicBool::new(false),
    ends: AtomicUsize::new(0),
};

fn of<T: Clone>(all: &Mutex<Vec<T>>) -> Vec<T> {
    all.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn add<T>(all: &Mutex<Vec<T>>, one: T) {
    all.lock().unwrap_or_else(PoisonError::into_inner).push(one);
}

fn clear<T>(all: &Mutex<Vec<T>>) {
    all.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

fn hold() {
    while WORLD.held.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn install(o: &Options, found: Option<&Found>, on: &mut dyn FnMut(Step)) -> Installed {
    add(&WORLD.installed, o.clone());
    let ends = WORLD.ends.load(Ordering::SeqCst);
    if ends == 1 {
        return Installed::Declined;
    }
    on(Step::Stop);
    on(Step::Files);
    hold();
    if ends == 2 {
        return Installed::Failed(Failure {
            step: Step::Files,
            why: if found.is_some() {
                "vanta-guard.exe: is open in another program".into()
            } else {
                "D: has too little room".into()
            },
            back: vec![Back::Files, Back::Shortcuts],
            left: Vec::new(),
        });
    }
    assert_ne!(ends, 3, "a fault made for the test");
    on(Step::Shortcuts);
    Installed::Done(vec![Note::Desktop])
}

fn uninstall(_: &Found, windows: bool, keep: bool, on: &mut dyn FnMut(Step)) -> Removed {
    add(&WORLD.removed, (windows, keep));
    on(Step::Stop);
    hold();
    match WORLD.ends.load(Ordering::SeqCst) {
        1 => Removed::Declined,
        2 => Removed::Failed("the pipe is gone".into()),
        3 => panic!("a fault made for the test"),
        _ => Removed::Done(Vec::new(), Vec::new()),
    }
}

fn work() -> Work {
    Work {
        install,
        uninstall,
        open: |dir, args| {
            let args = args.iter().map(|a| (*a).to_owned()).collect();
            add(&WORLD.opened, (dir.to_owned(), args));
            true
        },
        copy: |text| {
            add(&WORLD.copied, text.to_owned());
            true
        },
    }
}

fn dir() -> PathBuf {
    PathBuf::from(r"C:\Program Files\VANTA")
}

fn options() -> Options {
    Options {
        dir: dir(),
        everyone: true,
        desktop_shortcut: true,
        start_with_windows: true,
        driver: false,
        microphone: true,
        capture: true,
        taskbar: false,
        language: "en".into(),
    }
}

fn found(version: &str) -> Found {
    Found {
        dir: dir(),
        everyone: true,
        version: version.into(),
        driver: false,
        microphone: true,
        capture: true,
    }
}

struct Lab {
    ui: Rc<Ui>,
    open: Rc<Open>,
    // Last: the next test starts once the window is gone.
    _only: std::sync::MutexGuard<'static, ()>,
}

impl Lab {
    fn new(args: Args, found: Option<Found>) -> Lab {
        Lab::with(args, found, Ok(("0.2.0".into(), 52 << 20)), Theme::Dark)
    }

    fn with(
        args: Args,
        found: Option<Found>,
        carries: Result<(String, u64), String>,
        theme: Theme,
    ) -> Lab {
        let only = common::exclusive();
        WORLD.held.store(false, Ordering::SeqCst);
        WORLD.ends.store(0, Ordering::SeqCst);
        clear(&WORLD.installed);
        clear(&WORLD.removed);
        clear(&WORLD.opened);
        clear(&WORLD.copied);
        let ui = Ui::new().unwrap();
        ui.motion().force_reduced(Some(true));
        let start = Start {
            args,
            found,
            options: options(),
            carries,
        };
        let open = window::open(&ui, start, work(), theme, Some(common::offscreen())).unwrap();
        open.window().show(false);
        let lab = Lab {
            ui,
            open,
            _only: only,
        };
        lab.rest();
        lab
    }

    fn rest(&self) {
        self.ui
            .run_until(|| false, Duration::from_millis(80))
            .unwrap();
        let motion = Rc::clone(self.ui.motion());
        self.ui
            .run_until(move || motion.running() == 0, Duration::from_secs(3))
            .unwrap();
    }

    fn elements(&self) -> Vec<(Access, Rect)> {
        let all = self.open.view().snapshot().expect("it shows");
        all.elements
            .into_iter()
            .map(|e| (e.access, e.rect))
            .collect()
    }

    fn find(&self, role: Role, name: &str) -> Option<Access> {
        self.elements()
            .into_iter()
            .map(|(a, _)| a)
            .find(|a| a.role == role && a.name == name)
    }

    fn get(&self, role: Role, name: &str) -> Access {
        self.find(role, name).unwrap_or_else(|| {
            let all: Vec<String> = self
                .elements()
                .iter()
                .map(|(a, _)| format!("{:?} {}", a.role, a.name))
                .collect();
            panic!("no {role:?} named {name}: {all:?}")
        })
    }

    fn says(&self, words: &str) -> bool {
        self.elements().iter().any(|(a, _)| a.name.contains(words))
    }

    fn until_said(&self, words: &str) {
        for _ in 0..60 {
            if self.says(words) {
                return;
            }
            self.rest();
        }
        panic!("never said {words}, but {:?}", self.open.face());
    }

    fn send(&self, msg: u32, w: usize, l: isize) {
        let hwnd = self.open.window().hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) };
    }

    fn key(&self, vk: u16) {
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        self.send(WM_KEYUP, usize::from(vk), 0xC000_0001_u32 as i32 as isize);
        self.rest();
    }

    fn focus(&self, node: NodeId) {
        self.open.window().focus(Some(node), Some(true));
        self.rest();
    }

    fn press(&self, role: Role, name: &str) {
        self.focus(self.get(role, name).node);
        self.key(VK_SPACE);
    }

    /// Slides to the end, a quarter at a time.
    fn slide(&self) {
        self.focus(self.get(Role::Slider, tr("Remove VANTA")).node);
        for _ in 0..4 {
            if self.open.face() == Face::Ask {
                self.key(if is_arabic() { VK_LEFT } else { VK_RIGHT });
            }
        }
    }

    fn is_on(&self, name: &str) -> bool {
        self.get(Role::Switch, name).checked == Some(Checked::On)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        WORLD.held.store(false, Ordering::SeqCst);
        self.rest();
        window::close();
        set_language("en");
    }
}

/// How many pixels in the window's lower half are as bright as its words
/// (the lights behind them are not).
fn drawn(lab: &Lab) -> usize {
    lab.rest();
    let hwnd = lab.open.window().hwnd().unwrap();
    let image = common::capture(hwnd, true).unwrap();
    let from = image.height / 2;
    (from..image.height - 4)
        .flat_map(|y| (4..image.width - 4).map(move |x| (x, y)))
        .filter(|&(x, y)| image.rgb(x, y).iter().all(|&c| c > 130))
        .count()
}

/// Told to assistive technology is not yet drawn: the lab machine showed a
/// stage with nothing under it.
#[test]
fn the_words_and_buttons_of_every_face_are_drawn() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    assert!(drawn(&lab) > 2000, "welcome: {}", drawn(&lab));
    WORLD.held.store(true, Ordering::SeqCst);
    lab.press(Role::Button, tr("Install"));
    lab.until_said(tr("Copying files…"));
    assert!(drawn(&lab) > 500, "progress: {}", drawn(&lab));
    // Nothing is left half done: the window does not close, and its button
    // says so.
    assert!(!lab.get(Role::Button, tr("Close")).enabled);
    lab.send(WM_CLOSE, 0, 0);
    lab.rest();
    assert!(lab.open.window().hwnd().is_some());
    WORLD.held.store(false, Ordering::SeqCst);
    lab.until_said(tr("VANTA is ready"));
    let closes = |(a, _): &(Access, Rect)| a.name == tr("Close") && a.enabled;
    assert_eq!(lab.elements().iter().filter(|e| closes(e)).count(), 2);
    assert!(drawn(&lab) > 2000, "done: {}", drawn(&lab));
}

#[test]
fn a_first_install_goes_from_welcome_to_open_it() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    assert_eq!(lab.open.face(), Face::Welcome);
    assert!(lab.says("Version 0.2.0"));
    // The keyboard starts at Install.
    WORLD.held.store(true, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said("Copying files");
    assert_eq!(lab.open.face(), Face::Working(Doing::Install));
    // It stays open while it works, whoever asks.
    lab.send(WM_CLOSE, 0, 0);
    lab.rest();
    assert!(window::current().is_some());
    let ring = lab.get(Role::ProgressBar, tr("Progress"));
    assert!(ring.value.is_some(), "{ring:?}");
    WORLD.held.store(false, Ordering::SeqCst);
    lab.until_said(tr("VANTA is ready"));
    assert!(lab.says(tr("The desktop shortcut could not be made.")));
    assert_eq!(of(&WORLD.installed), [options()]);
    lab.key(VK_RETURN);
    assert_eq!(of(&WORLD.opened), [(dir(), Vec::new())]);
}

#[test]
fn a_no_to_windows_question_leaves_everything_as_it_was() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    WORLD.ends.store(1, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(tr(
        "Windows was not given permission, so nothing was installed.",
    ));
    assert_eq!(lab.open.face(), Face::Welcome);
    // Asked again, and this time it may.
    WORLD.ends.store(0, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(tr("VANTA is ready"));
}

/// A person who is no administrator can say no and still have it.
#[test]
fn after_a_no_it_can_be_installed_without_an_administrator() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    let instead = tr("Install for me only");
    assert!(lab.find(Role::Button, instead).is_none());
    WORLD.ends.store(1, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(instead);
    WORLD.ends.store(0, Ordering::SeqCst);
    lab.press(Role::Button, instead);
    lab.until_said(tr("VANTA is ready"));
    let asked = of(&WORLD.installed);
    assert!(asked[0].everyone && !asked[1].everyone);
    assert!(!asked[1].dir.starts_with(r"C:\Program Files"));
    drop(lab);
    // One that is there for everyone is not made another beside it.
    let lab = Lab::new(Args::default(), Some(found("0.1.0")));
    WORLD.ends.store(1, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(tr(
        "Windows was not given permission, so nothing was installed.",
    ));
    assert!(lab.find(Role::Button, instead).is_none());
}

#[test]
fn a_failure_says_what_was_put_back_and_can_be_copied() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    WORLD.ends.store(2, Ordering::SeqCst);
    lab.key(VK_RETURN);
    lab.until_said(tr("VANTA was not installed"));
    assert!(lab.says("It stopped at: Copying files."));
    assert!(lab.says("Drive D is too full."));
    assert!(lab.says("Put back as it was: VANTA's files, shortcuts."));
    lab.press(Role::Button, tr("Copy details"));
    let copied = of(&WORLD.copied);
    assert!(copied[0].contains("Stopped at: Files"), "{copied:?}");
    assert!(lab.find(Role::Button, tr("Copied")).is_some());
    WORLD.ends.store(0, Ordering::SeqCst);
    lab.press(Role::Button, tr("Try again"));
    lab.until_said(tr("VANTA is ready"));
}

/// The window waited for ever for a thread that was gone, and could not be
/// closed.
#[test]
fn a_fault_of_the_installer_is_an_end_too() {
    set_language("en");
    let wrong = "The installer itself went wrong.";
    {
        let lab = Lab::new(Args::default(), None);
        WORLD.ends.store(3, Ordering::SeqCst);
        lab.key(VK_RETURN);
        lab.until_said(tr("VANTA was not installed"));
        assert!(lab.says("It stopped at: Copying files."));
        assert!(lab.says(wrong));
        assert!(lab.get(Role::Button, tr("Close")).enabled);
    }
    let args = Args {
        uninstall: true,
        ..Args::default()
    };
    let lab = Lab::new(args, Some(found("0.2.0")));
    WORLD.ends.store(3, Ordering::SeqCst);
    lab.slide();
    lab.until_said(tr("VANTA was not removed"));
    assert!(lab.says(wrong));
    assert!(!lab.says("Nothing was changed."));
    WORLD.ends.store(0, Ordering::SeqCst);
}

#[test]
fn the_options_are_what_is_installed() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    lab.press(Role::Button, tr("Options"));
    lab.press(Role::Switch, tr("Processor temperature"));
    lab.press(Role::Switch, tr("Desktop shortcut"));
    lab.press(Role::Switch, tr("VANTA bar"));
    let o = lab.open.options();
    assert!(o.driver && !o.desktop_shortcut && o.taskbar);
    // Only for this person: what needs an administrator is not offered,
    // and the folder is theirs.
    lab.focus(lab.get(Role::RadioButton, tr("Everyone")).node);
    lab.key(VK_RIGHT);
    assert!(!lab.open.options().everyone);
    assert!(lab
        .find(Role::Switch, tr("Processor temperature"))
        .is_none());
    assert!(lab.find(Role::Switch, tr("Microphone")).is_none());
    assert!(!lab.open.options().dir.starts_with(r"C:\Program Files"));
    lab.focus(lab.get(Role::RadioButton, tr("Only me")).node);
    lab.key(VK_LEFT);
    assert!(lab.open.options().everyone);
    lab.press(Role::Button, tr("Done"));
    lab.press(Role::Button, tr("Install"));
    lab.until_said(tr("VANTA is ready"));
    let asked = &of(&WORLD.installed)[0];
    assert!(asked.driver && asked.everyone && !asked.desktop_shortcut);
}

#[test]
fn over_an_older_vanta_it_updates_where_that_is() {
    set_language("en");
    let lab = Lab::new(Args::default(), Some(found("0.1.0")));
    assert!(lab.says("Version 0.2.0, in place of 0.1.0"));
    lab.press(Role::Button, tr("Options"));
    assert!(lab.find(Role::RadioButton, tr("Everyone")).is_none());
    assert!(lab.find(Role::Switch, tr("VANTA bar")).is_none());
    lab.press(Role::Button, tr("Done"));
    lab.press(Role::Button, tr("Update"));
    lab.until_said(tr("Your settings are as you left them."));
}

#[test]
fn an_update_that_failed_says_so() {
    set_language("en");
    let lab = Lab::new(Args::default(), Some(found("0.1.0")));
    WORLD.ends.store(2, Ordering::SeqCst);
    lab.press(Role::Button, tr("Update"));
    lab.until_said(tr("VANTA was not updated"));
    assert!(lab.says("vanta-guard.exe is open in another program."));
    WORLD.ends.store(0, Ordering::SeqCst);
}

#[test]
fn an_update_vanta_started_opens_it_again() {
    set_language("en");
    let args = Args {
        update: true,
        ..Args::default()
    };
    let lab = Lab::new(args, Some(found("0.1.0")));
    lab.key(VK_RETURN);
    for _ in 0..60 {
        if !of(&WORLD.opened).is_empty() {
            break;
        }
        lab.rest();
    }
    let opened = of(&WORLD.opened);
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].1, ["--just-updated=0.1.0"]);
}

#[test]
fn the_language_changes_at_once_and_goes_along() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    lab.focus(lab.get(Role::RadioButton, "English").node);
    lab.key(VK_LEFT);
    assert!(is_arabic());
    assert!(lab.find(Role::Button, tr("Install")).is_some());
    assert_eq!(lab.open.options().language, "ar");
}

#[test]
fn it_takes_vanta_off_only_when_it_is_slid() {
    set_language("en");
    let args = Args {
        uninstall: true,
        ..Args::default()
    };
    let lab = Lab::new(args, Some(found("0.2.0")));
    assert_eq!(lab.open.face(), Face::Ask);
    assert!(lab.is_on(tr("Put Windows back as it was")));
    assert!(lab.is_on(tr("Keep my settings")));
    lab.press(Role::Switch, tr("Keep my settings"));
    assert!(!lab.is_on(tr("Keep my settings")));
    // A key pressed once takes nothing off.
    lab.focus(lab.get(Role::Slider, tr("Remove VANTA")).node);
    lab.key(VK_RETURN);
    lab.key(VK_RIGHT);
    assert_eq!(lab.open.face(), Face::Ask);
    assert!(of(&WORLD.removed).is_empty());
    lab.slide();
    lab.until_said(tr("VANTA was removed"));
    assert_eq!(of(&WORLD.removed), [(true, false)]);
    assert!(lab.says(tr("Windows is as it was, and your settings are gone.")));
}

#[test]
fn it_says_when_there_is_nothing_to_do() {
    set_language("en");
    let args = Args {
        uninstall: true,
        ..Args::default()
    };
    let lab = Lab::new(args, None);
    assert!(lab.says(tr("VANTA is not on this PC")));
    drop(lab);
    let lab = Lab::with(Args::default(), None, Err("no files".into()), Theme::Light);
    assert!(lab.says(tr("This installer is not complete")));
    assert!(lab.find(Role::Button, tr("Install")).is_none());
}

#[test]
fn its_window_keeps_its_size() {
    set_language("en");
    let lab = Lab::new(Args::default(), None);
    let hwnd = lab.open.window().hwnd().unwrap();
    let rect = || {
        let mut r = windows::Win32::Foundation::RECT::default();
        // SAFETY: this thread's window, and room for its place.
        unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
        (r.right - r.left, r.bottom - r.top)
    };
    let before = rect();
    lab.send(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
    lab.rest();
    assert_eq!(rect(), before);
    // Right side: Windows would wait for the pointer if it took it.
    lab.send(WM_SYSCOMMAND, (SC_SIZE + 2) as usize, 0);
    lab.rest();
    assert_eq!(rect(), before);
    assert!(lab.find(Role::Button, tr("Maximise")).is_none());
}

fn write(lab: &Lab, to: &Path, name: &str) {
    lab.rest();
    let hwnd = lab.open.window().hwnd().unwrap();
    let image = common::capture(hwnd, false).unwrap();
    std::fs::write(to.join(format!("{name}.bmp")), image.bmp()).unwrap();
}

/// `VANTA_SHOTS=<folder> cargo test -p vanta-setup --test window
/// setup_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn setup_shots() {
    let to = PathBuf::from(std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder"));
    let whole = || Ok(("0.2.0".to_owned(), 52 << 20));
    for (code, theme, look) in [
        ("ar", Theme::Dark, "ar-dark"),
        ("ar", Theme::Light, "ar-light"),
        ("en", Theme::Dark, "en-dark"),
        ("en", Theme::Light, "en-light"),
    ] {
        set_language(code);
        let lab = Lab::with(Args::default(), None, whole(), theme);
        write(&lab, &to, &format!("welcome-{look}"));
        lab.press(Role::Button, tr("Options"));
        write(&lab, &to, &format!("options-{look}"));
        lab.press(Role::Button, tr("Done"));
        WORLD.ends.store(1, Ordering::SeqCst);
        lab.press(Role::Button, tr("Install"));
        lab.until_said(tr("Install for me only"));
        write(&lab, &to, &format!("declined-{look}"));
        WORLD.ends.store(0, Ordering::SeqCst);
        WORLD.held.store(true, Ordering::SeqCst);
        lab.press(Role::Button, tr("Install"));
        lab.until_said(tr("Copying files…"));
        write(&lab, &to, &format!("progress-{look}"));
        WORLD.held.store(false, Ordering::SeqCst);
        lab.until_said(tr("VANTA is ready"));
        write(&lab, &to, &format!("done-{look}"));
        drop(lab);

        set_language(code);
        let lab = Lab::with(Args::default(), None, whole(), theme);
        WORLD.ends.store(2, Ordering::SeqCst);
        lab.press(Role::Button, tr("Install"));
        lab.until_said(tr("VANTA was not installed"));
        write(&lab, &to, &format!("failed-{look}"));
        drop(lab);

        set_language(code);
        let args = Args {
            uninstall: true,
            ..Args::default()
        };
        let lab = Lab::with(args, Some(found("0.2.0")), whole(), theme);
        write(&lab, &to, &format!("remove-{look}"));
        lab.slide();
        lab.until_said(tr("VANTA was removed"));
        write(&lab, &to, &format!("removed-{look}"));
    }
}
