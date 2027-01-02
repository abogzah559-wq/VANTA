//! The Screen light and colour page and its calibration wizard (`07` P4)
//! with fake screens ([`vanta::calibration_device::use_fake`]): nothing
//! here reaches a real screen's brightness, colour curve or profiles
//! (what would have been is logged). Windows of their own, off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta::calibration::{Can, Control};
use vanta::calibration_device::{self as device, Fake, Screen};
use vanta::display_control::ColorAdjust;
use vanta::home::settings::{Place, SettingsWindow};
use vanta::home::{calibrate, display, pages};
use vanta::i18n::tr;
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::Role;
use vanta_ui::window::Window;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

const PAGE: &str = "Screen light and colour";

/// The screens' lines, as every list has them.
const STUDIO: &str = "1. Studio Display, 1920 × 1080 (main)";
const LAPTOP: &str = "2. Built-in screen, 1920 × 1080";
const PROJECTOR: &str = "3. Projector, 1920 × 1080";

/// Three screens off the screen: one over DDC/CI (the main one, HDR it
/// has turned off), a built-in one and one that answers nothing.
fn screens() -> Vec<Screen> {
    let (x, y) = common::offscreen();
    let at = |n: i32| [x - n * 2000, y, x - n * 2000 + 1920, y + 1080];
    let mut studio = device::fake_screen(
        0,
        "Studio Display",
        at(0),
        Can {
            brightness: Some((0, 50, 100)),
            contrast: Some((0, 75, 100)),
            sharpness: Some((0, 10, 20)),
            ..Can::default()
        },
    );
    studio.hdr = Some(vanta::display_control::Hdr {
        supported: true,
        on: false,
        adapter_low: 1,
        adapter_high: 0,
        target: 1,
        source: 0,
    });
    let laptop = device::fake_screen(
        1,
        "Built-in screen",
        at(1),
        Can {
            panel: Some(70),
            ..Can::default()
        },
    );
    let projector = device::fake_screen(2, "Projector", at(2), Can::default());
    vec![studio, laptop, projector]
}

/// A data folder of the test's own (`VANTA_DATA_DIR`) and the fake
/// screens while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
}

impl Lab {
    fn new(what: &str, deaf: bool) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-display-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let mut fake = Fake::new(screens());
        fake.deaf = deaf;
        device::use_fake(Some(fake));
        display::forget();
        Lab { dir, before }
    }

    fn log(&self) -> Vec<String> {
        device::with_fake(|f| f.log.clone()).unwrap_or_default()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        calibrate::close();
        device::use_fake(None);
        display::forget();
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The page in a window of its own, off the screen, once its screens are
/// read.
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
        display::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    let view = s.view().clone();
    ui.run_until(
        move || {
            view.snapshot().is_some_and(|snap| {
                snap.elements
                    .iter()
                    .any(|e| e.access.name.contains("Projector"))
            })
        },
        Duration::from_secs(10),
    )
    .unwrap();
    settle(ui);
    s
}

/// The names shown in `s`, and their descriptions.
fn names(s: &SettingsWindow) -> Vec<String> {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .flat_map(|e| [e.access.name, e.access.description])
        .filter(|n| !n.is_empty())
        .collect()
}

/// The names the wizard's card shows.
fn card() -> Vec<(Role, String)> {
    calibrate::snapshot()
        .expect("the wizard is open")
        .elements
        .into_iter()
        .map(|e| (e.access.role, e.access.name))
        .collect()
}

fn card_says(text: &str) -> bool {
    card().iter().any(|(_, n)| n == text)
}

/// A click in the middle of the element of `role` named `name` in
/// `window`, whose snapshot is `snap`.
fn click_in(window: &Window, snap: vanta_ui::access::Snapshot, role: Option<Role>, name: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let r = snap
        .elements
        .into_iter()
        .find(|e| e.access.name == name && role.is_none_or(|r| e.access.role == r))
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        .rect;
    let k = window.scale();
    let x = ((r.x + r.w / 2.0) * k).round() as i32;
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
    let hwnd = window.hwnd().unwrap();
    for (msg, keys) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

/// Clicks `name` on the card and lets what it starts happen.
fn press(ui: &Rc<Ui>, role: Option<Role>, name: &str) {
    let window = calibrate::window().expect("the wizard is open");
    click_in(&window, calibrate::snapshot().unwrap(), role, name);
    wait(ui, 150);
    settle(ui);
    wait(ui, 100);
}

/// The arrow key `vk` pressed `n` times on the slider named `name`.
fn slide(ui: &Rc<Ui>, name: &str, vk: u16, n: usize) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let window = calibrate::window().unwrap();
    let node = calibrate::snapshot()
        .unwrap()
        .elements
        .into_iter()
        .find(|e| e.access.role == Role::Slider && e.access.name == name)
        .unwrap_or_else(|| panic!("no slider named {name}"))
        .access
        .node;
    window.focus(Some(node), Some(true));
    let hwnd = window.hwnd().unwrap();
    for _ in 0..n {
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
    wait(ui, 100);
}

const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
/// The card's corners in the shots, past its radius (pixels at 100 %).
const CORNER: i32 = 16;

/// Opens the wizard from the page's Start of `what` ("Quick check") for
/// `screen`.
fn start(ui: &Rc<Ui>, s: &SettingsWindow, what: &str, screen: &str) {
    let name = format!("{}: {screen}", tr(what));
    // Focused first, so that the page scrolls it into its window.
    let node = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .into_iter()
        .find(|e| e.access.role == Role::Button && e.access.name == name)
        .unwrap_or_else(|| panic!("no button named {name}"))
        .access
        .node;
    s.window().focus(Some(node), Some(true));
    settle(ui);
    // Space on it, as a keyboard user starts it: the page may be scrolled.
    {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
        let hwnd = s.window().hwnd().unwrap();
        // SAFETY: messages to this thread's window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_KEYDOWN,
                Some(WPARAM(usize::from(VK_SPACE))),
                Some(LPARAM(1)),
            );
            SendMessageW(
                hwnd,
                WM_KEYUP,
                Some(WPARAM(usize::from(VK_SPACE))),
                Some(LPARAM(0xC000_0001_u32 as isize)),
            );
        }
    }
    assert!(
        ui.run_until(calibrate::is_open, Duration::from_secs(5))
            .unwrap(),
        "the wizard opens from {name}"
    );
    wait(ui, 200);
    settle(ui);
}

/// Waits for the summary's read-back.
fn proved(ui: &Rc<Ui>) {
    ui.run_until(
        || !card_says(tr("Checking that the screen took it…")),
        Duration::from_secs(10),
    )
    .unwrap();
    wait(ui, 200);
    settle(ui);
}

#[test]
fn the_page_says_what_each_screen_lets_the_pc_set() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("page", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let shown = names(&s);
    let quick = format!("Quick check: {STUDIO}");
    let full = format!("Full calibration: {PROJECTOR}");
    for text in [
        STUDIO,
        "Its brightness and contrast over DDC/CI, and the colour curve",
        LAPTOP,
        "Windows' brightness, and the colour curve",
        PROJECTOR,
        "Only the colour curve: it doesn't answer DDC/CI",
        "Turn it on in Windows to calibrate HDR",
        "Three tests, about a minute",
        &quick,
        &full,
    ] {
        assert!(shown.iter().any(|n| n == text), "{text} in {shown:?}");
    }
    // Nothing calibrated yet: no last calibration.
    assert!(!shown.iter().any(|n| n == "Last calibration"));
}

#[test]
fn the_quick_check_changes_the_screen_live_then_keeps_and_proves_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("quick", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    start(&ui, &s, "Quick check", STUDIO);
    assert_eq!(calibrate::step(), Some(0));
    // The black squares fill the screen beside the card, in exact pixels.
    let p = calibrate::pattern().expect("the pattern shows");
    assert_eq!((p.width, p.height), (1920, 1080));
    assert_eq!(p.at(5, 5), [0, 0, 0]);
    assert!(card_says(
        "Square 1 should only just show against the black, and each square should be a little lighter than the one before."
    ));
    assert!(card_says("Looks right") && card_says("Looks wrong"));
    // Its control is the screen's own brightness, live.
    slide(&ui, "Brightness", VK_RIGHT, 12);
    assert_eq!(lab.log().last().map(String::as_str), Some("brightness 62"));
    assert!(card_says("Brightness: 50 → 62"), "{:?}", card());
    // White: the screen's contrast; "Still not right" says what its menu
    // changes.
    press(&ui, Some(Role::Button), "It looks right");
    assert_eq!(calibrate::step(), Some(1));
    assert!(card()
        .iter()
        .any(|(r, n)| *r == Role::Slider && n == "Contrast"));
    press(&ui, Some(Role::Button), "Still not right");
    assert!(card_says(
        "In the screen's own menu, lower Contrast until the last squares show against the white."
    ));
    // Gamma: the colour curve, to the graphics card.
    press(&ui, Some(Role::Button), "It looks right");
    slide(&ui, "Gamma", VK_RIGHT, 10);
    assert_eq!(
        lab.log().last().map(String::as_str),
        Some("curve 1.10 +0 +0")
    );
    // The result: kept as a profile, and each read back as taken.
    press(&ui, Some(Role::Button), "It looks right");
    assert_eq!(calibrate::step(), Some(3));
    proved(&ui);
    let profile = vanta::display_control::profile_name(&screens()[0].id);
    assert!(lab.log().contains(&format!("keep {profile}")));
    for text in [
        "Brightness: 50 → 62",
        "Gamma: 1.00 → 1.10",
        &format!("Kept as the colour profile {profile}."),
        "Brightness: the screen reports the new value.",
        "Contrast: the screen reports the new value.",
        "Colour curve: the graphics card has it.",
        &format!("Windows uses the profile {profile}."),
    ] {
        assert!(card_says(text), "{text} in {:?}", card());
    }
    // Before and After switch the whole screen.
    press(&ui, None, "Before");
    let log = lab.log();
    assert!(
        log.ends_with(&["brightness 50".into(), "curve 1.00 +0 +0".into()]),
        "{log:?}"
    );
    press(&ui, None, "After");
    assert!(lab
        .log()
        .ends_with(&["brightness 62".into(), "curve 1.10 +0 +0".into()]));
    // Done: kept, and the page shows it with Before, After and Undo.
    press(&ui, Some(Role::Button), "Done");
    assert!(!calibrate::is_open());
    let view = s.view().clone();
    ui.run_until(
        move || {
            view.snapshot().is_some_and(|snap| {
                snap.elements
                    .iter()
                    .any(|e| e.access.name == "Last calibration")
            })
        },
        Duration::from_secs(10),
    )
    .unwrap();
    let outcome = vanta::screen_results::load()
        .remove(&screens()[0].id)
        .expect("the outcome is kept");
    assert_eq!(outcome.after.brightness, Some(62));
    assert_eq!(outcome.before.brightness, Some(50));
    assert_eq!(outcome.profile, profile);
    assert!(names(&s).iter().any(|n| *n == format!("Undo: {STUDIO}")));
}

#[test]
fn closed_before_the_end_everything_goes_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("close", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    start(&ui, &s, "Full calibration", STUDIO);
    slide(&ui, "Brightness", VK_RIGHT, 5);
    assert_eq!(lab.log().last().map(String::as_str), Some("brightness 55"));
    escape(&ui);
    assert_eq!(lab.log().last().map(String::as_str), Some("brightness 50"));
    assert!(!lab.log().iter().any(|l| l.starts_with("keep")));
    assert!(vanta::screen_results::load().is_empty());
}

/// Escape on the card, which closes the wizard.
fn escape(ui: &Rc<Ui>) {
    let window = calibrate::window().unwrap();
    // SAFETY: messages to this thread's window.
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
        let hwnd = window.hwnd().unwrap();
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(VK_ESCAPE))),
            Some(LPARAM(1)),
        );
        SendMessageW(
            hwnd,
            WM_KEYUP,
            Some(WPARAM(usize::from(VK_ESCAPE))),
            Some(LPARAM(0xC000_0001_u32 as isize)),
        );
    }
    ui.run_until(|| !calibrate::is_open(), Duration::from_secs(5))
        .unwrap();
}

/// Kept at the result, and then closed after a step back: the screen went
/// back, but its new profile and "Last calibration" stayed.
#[test]
fn closed_after_a_step_back_nothing_new_is_kept() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("back", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let screen = &screens()[0];
    let profile = || device::with_fake(|f| f.profiles.get(&screen.id).cloned()).flatten();
    let outcome = || vanta::screen_results::load().remove(&screen.id);
    let to_the_result = |more: usize| {
        start(&ui, &s, "Quick check", STUDIO);
        slide(&ui, "Brightness", VK_RIGHT, more);
        press(&ui, Some(Role::Button), "It looks right");
        press(&ui, Some(Role::Button), "It looks right");
        // The curve is what a profile is kept for.
        slide(&ui, "Gamma", VK_RIGHT, 2);
        press(&ui, Some(Role::Button), "It looks right");
        assert_eq!(calibrate::step(), Some(3));
        proved(&ui);
        assert!(profile().is_some() && outcome().is_some());
    };
    // The first one: there is none again.
    to_the_result(5);
    press(&ui, Some(Role::Button), "Back");
    assert_eq!(calibrate::step(), Some(2));
    escape(&ui);
    assert_eq!((profile(), outcome().is_none()), (None, true));
    assert!(lab.log().contains(&"brightness 50".to_owned()));
    // One that was kept before is what there is again.
    to_the_result(12);
    press(&ui, Some(Role::Button), "Done");
    wait(&ui, 300);
    settle(&ui);
    let kept = outcome().unwrap();
    assert_eq!(kept.after.brightness, Some(62));
    to_the_result(8);
    assert_eq!(outcome().unwrap().after.brightness, Some(70));
    press(&ui, Some(Role::Button), "Back");
    escape(&ui);
    assert!(profile().is_some());
    assert_eq!(outcome(), Some(kept));
    let levels = device::with_fake(|f| f.levels[&screen.id]).unwrap();
    assert_eq!(levels[0], Some(62));
}

#[test]
fn what_the_pc_cannot_change_is_said_and_a_deaf_screen_found_out() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("deaf", true);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    // The projector answers nothing: its black is the colour curve's.
    start(&ui, &s, "Quick check", PROJECTOR);
    assert!(card()
        .iter()
        .any(|(r, n)| *r == Role::Slider && n == "Black level"));
    slide(&ui, "Black level", VK_RIGHT, 4);
    assert_eq!(
        lab.log().last().map(String::as_str),
        Some("curve 1.00 +4 +0")
    );
    press(&ui, Some(Role::Button), "It looks right");
    // Its contrast is not the PC's to set: no slider, but why, and its menu.
    assert!(!card().iter().any(|(r, _)| *r == Role::Slider));
    assert!(card_says(
        "This screen doesn't let the PC set its contrast."
    ));
    assert!(card_says(
        "In the screen's own menu, lower Contrast until the last squares show against the white."
    ));
    press(&ui, Some(Role::Button), "It looks right");
    press(&ui, Some(Role::Button), "It looks right");
    proved(&ui);
    // The screen took nothing: said, not a green tick.
    assert!(card_says(
        "Colour curve: the graphics driver didn't say which curve it has."
    ));
    let profile = vanta::display_control::profile_name(&screens()[2].id);
    assert!(card_says(&format!(
        "Windows doesn't use the profile {profile} yet."
    )));
    // Undo: the profile goes and so does the outcome.
    press(&ui, Some(Role::Button), "Undo");
    assert!(!calibrate::is_open());
    assert!(lab.log().contains(&"forget".to_owned()));
    assert!(vanta::screen_results::load().is_empty());
    let _ = s;
}

#[test]
fn the_built_in_screen_uses_windows_brightness() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("panel", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    start(&ui, &s, "Quick check", LAPTOP);
    slide(&ui, "Brightness (Windows)", VK_RIGHT, 3);
    assert_eq!(lab.log().last().map(String::as_str), Some("panel 73"));
    assert!(card_says("Brightness (Windows): 70 → 73"));
    let (start, now) = calibrate::values().unwrap();
    assert_eq!(
        (start.get(Control::Panel), now.get(Control::Panel)),
        (70.0, 73.0)
    );
    let _ = s;
}

/// A curve as a maker's profile or a colorimeter's has, other for each `n`.
fn own_curve(n: u16) -> [[u16; 256]; 3] {
    [0u16, 20, 40].map(|c| std::array::from_fn(|i| i as u16 * 200 + c + n))
}

type Uses = (Option<bool>, Option<bool>);
type Curve = [[u16; 256]; 3];

fn uses(s: &Screen) -> Uses {
    device::with_fake(|f| f.uses.get(&s.id).copied().unwrap_or_default()).unwrap()
}

fn set_uses(s: &Screen, to: Uses) {
    device::with_fake(|f| f.uses.insert(s.id.clone(), to));
}

fn curve(s: &Screen) -> Option<Curve> {
    device::with_fake(|f| f.ramps.get(&s.id).copied()).flatten()
}

fn set_curve(s: &Screen, to: Curve) {
    device::with_fake(|f| f.ramps.insert(s.id.clone(), to));
}

/// Calibrates `s` to another gamma and keeps it: what it was, and is.
fn gamma(s: &Screen) -> (vanta::calibration::Values, vanta::calibration::Values) {
    device::begin(s);
    let start = device::values(s);
    let mut now = start;
    now.set(Control::Gamma, 1.1);
    device::put(s, Control::Gamma, &now);
    device::keep(s, &start, &now, None).unwrap();
    (start, now)
}

const WHOLE_PC: Uses = (Some(false), Some(false));
/// As keeping a profile leaves it in Windows.
const VANTAS: Uses = (Some(true), Some(true));

/// A laptop with its maker's colours, or a screen calibrated with a
/// colorimeter, was left with a straight curve and no profile once a
/// calibration was undone.
#[test]
fn a_calibration_undone_gives_the_screens_own_colours_back() {
    let _only = common::exclusive();
    let _lab = Lab::new("own", false);
    let all = screens();
    let screen = &all[0];
    set_curve(screen, own_curve(1));
    set_uses(screen, WHOLE_PC);
    let (start, now) = gamma(screen);
    set_uses(screen, VANTAS);
    assert!(curve(screen) == Some(now.colour.ramp()));
    // Before, on the page: all of it as it was; and After again.
    let outcome = vanta::screen_results::load().remove(&screen.id).unwrap();
    device::show_outcome(screen, &outcome, false);
    assert!(curve(screen) == Some(own_curve(1)));
    assert_eq!(uses(screen), WHOLE_PC);
    device::show_outcome(screen, &outcome, true);
    set_uses(screen, VANTAS);
    assert!(curve(screen) == Some(now.colour.ramp()));
    device::undo(screen, &now, &start);
    assert!(curve(screen) == Some(own_curve(1)), "its own curve");
    assert_eq!(uses(screen), WHOLE_PC);
    assert!(vanta::screen_results::load().is_empty());
}

/// Whether Windows puts curves on itself is one switch for all screens:
/// the last one VANTA leaves gives it back.
#[test]
fn of_two_screens_each_gets_its_own_colours_back() {
    let _only = common::exclusive();
    let lab = Lab::new("own-two", false);
    let all = screens();
    let (first, second) = (&all[0], &all[2]);
    for (n, s) in [(1, first), (2, second)] {
        set_curve(s, own_curve(n));
        set_uses(s, WHOLE_PC);
    }
    let one = gamma(first);
    set_uses(first, VANTAS);
    // Turned on for the first, it is on for this one too.
    set_uses(second, (Some(false), Some(true)));
    let two = gamma(second);
    set_uses(second, VANTAS);

    device::undo(first, &one.1, &one.0);
    assert!(curve(first) == Some(own_curve(1)));
    assert!(curve(second) == Some(two.1.colour.ramp()), "still VANTA's");
    assert_eq!(uses(first), (Some(false), Some(true)));
    device::undo(second, &two.1, &two.0);
    assert!(curve(second) == Some(own_curve(2)));
    assert_eq!(uses(second), WHOLE_PC, "the switch as it was at first");
    // Nothing of them is kept any longer.
    let kept = std::fs::read_to_string(lab.dir.join("screen-own.json")).unwrap();
    assert_eq!(kept, "{}");
    assert_eq!(device::values(first).colour, ColorAdjust::default());
}

/// A screen plugged in, pulled out or turned to HDR was not seen until
/// VANTA was started again, and a calibration began on what it had been.
#[test]
fn screens_that_change_are_read_again() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("change", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let off = "Turn it on in Windows to calibrate HDR";
    assert!(names(&s).iter().any(|n| n == off));
    device::with_fake(|f| {
        f.screens.truncate(1);
        f.screens[0].can.hdr = true;
        if let Some(hdr) = &mut f.screens[0].hdr {
            hdr.on = true;
        }
    });
    display::follow();
    wait(&ui, 300);
    settle(&ui);
    let shown = names(&s);
    assert!(shown.iter().any(|n| n == "HDR is on"), "{shown:?}");
    assert!(!shown.iter().any(|n| n == off), "{shown:?}");
    assert!(!shown.iter().any(|n| n.contains("Projector")), "{shown:?}");
}

/// The main screen with HDR turned on, as it is then read.
fn in_hdr() -> Screen {
    device::with_fake(|f| {
        f.screens[0].can.hdr = true;
        if let Some(hdr) = &mut f.screens[0].hdr {
            hdr.on = true;
        }
    });
    device::screens().remove(0)
}

/// Which of Before and After the page has chosen.
fn chosen(s: &SettingsWindow) -> Option<String> {
    let snap = s.view().snapshot().expect("the page is shown");
    snap.elements
        .into_iter()
        .map(|e| e.access)
        .find(|a| a.selected == Some(true) && (a.name == "Before" || a.name == "After"))
        .map(|a| a.name)
}

/// How many times an HDR or colour profile was kept.
fn kept_times(lab: &Lab) -> usize {
    lab.log().iter().filter(|l| l.starts_with("keep")).count()
}

/// In HDR the full-screen brightness reached no profile, the page had
/// Before chosen while After was on, and the next calibration began on
/// values the screen did not have.
#[test]
fn an_hdr_calibration_is_what_the_next_one_begins_on() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("hdr", false);
    let screen = in_hdr();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let light = || device::with_fake(|f| f.lights.get(&screen.id).copied()).flatten();
    start(&ui, &s, "Full calibration", STUDIO);
    press(&ui, Some(Role::Button), "It looks right");
    slide(&ui, "Peak brightness", VK_RIGHT, 10);
    press(&ui, Some(Role::Button), "It looks right");
    slide(&ui, "Full-screen brightness", VK_RIGHT, 5);
    press(&ui, Some(Role::Button), "It looks right");
    press(&ui, Some(Role::Button), "It looks right");
    assert_eq!(calibrate::step(), Some(4));
    proved(&ui);
    let told = light().expect("an HDR profile is kept");
    assert_eq!((told.peak, told.full), (700.0, 450.0));
    press(&ui, Some(Role::Button), "Done");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(chosen(&s).as_deref(), Some("After"));

    // Before, and the page opened again; then After.
    let outcome = vanta::screen_results::load().remove(&screen.id).unwrap();
    device::show_outcome(&screen, &outcome, false);
    assert_eq!(light(), None);
    drop(s);
    display::forget();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert_eq!(chosen(&s).as_deref(), Some("Before"));
    assert_eq!(device::values(&screen).get(Control::HdrPeak), 600.0);
    device::show_outcome(&screen, &outcome, true);
    assert_eq!(light(), Some(told));

    // The next one begins there; with nothing moved the profile stays as
    // it is.
    let before = kept_times(&lab);
    start(&ui, &s, "Quick check", STUDIO);
    let (begun, _) = calibrate::values().unwrap();
    assert_eq!(
        (begun.get(Control::HdrPeak), begun.get(Control::HdrFull)),
        (700.0, 450.0)
    );
    for _ in 0..3 {
        press(&ui, Some(Role::Button), "It looks right");
    }
    proved(&ui);
    assert!(card_says("Nothing: the screen already looked right."));
    press(&ui, Some(Role::Button), "Done");
    assert_eq!(kept_times(&lab), before);
    assert_eq!(light(), Some(told));
    let last = vanta::screen_results::load().remove(&screen.id).unwrap();
    assert_eq!(last.profile, outcome.profile);
}

/// An HDR calibration in which nothing was moved left a profile all the
/// same.
#[test]
fn an_hdr_calibration_that_moves_nothing_keeps_no_profile() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("hdr-none", false);
    let screen = in_hdr();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let profile = || device::with_fake(|f| f.profiles.get(&screen.id).cloned()).flatten();
    start(&ui, &s, "Quick check", STUDIO);
    for _ in 0..3 {
        press(&ui, Some(Role::Button), "It looks right");
    }
    proved(&ui);
    assert!(card_says("Nothing: the screen already looked right."));
    assert_eq!((profile(), kept_times(&lab)), (None, 0));
    // A step back and a value moved: kept; moved back again: gone again.
    press(&ui, Some(Role::Button), "Back");
    slide(&ui, "Colour saturation", VK_RIGHT, 5);
    press(&ui, Some(Role::Button), "It looks right");
    proved(&ui);
    assert!(profile().is_some());
    press(&ui, Some(Role::Button), "Back");
    slide(&ui, "Colour saturation", VK_LEFT, 5);
    press(&ui, Some(Role::Button), "It looks right");
    proved(&ui);
    assert_eq!(profile(), None);
    press(&ui, Some(Role::Button), "Done");
    let outcome = vanta::screen_results::load().remove(&screen.id).unwrap();
    assert_eq!(outcome.profile, "");
}

/// A calibration kept under the ID of another screen, as an older VANTA
/// could, stayed on that screen for good.
#[test]
fn another_screens_calibration_is_taken_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("stray", false);
    let all = screens();
    let (own, stray) = (&all[1], &all[2]);
    gamma(own);
    gamma(stray);
    let mut kept = vanta::screen_results::load();
    kept.get_mut(&stray.id).unwrap().name = "Studio Display".into();
    vanta::screen_results::save(&kept);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert!(curve(stray) == Some(ColorAdjust::default().ramp()));
    assert_eq!(device::values(stray).colour, ColorAdjust::default());
    let left: Vec<String> = vanta::screen_results::load().into_keys().collect();
    assert_eq!(left, [own.id.as_str()]);
    let shown = names(&s);
    assert!(shown.iter().any(|n| *n == format!("Undo: {LAPTOP}")));
    assert!(
        !shown.iter().any(|n| *n == format!("Undo: {PROJECTOR}")),
        "{shown:?}"
    );
}

/// Two screens of one model could not be told apart, on the page or in the
/// wizard.
#[test]
fn screens_of_one_name_are_told_apart() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("twins", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    device::with_fake(|f| f.screens[2].name = "Studio Display".into());
    display::follow();
    wait(&ui, 300);
    settle(&ui);
    let shown = names(&s);
    let twin = PROJECTOR.replace("Projector", "Studio Display");
    let twin = twin.as_str();
    for text in [twin, &format!("Quick check: {STUDIO}")] {
        assert!(shown.iter().any(|n| n == text), "{text} in {shown:?}");
    }
    start(&ui, &s, "Quick check", twin);
    assert!(card_says(twin), "{:?}", card());
}

/// The wizard kept the place and the handle its screen had when it began,
/// and set another screen, or none, once Windows had moved them.
#[test]
fn the_wizard_closes_when_its_screen_is_another() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("moved", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    start(&ui, &s, "Quick check", STUDIO);
    slide(&ui, "Brightness", VK_RIGHT, 5);
    // Another screen gone is none of its business.
    device::with_fake(|f| f.screens.truncate(2));
    display::follow();
    assert!(calibrate::is_open());
    assert_eq!(lab.log().last().map(String::as_str), Some("brightness 55"));
    // Its own with another handle: closed, and back as it was.
    device::with_fake(|f| f.screens[0].hmonitor = 9);
    display::follow();
    assert!(!calibrate::is_open());
    assert_eq!(lab.log().last().map(String::as_str), Some("brightness 50"));
    wait(&ui, 300);
    settle(&ui);
    let read = display::screens().expect("read again");
    assert_eq!((read.len(), read[0].hmonitor), (2, 9));
    // Its own gone: closed, and nothing sent after it.
    start(&ui, &s, "Quick check", LAPTOP);
    slide(&ui, "Brightness (Windows)", VK_RIGHT, 3);
    device::with_fake(|f| f.screens.truncate(1));
    display::follow();
    assert!(!calibrate::is_open());
    assert_eq!(lab.log().last().map(String::as_str), Some("panel 73"));
}

/// A level or a curve that was refused went unsaid.
#[test]
fn what_is_refused_is_said_in_the_wizard_and_on_the_page() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("refused", false);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    device::with_fake(|f| f.refuses = true);
    start(&ui, &s, "Quick check", STUDIO);
    let level = "Brightness: the screen didn't answer.";
    let curve = "Colour curve: the graphics card didn't take it.";
    slide(&ui, "Brightness", VK_RIGHT, 3);
    assert!(card_says(level), "{:?}", card());
    press(&ui, Some(Role::Button), "It looks right");
    press(&ui, Some(Role::Button), "It looks right");
    slide(&ui, "Gamma", VK_RIGHT, 2);
    assert!(card_says(curve), "{:?}", card());
    // It takes the next one: the line is what changed again.
    device::with_fake(|f| f.refuses = false);
    slide(&ui, "Gamma", VK_RIGHT, 1);
    assert!(card_says("Gamma: 1.00 → 1.03"), "{:?}", card());
    // Closed, and what goes back is refused too: the page says so.
    device::with_fake(|f| f.refuses = true);
    escape(&ui);
    wait(&ui, 300);
    settle(&ui);
    let both = format!("{level} {curve}");
    let shown = names(&s);
    assert!(shown.contains(&both), "{shown:?}");
    // A calibration of it that is taken: nothing to say any more.
    device::with_fake(|f| f.refuses = false);
    start(&ui, &s, "Quick check", STUDIO);
    escape(&ui);
    wait(&ui, 300);
    settle(&ui);
    assert!(!names(&s).contains(&both));
}

/// The page and the wizard in both languages, the page in both themes,
/// written to `VANTA_SHOTS`: the wizard with its pattern under it, as the
/// screen shows them.
#[test]
#[ignore = "pictures for the design gate"]
fn display_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let ui = Ui::new().unwrap();
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        for theme in [Theme::Dark, Theme::Light] {
            let _lab = Lab::new("shots", false);
            let s = page(&ui, theme, direction);
            let look = if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            };
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(out.join(format!("display-{lang}-{look}.bmp")), image.bmp()).unwrap();
            if theme == Theme::Light {
                continue;
            }
            // The wizard: each step of the full calibration, then the
            // result.
            start(&ui, &s, "Full calibration", STUDIO);
            let shot = |name: &str| {
                wait(&ui, 300);
                settle(&ui);
                let pattern = calibrate::pattern().unwrap();
                let window = calibrate::window().unwrap();
                let card = common::capture(window.hwnd().unwrap(), false).unwrap();
                let (cx, cy) = window.position().unwrap();
                let [left, top, ..] = screens()[0].rect;
                let mut whole = common::Image {
                    width: pattern.width as i32,
                    height: pattern.height as i32,
                    bgra: pattern.bgra.clone(),
                };
                for y in 0..card.height {
                    for x in 0..card.width {
                        let px = card.at(x, y);
                        // PrintWindow draws what the card's window leaves
                        // bare (its rounded corners) black; the screen
                        // shows what is under it there.
                        let corner = (x < CORNER || x >= card.width - CORNER)
                            && (y < CORNER || y >= card.height - CORNER);
                        if px[3] == 0 || (corner && px[..3] == [0, 0, 0]) {
                            continue;
                        }
                        let (wx, wy) = (cx - left + x, cy - top + y);
                        let i = ((wy * whole.width + wx) * 4) as usize;
                        let a = u32::from(px[3]);
                        for (to, from) in whole.bgra[i..i + 3].iter_mut().zip(&px[..3]) {
                            let under = u32::from(*to);
                            *to = ((u32::from(*from) + under * (255 - a) / 255).min(255)) as u8;
                        }
                    }
                }
                std::fs::write(out.join(format!("calibrate-{lang}{name}.bmp")), whole.bmp())
                    .unwrap();
            };
            shot("-1-black");
            slide(&ui, tr("Brightness"), VK_RIGHT, 12);
            shot("-1-black-moved");
            press(&ui, Some(Role::Button), tr("It looks right"));
            press(&ui, Some(Role::Button), tr("Still not right"));
            shot("-2-white-help");
            press(&ui, Some(Role::Button), tr("It looks right"));
            slide(&ui, tr("Gamma"), VK_RIGHT, 10);
            shot("-3-gamma");
            for (i, name) in ["-4-contrast", "-5-sharpness", "-6-gradients", "-7-colour"]
                .iter()
                .enumerate()
            {
                press(&ui, Some(Role::Button), tr("It looks right"));
                if i == 3 {
                    slide(&ui, tr("Warmth"), VK_RIGHT, 20);
                }
                shot(name);
            }
            press(&ui, Some(Role::Button), tr("It looks right"));
            proved(&ui);
            shot("-8-result");
            calibrate::close();
            wait(&ui, 300);
        }
    }
}
