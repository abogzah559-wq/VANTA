//! The Shortcuts page (`07` P5) with Windows' hotkeys stood in for
//! ([`vanta::home::keys::use_fake`]): nothing here holds a real key or
//! installs a hook; the keys are fed to the field as its hooks would hear
//! them. A data folder of its own; a window of its own, off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::keys::{self, Fake};
use vanta::home::settings::{Place, SettingsWindow};
use vanta::home::{pages, shortcuts};
use vanta::i18n::tr;
use vanta_core::shortcut::{Action, Shortcut, Shortcuts};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::hotkey::hear;
use vanta_ui::widgets::Access;
use vanta_ui::widgets::Role;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

const PAGE: &str = "Shortcuts";
const OVERLAY: &str = "Show or hide the overlay";
const ISLAND: &str = "Open or close the island";
const WIDGETS: &str = "Open the widgets panel";
const SETTINGS: &str = "Open VANTA's settings";

const VK_SPACE: u16 = 0x20;
const VK_ENTER: u16 = 0x0D;
const LCTRL: u16 = 0xA2;
const RCTRL: u16 = 0xA3;
const LALT: u16 = 0xA4;
const LSHIFT: u16 = 0xA0;
const LWIN: u16 = 0x5B;
const F13: u16 = 0x7C;

/// A data folder of the test's own (`VANTA_DATA_DIR`) and the stand-in
/// for Windows' hotkeys while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
}

impl Lab {
    fn new(what: &str, fake: Fake) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-keys-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        keys::use_fake(Some(fake));
        shortcuts::forget();
        vanta_ui::widgets::allow_hooks(false);
        Lab { dir, before }
    }

    fn log(&self) -> Vec<String> {
        keys::with_fake(|f| f.log.clone()).unwrap_or_default()
    }

    fn stored(&self) -> Shortcuts {
        vanta_core::settings::load_settings(&self.dir).shortcuts
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        keys::use_fake(None);
        shortcuts::forget();
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn chord(text: &str) -> Shortcut {
    Shortcut::parse(text).unwrap()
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
        shortcuts::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    let view = s.view().clone();
    let shown = ui
        .run_until(
            move || {
                view.snapshot()
                    .is_some_and(|snap| snap.elements.iter().any(|e| e.access.name == tr(SETTINGS)))
            },
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(shown, "the page is built");
    settle(ui);
    s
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

/// The field of `action`: its shortcut and what it says under it.
fn field(s: &SettingsWindow, action: &str) -> (String, String) {
    let a = access(s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == tr(action) && a.value.is_some())
        .unwrap_or_else(|| panic!("no field for {action}"));
    (a.value.unwrap_or_default(), a.description)
}

/// The node of the button named `name` (`index`: which, of those).
fn button(s: &SettingsWindow, name: &str) -> vanta_ui::layout::NodeId {
    access(s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == tr(name) && a.value.is_none())
        .unwrap_or_else(|| panic!("no button {name}"))
        .node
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

/// Space on the button named `name`, focused first.
fn press(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    s.window().focus(Some(button(s, name)), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 150);
    settle(ui);
}

/// Records `keys` in `action`'s field: focused, Space, the keys down in
/// turn and up the other way, then Enter; waits for the page built again.
fn record(ui: &Rc<Ui>, s: &SettingsWindow, action: &str, keys: &[u16]) {
    let node = access(s)
        .into_iter()
        .find(|a| a.role == Role::Button && a.name == tr(action) && a.value.is_some())
        .unwrap()
        .node;
    s.window().focus(Some(node), Some(true));
    settle(ui);
    key(s, VK_SPACE);
    wait(ui, 100);
    assert_eq!(
        field(s, action).0,
        tr("Press the new shortcut…"),
        "{action} records"
    );
    for &vk in keys {
        assert!(hear(vk, true), "{vk:#x} heard");
    }
    for &vk in keys.iter().rev() {
        hear(vk, false);
    }
    wait(ui, 100);
    hear(VK_ENTER, true);
    hear(VK_ENTER, false);
    // The page is built again once the change is handled.
    wait(ui, 400);
    settle(ui);
}

#[test]
fn each_action_shows_its_shortcut_and_the_panic_key_is_fixed() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("page", Fake::default());
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert_eq!(field(&s, OVERLAY), ("Alt+E".into(), String::new()));
    assert_eq!(field(&s, ISLAND).0, "Alt+I");
    assert_eq!(field(&s, WIDGETS).0, "Alt+W");
    assert_eq!(field(&s, SETTINGS).0, "None");
    let names: Vec<String> = access(&s)
        .into_iter()
        .flat_map(|a| [a.name, a.description])
        .collect();
    // The panic key, read as the text it is, and its caps.
    for text in [
        "VANTA's panic key",
        "In an emergency",
        "Ctrl",
        "Alt",
        "Shift",
        "V",
        "Restore defaults",
        "Cheat sheet",
        "Gives every action the shortcut it had when VANTA came.",
    ] {
        assert!(names.iter().any(|n| n == text), "{text} in {names:?}");
    }
}

/// The keys of a panel that is off are left to other programs: the row
/// says so, and no more once it is on.
#[test]
fn a_shortcut_of_something_that_is_off_says_so() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("asleep", Fake::default());
    let was = vanta::widgets::current();
    let turn = |on: bool| {
        let mut s = vanta::widgets::current();
        s.on = on;
        vanta::widgets::save(&s);
        vanta::home::widgets_panel::hold();
    };
    let ui = Ui::new().unwrap();
    turn(true);
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert_eq!(field(&s, WIDGETS), ("Alt+W".into(), String::new()));
    turn(false);
    wait(&ui, 300);
    let (keys, says) = field(&s, WIDGETS);
    assert_eq!(keys, "Alt+W");
    assert!(says.starts_with("The widgets panel is off"), "{says:?}");
    turn(true);
    wait(&ui, 300);
    assert_eq!(field(&s, WIDGETS).1, "");
    vanta::widgets::save(&was);
}

#[test]
fn a_new_shortcut_is_kept_held_and_said_with_its_caution() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("kept", Fake::default());
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);

    // F13 on its own.
    record(&ui, &s, OVERLAY, &[F13]);
    assert_eq!(field(&s, OVERLAY), ("F13".into(), String::new()));
    assert_eq!(lab.stored().overlay, Some(chord("F13")));
    assert!(
        lab.log().iter().any(|l| l == "hold 1 F13"),
        "{:?}",
        lab.log()
    );
    // The focus is back on the field.
    let focused = s.window().focused();
    assert_eq!(
        access(&s)
            .into_iter()
            .find(|a| Some(a.node) == focused)
            .map(|a| a.name),
        Some(tr(OVERLAY).to_owned())
    );

    // A modifier on its own, for the settings window.
    record(&ui, &s, SETTINGS, &[RCTRL]);
    assert_eq!(field(&s, SETTINGS).0, "Right Ctrl");
    assert_eq!(lab.stored().settings, Some(chord("Right Ctrl")));
    assert!(lab.log().iter().any(|l| l == "hold 4 Right Ctrl"));

    // With the Windows key: kept, with a caution.
    record(&ui, &s, ISLAND, &[LWIN, F13 + 1]);
    assert_eq!(
        field(&s, ISLAND),
        (
            "Win+F14".into(),
            tr("Windows may take shortcuts with the Windows key before VANTA.").into()
        )
    );
    assert_eq!(lab.stored().island, Some(chord("Win+F14")));

    // A key that types: kept, with what it costs.
    record(&ui, &s, WIDGETS, &[0x51]);
    assert_eq!(
        field(&s, WIDGETS),
        (
            "Q".into(),
            tr("This key types in other programs; while VANTA has it, they don't get it.").into()
        )
    );
}

#[test]
fn windows_own_keys_the_panic_key_and_another_programs_are_refused() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new(
        "refused",
        Fake {
            taken: vec![chord("Ctrl+Alt+K"), chord("Alt+W")],
            ..Fake::default()
        },
    );
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);

    record(&ui, &s, OVERLAY, &[LWIN, 0x4C]);
    assert_eq!(
        field(&s, OVERLAY),
        (
            "Alt+E".into(),
            "Windows keeps Win+L: it locks the PC. Press other keys.".into()
        )
    );
    record(&ui, &s, OVERLAY, &[LCTRL, LALT, LSHIFT, 0x56]);
    assert_eq!(
        field(&s, OVERLAY).1,
        "Ctrl+Alt+Shift+V is VANTA's panic key and can't do anything else. Press other keys."
    );
    record(&ui, &s, OVERLAY, &[LCTRL, LALT, 0x4B]);
    assert_eq!(
        field(&s, OVERLAY),
        (
            "Alt+E".into(),
            "Another program already holds Ctrl+Alt+K, so the one before stays.".into()
        )
    );
    // Nothing was kept.
    assert_eq!(lab.stored().overlay, Some(chord("Alt+E")));
    assert!(!lab
        .log()
        .iter()
        .any(|l| l.starts_with("hold 1 ") && l != "hold 1 Alt+E"));

    // A shortcut Windows refused when VANTA held it says so at once.
    keys::with_fake(|f| f.refused.push(Action::Widgets));
    shortcuts::forget();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert_eq!(
        field(&s, WIDGETS).1,
        "Another program holds this shortcut, so it does nothing now. Press other keys."
    );
    // That program ended: opened again, the page has them work.
    keys::with_fake(|f| f.taken.clear());
    page(&ui, Theme::Dark, Direction::Ltr);
    assert!(!keys::refused(Action::Widgets));
}

#[test]
fn a_shortcut_another_action_has_waits_for_swap_or_replace() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("taken", Fake::default());
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);

    // Left waiting while another field changes: it goes, and its note
    // with it.
    record(&ui, &s, OVERLAY, &[LALT, 0x49]);
    assert!(access(&s).iter().any(|a| a.name == "Swap"));
    record(&ui, &s, SETTINGS, &[F13]);
    assert_eq!(field(&s, OVERLAY), ("Alt+E".into(), String::new()));
    assert!(!access(&s).iter().any(|a| a.name == "Swap"));

    // The island's Alt+I, for the overlay.
    record(&ui, &s, OVERLAY, &[LALT, 0x49]);
    assert_eq!(
        field(&s, OVERLAY),
        (
            "Alt+I".into(),
            "“Open or close the island” already uses this shortcut.".into()
        )
    );
    assert_eq!(lab.stored().overlay, Some(chord("Alt+E")));
    let swap = access(&s)
        .into_iter()
        .find(|a| a.name == "Swap")
        .expect("Swap");
    assert_eq!(
        swap.description,
        "“Open or close the island” gets Alt+E instead."
    );
    assert_eq!(s.window().focused(), Some(swap.node), "Swap has the focus");
    press(&ui, &s, "Swap");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(lab.stored().overlay, Some(chord("Alt+I")));
    assert_eq!(lab.stored().island, Some(chord("Alt+E")));
    assert_eq!(field(&s, OVERLAY), ("Alt+I".into(), String::new()));
    assert_eq!(field(&s, ISLAND).0, "Alt+E");
    assert!(!access(&s).iter().any(|a| a.name == "Swap"));

    // The widgets' Alt+W, replaced: the widgets panel has none.
    record(&ui, &s, OVERLAY, &[LALT, 0x57]);
    press(&ui, &s, "Replace");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(lab.stored().overlay, Some(chord("Alt+W")));
    assert_eq!(lab.stored().widgets, None);
    assert_eq!(field(&s, WIDGETS).0, "None");

    // Restore defaults puts them all back.
    press(&ui, &s, "Restore defaults");
    wait(&ui, 300);
    settle(&ui);
    assert_eq!(lab.stored(), Shortcuts::default());
    assert_eq!(field(&s, OVERLAY).0, "Alt+E");
    assert_eq!(field(&s, WIDGETS).0, "Alt+W");
}

#[test]
fn the_cheat_sheet_lists_every_shortcut_and_prints() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("sheet", Fake::default());
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    press(&ui, &s, "Cheat sheet");
    let names: Vec<String> = access(&s).into_iter().map(|a| a.name).collect();
    assert!(names.iter().any(|n| n == "Print"), "{names:?}");
    // The lines roll: "Print" has its place in the window.
    let print = s.view().snapshot().unwrap().elements;
    let print = print.iter().find(|e| e.access.name == "Print").unwrap();
    let low = print.rect.y + print.rect.h;
    assert!(low <= s.window().size().1, "{low}");
    // Print has the focus: Space prints.
    key(&s, VK_SPACE);
    wait(&ui, 200);
    let printed = lab.dir.join("shortcuts.html");
    assert!(
        lab.log()
            .iter()
            .any(|l| *l == format!("print {}", printed.display())),
        "{:?}",
        lab.log()
    );
    let html = std::fs::read_to_string(&printed).unwrap();
    for text in [OVERLAY, ISLAND, WIDGETS, SETTINGS, "VANTA's panic key"] {
        assert!(html.contains(text), "{text}");
    }
    assert!(html.contains("<kbd>Alt</kbd> + <kbd>E</kbd>"));
}

/// The page in both languages and both themes, then a shortcut waiting
/// for Swap or Replace and the cheat sheet open (dark), written to
/// `VANTA_SHOTS`.
#[test]
#[ignore = "pictures for the design gate"]
fn shortcuts_shots() {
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
            let _lab = Lab::new("shots", Fake::default());
            let s = page(&ui, theme, direction);
            let shot = |name: &str| {
                wait(&ui, 300);
                settle(&ui);
                let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
                std::fs::write(
                    out.join(format!("shortcuts-{name}-{lang}-{look}.bmp")),
                    image.bmp(),
                )
                .unwrap();
            };
            shot("page");
            let i = pages::index_of(PAGE).unwrap();
            let scroll = s.frame(i).unwrap().scroll().clone();
            scroll.scroll_to((0.0, 10_000.0), false);
            shot("end");
            scroll.scroll_to((0.0, 0.0), false);
            // A shortcut another action has, waiting.
            record(&ui, &s, OVERLAY, &[LALT, 0x49]);
            // The focus ring off the buttons, for the picture.
            s.window().focus(None, Some(false));
            shot("taken");
            if theme == Theme::Light {
                continue;
            }
            record(&ui, &s, SETTINGS, &[LWIN, 0x4C]);
            s.window().focus(None, Some(false));
            shot("windows");
            press(&ui, &s, "Cheat sheet");
            shot("sheet");
        }
    }
}
