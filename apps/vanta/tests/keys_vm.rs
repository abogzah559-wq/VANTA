//! Every shortcut of the Shortcuts page pressed for real (`08` R1): the
//! whole way from the keyboard through Windows to what each one does. The
//! lab VM only (`VANTA_VM=1`), with real input, one step at a time
//! (`VANTA_STEP`); a data folder of the test's own.
//!
//! Steps: `windows` (what opens and closes: the overlay, the island, the
//! widgets panel, the settings window, the capture panel, the gallery, the
//! part of the screen; a window kept on top), `chords` (a shortcut
//! changed, cleared, a key alone, the mouse's button 4), `microphone`
//! (muted, talked and muted by a held key, as Windows says), `recorder`
//! (what each of its keys asks of it; a screenshot on the clipboard).
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::time::Duration;

use page_lab::Lab;
use vanta::home::capture_host::{self, Press};
use vanta::home::{
    capture_gallery, capture_panel, capture_part, island, keys, overlay, pages, shortcuts,
    widgets_panel,
};
use vanta::{recorder_host, widgets};
use vanta_capture::shot::dib;
use vanta_capture::win::shots::{self, Shot};
use vanta_core::settings::Settings;
use vanta_core::shortcut::{Action, Mods, Shortcut, MOUSE_4};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const F13: u32 = 0x7C;
const RIGHT_CTRL: u32 = 0xA3;

fn send(input: INPUT_0, kind: INPUT_TYPE) {
    let input = INPUT {
        r#type: kind,
        Anonymous: input,
    };
    // SAFETY: one filled input and its size.
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "Windows took the input");
    std::thread::sleep(Duration::from_millis(15));
}

fn key(vk: u32, down: bool) {
    let extended = matches!(vk, 0xA3 | 0xA5 | 0x5B | 0x5C);
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    // SAFETY: maps a key's code; no memory is passed.
    let scan = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) } as u16;
    send(
        INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk as u16),
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
        INPUT_KEYBOARD,
    );
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: u32) {
    send(
        INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: data,
                dwFlags: flags,
                ..Default::default()
            },
        },
        INPUT_MOUSE,
    );
}

/// The modifiers' keys, in the order they go down.
fn modifiers(m: Mods) -> Vec<u32> {
    let all = [
        (m.ctrl, 0xA2),
        (m.alt, 0xA4),
        (m.shift, 0xA0),
        (m.win, 0x5B),
    ];
    all.into_iter().filter(|a| a.0).map(|a| a.1).collect()
}

fn down(chord: Shortcut) {
    for k in modifiers(chord.mods) {
        key(k, true);
    }
    key(chord.vk, true);
}

fn up(chord: Shortcut) {
    key(chord.vk, false);
    for k in modifiers(chord.mods).into_iter().rev() {
        key(k, false);
    }
}

fn press(chord: Shortcut) {
    down(chord);
    up(chord);
}

/// The app with every action's shortcut: VANTA's own where it has one, a
/// key with Ctrl and Shift for the others.
struct Pressed(Lab);

impl Pressed {
    fn new(change: impl FnOnce(&mut Settings)) -> Self {
        let lab = Lab::new(
            "keys",
            pages::index_of("Shortcuts").unwrap(),
            shortcuts::content(),
            |s| {
                s.overlay_enabled = true;
                s.island_enabled = true;
                let mods = Mods {
                    ctrl: true,
                    shift: true,
                    ..Mods::NONE
                };
                let mut free = F13..;
                for action in keys::SHOWN {
                    if s.shortcuts.get(action).is_none() {
                        let vk = free.next().unwrap();
                        // F13 to F24, then the numeric keypad.
                        let vk = if vk > 0x87 { vk - 0x88 + 0x60 } else { vk };
                        s.shortcuts.set(action, Some(Shortcut::new(mods, vk)));
                    }
                }
                change(s);
            },
        );
        lab.app.follow_overlay();
        lab.app.hold_shortcuts();
        for action in keys::SHOWN {
            assert!(!keys::refused(action), "{action:?} is another program's");
        }
        Self(lab)
    }

    fn chord(&self, action: Action) -> Shortcut {
        self.0.stored().shortcuts.get(action).expect("a shortcut")
    }

    /// Presses `action`'s shortcut; what `now` says is `to` soon after.
    fn turns(&self, action: Action, to: bool, now: impl Fn() -> bool + 'static) {
        assert_ne!(now(), to, "{action:?}: before the key");
        press(self.chord(action));
        assert!(
            self.0.until(10, move || now() == to),
            "{action:?} did not come to {to}"
        );
        println!("{action:?} ({}): {to}", self.chord(action));
        page_lab::wait(&self.0.ui, 500);
    }

    /// Presses `chord`; what `now` says stays.
    fn leaves(&self, what: &str, chord: Shortcut, now: impl Fn() -> bool) {
        let before = now();
        press(chord);
        page_lab::wait(&self.0.ui, 1000);
        assert_eq!(now(), before, "{what}");
        println!("{what}: nothing");
    }
}

/// The overlay shows: on its plate, or in the island's pill.
fn plate() -> bool {
    overlay::window().is_some_and(|w| w.visible()) || island::has_readings()
}

/// A window of another program in front: Character Map.
struct Other(HWND, std::process::Child);

impl Other {
    fn open(lab: &Lab) -> Self {
        let program = std::process::Command::new("charmap.exe").spawn().unwrap();
        // SAFETY: a class of Windows' own dialogs; a plain question.
        let found = || unsafe {
            let mut at = None;
            loop {
                let h = FindWindowExW(None, at, windows::core::w!("#32770"), None).ok()?;
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == program.id() && IsWindowVisible(h).as_bool() {
                    return Some(h);
                }
                at = Some(h);
            }
        };
        let mut h = None;
        for _ in 0..100 {
            page_lab::wait(&lab.ui, 100);
            h = found();
            if h.is_some() {
                break;
            }
        }
        let h = h.expect("Character Map opened");
        page_lab::wait(&lab.ui, 500);
        let mut r = RECT::default();
        // SAFETY: a valid place for the answer; then the pointer goes there.
        unsafe {
            GetWindowRect(h, &mut r).unwrap();
            SetCursorPos(r.left + 120, r.top + 15).unwrap();
        }
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        mouse(MOUSEEVENTF_LEFTUP, 0);
        page_lab::wait(&lab.ui, 800);
        // SAFETY: no arguments.
        assert_eq!(unsafe { GetForegroundWindow() }, h, "in front");
        Self(h, program)
    }

    fn on_top(&self) -> bool {
        // SAFETY: a plain question about a window.
        unsafe { GetWindowLongW(self.0, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        // SAFETY: a posted message; a window that is gone ignores it.
        let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let _ = self.1.wait();
    }
}

fn step_windows() {
    let p = Pressed::new(|_| {});
    let panel = |on: bool| {
        let mut saved = widgets::current();
        saved.on = on;
        widgets::save(&saved);
        widgets_panel::hold();
    };
    panel(true);
    p.0.app.hide_settings();
    assert!(p.0.until(10, plate), "no plate");
    p.turns(Action::Overlay, false, plate);
    p.turns(Action::Overlay, true, plate);
    p.turns(Action::Island, true, island::is_open);
    p.turns(Action::Island, false, island::is_open);
    p.turns(Action::Widgets, true, widgets_panel::is_open);
    p.turns(Action::Widgets, false, widgets_panel::is_open);
    p.turns(Action::CapturePanel, true, capture_panel::is_open);
    p.turns(Action::CapturePanel, false, capture_panel::is_open);
    p.turns(Action::Gallery, true, capture_gallery::is_open);
    p.turns(Action::Gallery, false, capture_gallery::is_open);
    p.turns(Action::ScreenshotPart, true, capture_part::is_open);
    press(Shortcut::new(Mods::NONE, 0x1B));
    assert!(p.0.until(5, || !capture_part::is_open()), "Esc leaves it");
    let settings = || {
        vanta::home::App::running()
            .and_then(|a| a.settings())
            .is_some_and(|s| s.window().visible())
    };
    p.turns(Action::Settings, true, settings);
    p.0.app.hide_settings();

    // Switched off, the widgets panel's key is anybody's again.
    panel(false);
    let chord = p.chord(Action::Widgets);
    p.leaves("the panel off", chord, widgets_panel::is_open);
    assert!(p.0.app.free(chord), "another program can have it");

    let other = Other::open(&p.0);
    let hwnd = other.0 .0 as isize;
    let top = move || {
        // SAFETY: a plain question about a window.
        unsafe { GetWindowLongW(HWND(hwnd as _), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
    };
    p.turns(Action::PinOnTop, true, top);
    p.turns(Action::PinOnTop, false, top);
    assert!(!other.on_top());
}

fn step_chords() {
    let p = Pressed::new(|_| {});
    p.0.app.hide_settings();
    assert!(p.0.until(10, plate), "no plate");
    let old = p.chord(Action::Overlay);
    let new = Shortcut::new(Mods::CTRL_ALT, 0x78);
    keys::set(Action::Overlay, Some(new));
    p.turns(Action::Overlay, false, plate);
    p.leaves("the one before", old, plate);
    p.turns(Action::Overlay, true, plate);
    keys::set(Action::Overlay, None);
    p.leaves("cleared", new, plate);
    assert!(p.0.app.free(new) && p.0.app.free(old));

    // A modifier alone: not with another key, not with a click.
    let alone = Shortcut::new(Mods::NONE, RIGHT_CTRL);
    keys::set(Action::Overlay, Some(alone));
    p.turns(Action::Overlay, false, plate);
    key(RIGHT_CTRL, true);
    press(Shortcut::new(Mods::NONE, 0x87));
    key(RIGHT_CTRL, false);
    page_lab::wait(&p.0.ui, 800);
    assert!(!plate(), "Ctrl with a key is not Ctrl alone");
    // The mouse is heard once the key is: a moment later, as by hand.
    key(RIGHT_CTRL, true);
    page_lab::wait(&p.0.ui, 200);
    mouse(MOUSEEVENTF_MIDDLEDOWN, 0);
    mouse(MOUSEEVENTF_MIDDLEUP, 0);
    key(RIGHT_CTRL, false);
    page_lab::wait(&p.0.ui, 800);
    assert!(!plate(), "Ctrl with a click is not Ctrl alone");
    p.turns(Action::Overlay, true, plate);

    // The mouse's button 4.
    keys::set(Action::Overlay, Some(Shortcut::new(Mods::NONE, MOUSE_4)));
    mouse(MOUSEEVENTF_XDOWN, 1);
    mouse(MOUSEEVENTF_XUP, 1);
    assert!(p.0.until(5, || !plate()), "button 4");
    keys::set(Action::Overlay, None);
    mouse(MOUSEEVENTF_XDOWN, 1);
    mouse(MOUSEEVENTF_XUP, 1);
    page_lab::wait(&p.0.ui, 800);
    assert!(!plate(), "button 4 let go");
    println!("chords: ok");
}

fn step_microphone() {
    use vanta_shell::audio;
    let p = Pressed::new(|_| {});
    let _sound = audio::watch(|_| {});
    assert!(
        p.0.until(10, || audio::latest().input.available),
        "no microphone here"
    );
    let muted = || audio::latest().input.muted;
    let was = muted();
    p.turns(Action::Microphone, !was, muted);
    p.turns(Action::Microphone, was, muted);
    if was {
        p.turns(Action::Microphone, false, muted);
    }
    // Held to mute: muted while it is, and on again after.
    let hush = p.chord(Action::HoldToMute);
    down(hush);
    assert!(p.0.until(5, muted), "muted while the key is held");
    page_lab::wait(&p.0.ui, 1500);
    assert!(muted(), "as long as it is held");
    up(hush);
    assert!(p.0.until(5, move || !muted()), "on again");
    // Held to talk: on while it is, and muted after.
    let talk = p.chord(Action::HoldToTalk);
    p.turns(Action::Microphone, true, muted);
    down(talk);
    assert!(p.0.until(5, move || !muted()), "on while the key is held");
    page_lab::wait(&p.0.ui, 1500);
    assert!(!muted(), "as long as it is held");
    up(talk);
    assert!(p.0.until(5, muted), "muted again");
    if !was {
        p.turns(Action::Microphone, false, muted);
    }
    println!("microphone: ok");
}

/// What each of the recorder's keys asks of it. (What the recorder then
/// does is `tests/capture_host.rs`'s, on a real card: the lab VM has none.)
fn step_recorder() {
    let p = Pressed::new(|_| {});
    recorder_host::keep_asks();
    let mut asks = 0;
    for (action, _, does) in capture_host::KEYS {
        let Press::Ask(ask) = does else {
            continue;
        };
        press(p.chord(action));
        page_lab::wait(&p.0.ui, 500);
        let asked = recorder_host::keep_asks();
        println!("{action:?} ({}): {asked:?}", p.chord(action));
        assert_eq!(asked, [ask], "{action:?}");
        asks += 1;
    }
    assert_eq!(asks, 11);

    // A screenshot on the clipboard, as another program finds it.
    let (width, height) = (5u32, 3u32);
    let bgra: Vec<u8> = (0..width * height * 4).map(|n| n as u8).collect();
    let shot = Shot {
        width,
        height,
        bgra: bgra.clone(),
        light: None,
    };
    shots::copy(&shot).unwrap();
    // SAFETY: the clipboard is opened and closed here; what it holds is
    // read no further than it is long.
    let there = unsafe {
        OpenClipboard(None).unwrap();
        let memory = HGLOBAL(GetClipboardData(8).unwrap().0);
        let long = GlobalSize(memory);
        let at = GlobalLock(memory).cast::<u8>();
        let there = std::slice::from_raw_parts(at, long).to_vec();
        let _ = GlobalUnlock(memory);
        CloseClipboard().unwrap();
        there
    };
    let picture = dib(width, height, &bgra);
    assert_eq!(there[..picture.len()], picture);
    println!("recorder: ok");
}

#[test]
#[ignore = "the lab VM: VANTA_VM=1 and VANTA_STEP"]
fn vm_step() {
    assert_eq!(std::env::var("VANTA_VM").as_deref(), Ok("1"));
    match std::env::var("VANTA_STEP").as_deref() {
        Ok("windows") => step_windows(),
        Ok("chords") => step_chords(),
        Ok("microphone") => step_microphone(),
        Ok("recorder") => step_recorder(),
        other => panic!("no step {other:?}"),
    }
}
