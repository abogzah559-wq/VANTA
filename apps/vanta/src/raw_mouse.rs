//! The mouse's raw input. Windows sends a device's raw input to one window
//! of a program, that of the last who asked, and to nobody once any of them
//! stops asking. Two parts of VANTA want the mouse's: the shortcuts on its
//! side buttons (`home/heard.rs`) and a window being dragged
//! (`window_snap.rs`). Both ask here: the drag has it while it lasts, and
//! the shortcuts get it back.
//!
//! `#![allow(unsafe_code)]`: raw input is a Win32 call with no safe wrapper.
#![allow(unsafe_code)]

use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::{
    RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE,
};

use crate::lock_ext::LockSafe;

/// Who asks; the later in this list has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Shortcuts = 0,
    Drag = 1,
}

/// The windows that ask (0: none), by [`Who`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Asked([isize; 2]);

impl Asked {
    /// The window that has it.
    fn has(self) -> isize {
        self.0.into_iter().rev().find(|w| *w != 0).unwrap_or(0)
    }

    /// `who` asks for it at `window` (0: no more). The window to tell
    /// Windows of (0: none), when that changes.
    fn ask(&mut self, who: Who, window: isize) -> Option<isize> {
        let before = self.has();
        self.0[who as usize] = window;
        let now = self.has();
        (now != before).then_some(now)
    }
}

static ASKED: Mutex<Asked> = Mutex::new(Asked([0; 2]));

/// `who` wants the mouse's raw input at `window`, also with another program
/// in front, or (none) no longer does.
pub fn ask(who: Who, window: Option<HWND>) {
    let mut asked = ASKED.lock_safe();
    let Some(now) = asked.ask(who, window.map_or(0, |w| w.0 as isize)) else {
        return;
    };
    let device = RAWINPUTDEVICE {
        // The generic desktop page's mouse.
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if now != 0 {
            RIDEV_INPUTSINK
        } else {
            RIDEV_REMOVE
        },
        hwndTarget: HWND(now as *mut std::ffi::c_void),
    };
    let size = std::mem::size_of::<RAWINPUTDEVICE>() as u32;
    // SAFETY: one device description of the size given.
    if let Err(e) = unsafe { RegisterRawInputDevices(&[device], size) } {
        crate::log::error("the mouse's raw input", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One window dragged, and the shortcuts on the mouse's side buttons
    /// were dead until VANTA started again.
    #[test]
    fn the_shortcuts_have_the_mouse_again_after_a_drag() {
        let mut a = Asked::default();
        assert_eq!(a.ask(Who::Shortcuts, 7), Some(7));
        assert_eq!(a.ask(Who::Drag, 9), Some(9));
        assert_eq!(a.ask(Who::Drag, 0), Some(7));
        assert_eq!(a.ask(Who::Shortcuts, 0), Some(0));
        // Turned on and off while a window is dragged.
        assert_eq!(a.ask(Who::Drag, 9), Some(9));
        assert_eq!(a.ask(Who::Shortcuts, 7), None);
        assert_eq!(a.ask(Who::Shortcuts, 0), None);
        assert_eq!(a.ask(Who::Drag, 0), Some(0));
        assert_eq!(a.ask(Who::Drag, 0), None);
    }
}
