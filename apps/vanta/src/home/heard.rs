//! The shortcuts Windows' hotkeys cannot hold (`07` P5): a modifier pressed
//! on its own (Right Ctrl) and the mouse's buttons 4 and 5, with any
//! modifiers. They are heard through Windows' raw input at the tray's
//! window (`RIDEV_INPUTSINK`), not through a hook (`08`: no input hook while
//! a game is in front): nothing waits for VANTA and nothing is taken, the
//! program in front gets the key or the button as well. The keyboard is
//! heard only while a key alone is a shortcut, the mouse only while one of
//! its buttons is, or such a key is down.
//!
//! A modifier alone counts when it comes up with no other key pressed and
//! the mouse not used since it went down (files are picked with Ctrl and
//! the mouse; the Shortcuts page records it so); a button when it
//! goes down, and so a modifier that lasts as long as it is held (push to
//! talk).
//!
//! `#![allow(unsafe_code)]`: raw input is Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::RefCell;

use vanta_core::shortcut::{Mods, Shortcut, MOUSE_4, MOUSE_5};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT,
};

use crate::raw_mouse::Who;

/// Raw input's kinds of device (`RIM_TYPEMOUSE`, `RIM_TYPEKEYBOARD`).
const MOUSE: u32 = 0;
const KEYBOARD: u32 = 1;
/// A key coming up; a key of the extended set (`RI_KEY_BREAK`, `RI_KEY_E0`).
const BREAK: u16 = 1;
const E0: u16 = 2;
/// Buttons 4 and 5 going down (`RI_MOUSE_BUTTON_4_DOWN`, `_5_DOWN`).
const BUTTON_4: u16 = 0x0040;
const BUTTON_5: u16 = 0x0100;
/// The left, right and middle buttons going down, and the wheel turned
/// either way (`RI_MOUSE_LEFT_BUTTON_DOWN` and so on).
const USED: u16 = 0x0001 | 0x0004 | 0x0010 | 0x0400 | 0x0800;

/// The Win keys and the sided Shift, Ctrl and Alt.
fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x5B | 0x5C | 0xA0..=0xA5)
}

/// What is wanted and what was pressed (no Windows in it).
#[derive(Default)]
pub struct Matcher {
    wanted: Vec<(i32, Shortcut)>,
    /// Those that last as long as they are held.
    lasting: Vec<i32>,
    /// A modifier down, with the others held then, and whether another key
    /// went down since, or the mouse was used.
    pending: Option<(u32, Mods, bool)>,
}

impl Matcher {
    /// `id` is now `chord`'s (none: is let go).
    pub fn set(&mut self, id: i32, chord: Option<Shortcut>) {
        self.wanted.retain(|(i, _)| *i != id);
        if let Some(c) = chord {
            self.wanted.push((id, c));
        }
    }

    /// `id` lasts as long as it is held.
    pub fn lasts(&mut self, id: i32) {
        if !self.lasting.contains(&id) {
            self.lasting.push(id);
        }
    }

    /// A modifier is down that is a shortcut if it comes up alone.
    fn waits(&self) -> bool {
        let Some((vk, held, false)) = self.pending else {
            return false;
        };
        let id = self.find(Shortcut::new(held, vk));
        id.is_some_and(|i| !self.lasting.contains(&i))
    }

    /// Whether a key alone is wanted, and whether the mouse is.
    pub fn needs(&self) -> (bool, bool) {
        let mouse = |c: &Shortcut| matches!(c.vk, MOUSE_4 | MOUSE_5);
        (
            self.wanted.iter().any(|(_, c)| !mouse(c)),
            self.wanted.iter().any(|(_, c)| mouse(c)) || self.waits(),
        )
    }

    fn find(&self, chord: Shortcut) -> Option<i32> {
        self.wanted
            .iter()
            .find(|(_, c)| *c == chord)
            .map(|(i, _)| *i)
    }

    /// Key `vk` (its side told) went down or up, the other modifiers being
    /// `held`: the shortcut it completes.
    pub fn key(&mut self, vk: u32, down: bool, held: Mods) -> Option<i32> {
        if !is_modifier(vk) {
            if down {
                if let Some(p) = self.pending.as_mut() {
                    p.2 = true;
                }
            }
            return None;
        }
        if down {
            match self.pending {
                // Held: Windows repeats it.
                Some((v, _, _)) if v == vk => return None,
                _ => self.pending = Some((vk, held, false)),
            }
            let id = self.find(Shortcut::new(held, vk));
            return id.filter(|i| self.lasting.contains(i));
        }
        match self.pending.take() {
            Some((v, mods, false)) if v == vk => {
                let id = self.find(Shortcut::new(mods, vk));
                id.filter(|i| !self.lasting.contains(i))
            }
            other => {
                // Another modifier came up: the one down stays.
                if other.is_some_and(|(v, _, _)| v != vk) {
                    self.pending = other;
                }
                None
            }
        }
    }

    /// The mouse was used: a modifier that is down is not alone.
    pub fn used(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            p.2 = true;
        }
    }

    /// Mouse button `vk` went down with `held`.
    pub fn button(&mut self, vk: u32, held: Mods) -> Option<i32> {
        self.used();
        self.find(Shortcut::new(held, vk))
    }
}

thread_local! {
    static HEARD: RefCell<Heard> = RefCell::default();
}

#[derive(Default)]
struct Heard {
    matcher: Matcher,
    /// The tray's window, which hears them.
    window: HWND,
    /// What Windows is asked for now: the keyboard, the mouse.
    asked: (bool, bool),
}

impl Heard {
    /// Asks Windows for what is needed now, and no longer for the rest.
    fn ask(&mut self) {
        let needs = self.matcher.needs();
        if needs.0 != self.asked.0 {
            listen(self.window, needs.0);
        }
        if needs.1 != self.asked.1 {
            let window = needs.1.then_some(self.window);
            crate::raw_mouse::ask(Who::Shortcuts, window);
        }
        self.asked = needs;
    }
}

/// `id` is now heard as `chord` at `window` (none: no longer).
pub fn hold(window: HWND, id: i32, chord: Option<Shortcut>) {
    HEARD.with(|h| {
        let mut h = h.borrow_mut();
        h.matcher.set(id, chord);
        if super::microphone_mute::lasts(id) {
            h.matcher.lasts(id);
        }
        h.window = window;
        h.ask();
    });
}

/// Asks Windows for the keyboard at `window`, or stops asking.
fn listen(window: HWND, on: bool) {
    let device = RAWINPUTDEVICE {
        // The generic desktop page's keyboard.
        usUsagePage: 1,
        usUsage: 6,
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { window } else { HWND::default() },
    };
    let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
    // SAFETY: one device description of the size given.
    let asked = unsafe { RegisterRawInputDevices(&[device], size) };
    if let Err(e) = asked {
        crate::log::error("shortcuts", &e);
    }
}

/// The modifiers held now, but `except`'s own kind.
fn held(except: u32) -> Mods {
    // SAFETY: plain reads of the keys' state.
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    Mods {
        ctrl: !matches!(except, 0xA2 | 0xA3) && down(0x11),
        alt: !matches!(except, 0xA4 | 0xA5) && down(0x12),
        shift: !matches!(except, 0xA0 | 0xA1) && down(0x10),
        win: !matches!(except, 0x5B | 0x5C) && (down(0x5B) || down(0x5C)),
    }
}

/// One `WM_INPUT` (its `lParam`): the shortcut it completes.
pub fn input(handle: LPARAM) -> Option<i32> {
    let mut input = RAWINPUT::default();
    let mut size = std::mem::size_of::<RAWINPUT>() as u32;
    // SAFETY: a live out value of the size given.
    let got = unsafe {
        GetRawInputData(
            HRAWINPUT(handle.0 as *mut std::ffi::c_void),
            RID_INPUT,
            Some((&raw mut input).cast()),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if got == u32::MAX || got == 0 {
        return None;
    }
    match input.header.dwType {
        KEYBOARD => {
            // SAFETY: the header says this is the keyboard's part.
            let k = unsafe { input.data.keyboard };
            let vk = match u32::from(k.VKey) {
                0x10 if k.MakeCode == 0x36 => 0xA1,
                0x10 => 0xA0,
                0x11 if k.Flags & E0 != 0 => 0xA3,
                0x11 => 0xA2,
                0x12 if k.Flags & E0 != 0 => 0xA5,
                0x12 => 0xA4,
                vk => vk,
            };
            let down = k.Flags & BREAK == 0;
            HEARD.with(|h| {
                let mut h = h.borrow_mut();
                let id = h.matcher.key(vk, down, held(vk));
                h.ask();
                id
            })
        }
        MOUSE => {
            // SAFETY: the header says this is the mouse's part.
            let flags = unsafe { input.data.mouse.Anonymous.Anonymous.usButtonFlags };
            HEARD.with(|h| {
                let mut h = h.borrow_mut();
                let id = if flags & BUTTON_4 != 0 {
                    h.matcher.button(MOUSE_4, held(0))
                } else if flags & BUTTON_5 != 0 {
                    h.matcher.button(MOUSE_5, held(0))
                } else if flags & USED != 0 {
                    h.matcher.used();
                    None
                } else {
                    // It only moved.
                    return None;
                };
                h.ask();
                id
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIGHT_CTRL: u32 = 0xA3;

    #[test]
    fn a_modifier_alone_counts_when_it_comes_up_with_nothing_between() {
        let mut m = Matcher::default();
        m.set(7, Shortcut::parse("Right Ctrl"));
        assert_eq!(m.needs(), (true, false));
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), None);
        // Held, Windows repeats it.
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), None);
        assert_eq!(m.key(RIGHT_CTRL, false, Mods::NONE), Some(7));
        // With a key between, it was Ctrl+C.
        m.key(RIGHT_CTRL, true, Mods::NONE);
        m.key(0x43, true, Mods::CTRL);
        m.key(0x43, false, Mods::CTRL);
        assert_eq!(m.key(RIGHT_CTRL, false, Mods::NONE), None);
        // The left one is another key.
        m.key(0xA2, true, Mods::NONE);
        assert_eq!(m.key(0xA2, false, Mods::NONE), None);
    }

    /// Files picked with Right Ctrl and the mouse muted the microphone.
    #[test]
    fn a_modifier_held_for_the_mouse_is_not_alone() {
        let mut m = Matcher::default();
        m.set(7, Shortcut::parse("Right Ctrl"));
        m.key(RIGHT_CTRL, true, Mods::NONE);
        assert_eq!(m.needs(), (true, true), "the mouse is heard meanwhile");
        m.used();
        assert_eq!(m.needs(), (true, false));
        assert_eq!(m.key(RIGHT_CTRL, false, Mods::NONE), None);
        // The next time it is alone.
        m.key(RIGHT_CTRL, true, Mods::NONE);
        assert_eq!(m.key(RIGHT_CTRL, false, Mods::NONE), Some(7));
        assert_eq!(m.needs(), (true, false));
        // Another modifier is no shortcut; one that lasts has counted.
        m.key(0xA2, true, Mods::NONE);
        assert_eq!(m.needs(), (true, false));
        m.key(0xA2, false, Mods::NONE);
        m.lasts(7);
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), Some(7));
        assert_eq!(m.needs(), (true, false));
    }

    #[test]
    fn one_that_lasts_counts_as_it_goes_down() {
        let mut m = Matcher::default();
        m.set(9, Shortcut::parse("Right Ctrl"));
        m.lasts(9);
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), Some(9));
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), None, "repeated");
        assert_eq!(m.key(RIGHT_CTRL, false, Mods::NONE), None);
        assert_eq!(m.key(RIGHT_CTRL, true, Mods::NONE), Some(9));
    }

    #[test]
    fn a_modifier_with_another_held_is_its_own_shortcut() {
        let mut m = Matcher::default();
        m.set(1, Shortcut::parse("Shift+Right Alt"));
        // Shift down first, then Right Alt, up first.
        m.key(0xA0, true, Mods::NONE);
        let shift = Mods {
            shift: true,
            ..Mods::NONE
        };
        m.key(0xA5, true, shift);
        assert_eq!(m.key(0xA5, false, Mods::NONE), Some(1));
        m.key(0xA0, false, Mods::NONE);
        // Right Alt alone is not it.
        m.key(0xA5, true, Mods::NONE);
        assert_eq!(m.key(0xA5, false, Mods::NONE), None);
    }

    #[test]
    fn a_button_counts_as_it_goes_down_with_what_is_held() {
        let mut m = Matcher::default();
        m.set(2, Shortcut::parse("Mouse 4"));
        m.set(3, Shortcut::parse("Ctrl+Mouse 5"));
        assert_eq!(m.needs(), (false, true));
        assert_eq!(m.button(MOUSE_4, Mods::NONE), Some(2));
        assert_eq!(m.button(MOUSE_5, Mods::NONE), None);
        assert_eq!(m.button(MOUSE_5, Mods::CTRL), Some(3));
        m.set(2, None);
        m.set(3, None);
        assert_eq!(m.needs(), (false, false));
    }
}
