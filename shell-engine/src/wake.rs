//! What tells the engine's thread that Explorer may have put its own window
//! effect back on the taskbar: another window coming to the front, a window
//! shown or hidden from view by the shell (Start, search, the task view),
//! and Windows saying a colour, a theme or a screen changed. The thread
//! sleeps between these; nothing is looked at on a timer.
//!
//! Only while a see-through taskbar is chosen: with Windows' own look
//! nothing is listened to at all.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
    RegisterClassExW, MSG, PM_REMOVE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Something happened after which the effect is laid again.
static NEWS: AtomicBool = AtomicBool::new(false);

/// True once since the last call if anything was heard.
pub(crate) fn heard() -> bool {
    NEWS.swap(false, Ordering::AcqRel)
}

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const OBJID_WINDOW: i32 = 0;

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    // A window as a whole, not a part of one.
    if object == OBJID_WINDOW && child == 0 {
        NEWS.store(true, Ordering::Release);
    }
}

const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_THEMECHANGED: u32 = 0x031A;
const WM_DWMCOMPOSITIONCHANGED: u32 = 0x031E;
const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;

/// The messages Windows sends every top-level window when a look changes.
pub(crate) fn is_news(message: u32) -> bool {
    matches!(
        message,
        WM_DISPLAYCHANGE
            | WM_SETTINGCHANGE
            | WM_THEMECHANGED
            | WM_DWMCOMPOSITIONCHANGED
            | WM_DWMCOLORIZATIONCOLORCHANGED
    )
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if is_news(m) {
        NEWS.store(true, Ordering::Release);
    }
    // SAFETY: the default handling of a message for this window.
    unsafe { DefWindowProcW(h, m, w, l) }
}

const CLASS: PCWSTR = w!("VantaShellNews");

/// The listening, for as long as it is kept: dropped, nothing is heard.
pub(crate) struct Ears {
    hooks: Vec<HWINEVENTHOOK>,
    window: Option<HWND>,
}

impl Ears {
    /// Starts listening on this thread (which must take its messages: see
    /// [`take_messages`]).
    pub(crate) fn open() -> Ears {
        let mut hooks = Vec::new();
        // SAFETY: hooks whose callback is in this library, delivered on
        // this thread's own messages; a plain hidden window of ours.
        unsafe {
            for (from, to) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            ] {
                let hook =
                    SetWinEventHook(from, to, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
                if !hook.is_invalid() {
                    hooks.push(hook);
                }
            }
            let window = GetModuleHandleW(None).ok().and_then(|module| {
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    ..Default::default()
                };
                // A second registration fails harmlessly.
                RegisterClassExW(&class);
                // Top-level (never shown), so Windows' broadcasts reach it.
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    CLASS,
                    PCWSTR::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .ok()
            });
            Ears { hooks, window }
        }
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        // SAFETY: this thread's own hooks and window.
        unsafe {
            for hook in self.hooks.drain(..) {
                let _ = UnhookWinEvent(hook);
            }
            if let Some(window) = self.window.take() {
                let _ = DestroyWindow(window);
            }
        }
    }
}

/// Takes every message waiting for this thread (the events arrive as
/// messages).
pub(crate) fn take_messages() {
    let mut msg = MSG::default();
    // SAFETY: this thread's own message queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

/// How many more times the effect is laid after something was heard, a
/// quarter of a second apart: Explorer puts its own back a moment after the
/// event, not with it.
pub(crate) const ECHOES: u32 = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_of_look_are_news() {
        for m in [0x007E, 0x001A, 0x031A, 0x031E, 0x0320] {
            assert!(is_news(m), "{m:#x}");
        }
        // Paint, a timer, a key, the mouse: nothing to do with the look.
        for m in [0x000F, 0x0113, 0x0100, 0x0200, 0x0000] {
            assert!(!is_news(m), "{m:#x}");
        }
    }

    #[test]
    fn news_is_told_once() {
        NEWS.store(true, Ordering::Release);
        assert!(heard());
        assert!(!heard());
    }
}
