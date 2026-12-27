//! Windows' file dialogs, over the window that asks for one.
//!
//! Windows writes its dialog in its own language only for an owner laid out
//! the way that language reads. On an Arabic Windows, an owner laid out left
//! to right gets the dialog in English, left to right (seen on Windows 11,
//! build 26300). VANTA's windows mirror what they hold themselves and stay
//! left to right for Windows; so there the dialog is given a hidden owner
//! laid out right to left, which the window that asks owns.
//!
//! A dialog waits until it is closed: [`over`] runs on a thread of its own.

#![allow(unsafe_code)]

use std::num::NonZeroIsize;

use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Globalization::{
    GetLocaleInfoW, GetThreadUILanguage, LOCALE_IREADINGLAYOUT, LOCALE_RETURN_NUMBER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, SetForegroundWindow, WS_EX_LAYOUTRTL, WS_EX_TOOLWINDOW, WS_POPUP,
};

pub use rfd::FileDialog;

/// A dialog's owner: the window that asks for it, which the dialog stays
/// over and holds until it closes.
#[derive(Clone, Copy)]
pub struct Owner(NonZeroIsize);

impl Owner {
    /// The window in front, if it is one of VANTA's: asked at the click,
    /// while the window clicked is in front.
    pub fn clicked() -> Option<Self> {
        // SAFETY: plain queries.
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0;
        // SAFETY: as above, into a local.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != std::process::id() {
            return None;
        }
        Self::of(hwnd)
    }

    fn of(hwnd: HWND) -> Option<Self> {
        NonZeroIsize::new(hwnd.0 as isize).map(Self)
    }

    fn hwnd(self) -> HWND {
        HWND(self.0.get() as *mut _)
    }
}

impl raw_window_handle::HasWindowHandle for Owner {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        let raw = raw_window_handle::RawWindowHandle::Win32(
            raw_window_handle::Win32WindowHandle::new(self.0),
        );
        // SAFETY: one of this process's windows; the dialog only owns
        // through it while open, and Windows checks a handle gone stale.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

impl raw_window_handle::HasDisplayHandle for Owner {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}

/// Runs `ask` with a dialog over `owner`; what it gives.
pub fn over<R>(owner: Option<Owner>, ask: impl FnOnce(FileDialog) -> R) -> R {
    // SAFETY: a plain query.
    let mirrored = right_to_left(unsafe { GetThreadUILanguage() })
        .then(|| Mirrored::over(owner))
        .flatten();
    let mut dialog = FileDialog::new();
    if let Some(parent) = mirrored.as_ref().map(|m| m.window).or(owner) {
        dialog = dialog.set_parent(&parent);
    }
    ask(dialog)
}

/// `name` as a kind of file in the dialog's list, which Windows lays out
/// left to right in every language: «نسخة VANTA الاحتياطية» kept in order.
pub fn kind(name: &str) -> String {
    vanta_ui::text::window_title(name)
}

/// Whether Windows' language `lang` reads right to left.
fn right_to_left(lang: u16) -> bool {
    let mut layout = 0u32;
    // SAFETY: with `LOCALE_RETURN_NUMBER` it writes one u32, as two UTF-16
    // units, into `layout`.
    let got = unsafe {
        let units = std::slice::from_raw_parts_mut((&raw mut layout).cast::<u16>(), 2);
        GetLocaleInfoW(
            u32::from(lang),
            LOCALE_IREADINGLAYOUT | LOCALE_RETURN_NUMBER,
            Some(units),
        )
    };
    got > 0 && layout == 1
}

/// A hidden window laid out right to left where `owner` is, which owns it.
/// The dialog holds this one, so `owner` is held while it lives.
struct Mirrored {
    window: Owner,
    owner: Option<Owner>,
}

impl Mirrored {
    fn over(owner: Option<Owner>) -> Option<Self> {
        let mut r = RECT::default();
        // SAFETY: into a local; a window of a system class, owned by
        // `owner`, destroyed on this thread when this is dropped.
        let window = unsafe {
            if let Some(o) = owner {
                let _ = GetWindowRect(o.hwnd(), &mut r);
            }
            CreateWindowExW(
                WS_EX_LAYOUTRTL | WS_EX_TOOLWINDOW,
                w!("Static"),
                None,
                WS_POPUP,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                owner.map(Owner::hwnd),
                None,
                None,
                None,
            )
        };
        let window = Owner::of(window.ok()?)?;
        // Held only if it was free: whoever held it before lets it go.
        let owner = owner.filter(|o| {
            // SAFETY: one of this process's windows.
            !unsafe { EnableWindow(o.hwnd(), false) }.as_bool()
        });
        Some(Self { window, owner })
    }
}

impl Drop for Mirrored {
    fn drop(&mut self) {
        // SAFETY: windows of this process; `window` was made on this
        // thread. `owner` is let go first, so that it is the one in front
        // once `window` is gone.
        unsafe {
            if let Some(o) = self.owner {
                let _ = EnableWindow(o.hwnd(), true);
                if IsWindowVisible(o.hwnd()).as_bool() {
                    let _ = SetForegroundWindow(o.hwnd());
                }
            }
            let _ = DestroyWindow(self.window.hwnd());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongPtrW, IsWindow, GWL_EXSTYLE, GW_OWNER,
    };

    #[test]
    fn arabic_and_hebrew_read_right_to_left() {
        for (lang, rtl) in [
            (0x0401, true),  // Arabic (Saudi Arabia)
            (0x040D, true),  // Hebrew
            (0x0409, false), // English (United States)
            (0x0411, false), // Japanese
        ] {
            assert_eq!(right_to_left(lang), rtl, "{lang:#x}");
        }
    }

    #[test]
    fn a_kind_of_file_reads_in_its_own_direction() {
        assert_eq!(kind("مستند PDF"), "\u{202b}مستند PDF\u{202c}");
        assert_eq!(kind("PDF document"), "PDF document");
    }

    /// On an Arabic Windows a plain owner got the dialog in English.
    #[test]
    fn the_dialog_s_owner_is_mirrored_and_holds_the_window_that_asked() {
        // SAFETY: a hidden window of this thread's, destroyed below;
        // queries.
        unsafe {
            let asked = CreateWindowExW(
                Default::default(),
                w!("Static"),
                None,
                WS_POPUP,
                -4000,
                -3000,
                500,
                400,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let owner = Owner::of(asked);
            let m = Mirrored::over(owner).unwrap();
            let window = m.window.hwnd();
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
            assert_ne!(style & WS_EX_LAYOUTRTL.0, 0, "left to right");
            assert_eq!(GetWindow(window, GW_OWNER).unwrap(), asked);
            assert!(!IsWindowVisible(window).as_bool());
            let (mut a, mut b) = (RECT::default(), RECT::default());
            GetWindowRect(asked, &mut a).unwrap();
            GetWindowRect(window, &mut b).unwrap();
            assert_eq!(a, b, "the dialog opens by the window that asked");
            assert!(!IsWindowEnabled(asked).as_bool(), "not held");
            drop(m);
            assert!(IsWindowEnabled(asked).as_bool(), "still held");
            assert!(!IsWindow(Some(window)).as_bool());

            // Held by another before: left as it was.
            let _ = EnableWindow(asked, false);
            drop(Mirrored::over(owner).unwrap());
            assert!(!IsWindowEnabled(asked).as_bool());
            DestroyWindow(asked).unwrap();
        }
    }
}
