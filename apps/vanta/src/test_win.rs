//! Test-only: real top-level windows for the Win32 window helpers' tests
//! (#702), and the windows-crate checks those tests compare with — an
//! independent binding, so the checks don't change when the code under test
//! moves off `winapi`.

#![allow(unsafe_code)]

use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{HWND, RECT};
use ::windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowRect, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Ends the tests when the desktop hangs.
#[macro_use]
#[path = "../../../crates/vanta-ui/tests/common/desktop_guard.rs"]
mod desktop_guard;
guard_from_the_start!(desktop_guard::start);

/// A popup window owned by the test thread, off every screen, with no
/// taskbar button (`WS_EX_TOOLWINDOW`); destroyed when dropped. Use it on
/// the thread that made it. The thread works in physical pixels, as the
/// app does (it is aware of each screen's scale), so on a scaled screen a
/// position reads back as it was set.
pub struct TestWindow {
    pub hwnd: HWND,
}

impl TestWindow {
    /// A hidden window with a title unique to this process and `name`.
    pub fn hidden(name: &str) -> Self {
        let title = format!("vanta-test-702-{name}-{}", std::process::id());
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: changes only how this thread's windows and window calls
        // see the screen's scale.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        // SAFETY: "STATIC" is a system class (nothing to register); `wide` is
        // NUL-terminated and outlives the call; no parent, menu, instance or
        // parameter.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR(wide.as_ptr()),
                WS_POPUP,
                -32000,
                -32000,
                120,
                80,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a test window");
        Self { hwnd }
    }

    /// The handle as the helpers take it.
    pub fn raw(&self) -> isize {
        self.hwnd.0 as isize
    }

    pub fn rect(&self) -> RECT {
        let mut r = RECT::default();
        // SAFETY: `r` is a valid, writable RECT; our own window.
        unsafe { GetWindowRect(self.hwnd, &mut r) }.expect("GetWindowRect");
        r
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: the window this value made, on the same thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
