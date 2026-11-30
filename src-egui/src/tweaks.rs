//! Small Windows tweaks, done from outside (nothing is injected into
//! Explorer or any other program): the mouse wheel over the taskbar changes
//! the volume, and a shortcut keeps any window on top of the others.

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetAncestor, GetClassNameW, GetMessageW, GetWindowLongW, SetWindowPos,
        SetWindowsHookExW, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST,
        MSG, MSLLHOOKSTRUCT, SWP_NOMOVE, SWP_NOSIZE, WH_MOUSE_LL, WM_MOUSEWHEEL, WS_EX_TOPMOST,
    };

    /// The wheel over the taskbar sets the volume (read by the hook).
    static VOLUME_WHEEL: AtomicBool = AtomicBool::new(false);

    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 64];
        // SAFETY: the buffer's length is passed.
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn over_taskbar(pt: POINT) -> bool {
        // SAFETY: plain window queries.
        let root = unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) };
        matches!(
            class_of(root).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL && VOLUME_WHEEL.load(Ordering::Relaxed) {
            // SAFETY: for WH_MOUSE_LL, lparam points at an MSLLHOOKSTRUCT.
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            if over_taskbar(info.pt) {
                let delta = ((info.mouseData >> 16) & 0xFFFF) as u16 as i16;
                let step = f32::from(delta) / 120.0 * 0.02;
                // Off the hook's thread: the hook must return at once.
                std::thread::spawn(move || tzt_core::microphone::nudge_speakers(step));
                return LRESULT(1);
            }
        }
        // SAFETY: passes the event on, as every hook must.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    pub fn set_volume_wheel(on: bool) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        VOLUME_WHEEL.store(on, Ordering::Relaxed);
        if !on || STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("taskbar-wheel".into())
            .spawn(|| {
                // SAFETY: a low-level hook needs this thread's message loop,
                // which runs below for the life of the app.
                unsafe {
                    if SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0).is_err() {
                        return;
                    }
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
                }
            });
    }

    /// Keeps the window in front on top of the others, or lets it go.
    /// Returns whether it is on top now.
    pub fn toggle_on_top() -> Option<bool> {
        // SAFETY: plain window calls on the foreground window.
        unsafe {
            let hwnd = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let on = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0;
            let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
            SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE).ok()?;
            Some(on)
        }
    }
}

/// Turns the taskbar volume wheel on or off.
pub fn set_volume_wheel(on: bool) {
    #[cfg(windows)]
    win::set_volume_wheel(on);
    #[cfg(not(windows))]
    let _ = on;
}

/// Pins the window in front on top (or unpins it); `None` when there is
/// no window to pin.
pub fn toggle_on_top() -> Option<bool> {
    #[cfg(windows)]
    return win::toggle_on_top();
    #[cfg(not(windows))]
    None
}
