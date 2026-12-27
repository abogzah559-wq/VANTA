//! What VANTA does to other programs' windows while it runs, from outside
//! them (`07` P2's handy extras, 0.1.0's): a window made see-through, and
//! one kept on top of the others; both put back when the choice is turned
//! off or VANTA quits. And which Windows this is.

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use crate::lock_ext::LockSafe;
    use std::sync::Mutex;
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::Graphics::Gdi::{
        RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// What a window is, to the mouse and the keep-on-top shortcut.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Over {
        /// Windows' taskbar, on any screen.
        Taskbar,
        /// The desktop.
        Desktop,
        /// VANTA's settings window (or another it opens as an app's).
        Settings,
        /// What VANTA stands on the screen: the bar, the island, a panel.
        Vanta,
        /// Another program's.
        App,
        /// No window.
        Nothing,
    }

    pub fn over(root: HWND) -> Over {
        if root.is_invalid() {
            return Over::Nothing;
        }
        let mut buf = [0u16; 64];
        // SAFETY: the buffer's length is passed.
        let n = unsafe { GetClassNameW(root, &mut buf) };
        match String::from_utf16_lossy(&buf[..n.max(0) as usize]).as_str() {
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => return Over::Taskbar,
            "Progman" | "WorkerW" => return Over::Desktop,
            _ => {}
        }
        // SAFETY: plain window queries and a valid out-pointer.
        let (ours, stands) = unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(root, Some(&mut pid));
            let ex = GetWindowLongW(root, GWL_EXSTYLE) as u32;
            (
                pid == GetCurrentProcessId(),
                ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0,
            )
        };
        match (ours, stands) {
            (true, true) => Over::Vanta,
            (true, false) => Over::Settings,
            _ => Over::App,
        }
    }

    /// A window VANTA made see-through, and what it was before: whether it
    /// was a layered one, and how solid.
    struct Before {
        window: isize,
        layered: bool,
        alpha: u8,
    }

    /// The windows VANTA made see-through, and the ones it pinned on top:
    /// kept so they can be put back.
    static SEE_THROUGH: Mutex<Vec<Before>> = Mutex::new(Vec::new());
    static PINNED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    /// The least a window is left to be seen: 20 %.
    const FAINTEST: f32 = 51.0;

    /// How solid a window of `alpha` is after `notches` of the wheel, 10 %
    /// each.
    pub fn stepped(alpha: u8, notches: f32) -> u8 {
        (f32::from(alpha) + notches * 25.5)
            .round()
            .clamp(FAINTEST, 255.0) as u8
    }

    /// How `hwnd` is layered: its colour key, how solid it is and which of
    /// them count. `None`: it draws itself see-through
    /// (`UpdateLayeredWindow`), which would stop working.
    fn layer_of(hwnd: HWND) -> Option<(COLORREF, u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS)> {
        let (mut key, mut alpha) = (COLORREF(0), 255u8);
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        // SAFETY: three valid places for the answers.
        unsafe {
            GetLayeredWindowAttributes(hwnd, Some(&mut key), Some(&mut alpha), Some(&mut flags))
        }
        .ok()?;
        if flags.0 & LWA_ALPHA.0 == 0 {
            alpha = 255;
        }
        Some((key, alpha, flags))
    }

    /// `hwnd` more or less see-through by so many notches of the wheel.
    /// Solid again, it is as it was. Can wait on the window's program: call
    /// it off the mouse's thread.
    pub fn change_opacity(hwnd: HWND, notches: f32) {
        let mut seen = SEE_THROUGH.lock_safe();
        // SAFETY: a plain window query.
        let layered = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_LAYERED.0 != 0;
        let (key, alpha, flags) = if layered {
            let Some(l) = layer_of(hwnd) else {
                return;
            };
            l
        } else {
            (COLORREF(0), 255, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0))
        };
        let next = stepped(alpha, notches);
        let window = hwnd.0 as isize;
        if next == alpha {
            return;
        }
        if !seen.iter().any(|b| b.window == window) {
            seen.push(Before {
                window,
                layered,
                alpha,
            });
        }
        if next == 255 {
            if let Some(i) = seen.iter().position(|b| b.window == window && !b.layered) {
                solid(&seen.remove(i));
                return;
            }
        }
        // SAFETY: plain window calls; a window gone meanwhile makes them
        // fail.
        unsafe {
            if !layered {
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as i32);
            }
            let _ = SetLayeredWindowAttributes(
                hwnd,
                key,
                next,
                LAYERED_WINDOW_ATTRIBUTES_FLAGS(flags.0 | LWA_ALPHA.0),
            );
        }
    }

    /// One window as it was before VANTA made it see-through.
    fn solid(b: &Before) {
        let hwnd = HWND(b.window as *mut _);
        // SAFETY: a window handle; one that is gone is skipped.
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                return;
            }
            if b.layered {
                if let Some((key, _, flags)) = layer_of(hwnd) {
                    let _ = SetLayeredWindowAttributes(hwnd, key, b.alpha, flags);
                }
            } else {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                // Solid to the eye; the rest would wait for its program.
                if IsHungAppWindow(hwnd).as_bool() {
                    return;
                }
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                SetWindowLongW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as i32));
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN,
                );
            }
        }
    }

    /// Every window VANTA made see-through is as it was.
    pub fn restore_opacity() {
        for b in std::mem::take(&mut *SEE_THROUGH.lock_safe()) {
            solid(&b);
        }
    }

    /// Every window VANTA pinned on top is let go.
    pub fn restore_on_top() {
        for h in std::mem::take(&mut *PINNED.lock_safe()) {
            // SAFETY: a window handle; one that is gone makes the call fail.
            let _ = unsafe { pin(HWND(h as *mut _), false) };
        }
    }

    /// # Safety
    /// Any window handle will do: one that is gone makes the call fail.
    unsafe fn pin(hwnd: HWND, on: bool) -> windows::core::Result<()> {
        let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: as the caller says; neither its place nor its size moves,
        // and its program is not waited for.
        unsafe {
            SetWindowPos(
                hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        }
    }

    /// Keeps `hwnd` on top of the others, or lets it go when it is; whether
    /// it is now. `None`: not a window to pin (the desktop, the taskbar,
    /// VANTA's bar), or Windows would not.
    pub fn toggle_window(hwnd: HWND) -> Option<bool> {
        if !matches!(over(hwnd), Over::App | Over::Settings) {
            return None;
        }
        // SAFETY: plain window calls on a window from Windows.
        unsafe {
            let on = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0;
            pin(hwnd, on).ok()?;
            let h = hwnd.0 as isize;
            let mut pinned = PINNED.lock_safe();
            pinned.retain(|p| *p != h);
            if on {
                pinned.push(h);
            }
            Some(on)
        }
    }

    /// The title of the window in front, as its program wrote it.
    pub fn title_in_front() -> String {
        let mut text = [0u16; 256];
        // SAFETY: a buffer of its own, its length passed.
        let n = unsafe { GetWindowTextW(GetForegroundWindow(), &mut text) };
        String::from_utf16_lossy(&text[..n.max(0) as usize])
    }

    pub fn toggle_on_top() -> Option<bool> {
        // SAFETY: no arguments.
        toggle_window(unsafe { GetForegroundWindow() })
    }
}

#[cfg(windows)]
pub use win::{change_opacity, over, restore_opacity, title_in_front, toggle_window, Over};

/// Windows' build number (22000 and up is Windows 11), read once. A debug
/// build can be shown as another Windows (`TZT_RIG_AS_BUILD=19045`), to see
/// which options that Windows gets; nothing should be applied that way.
pub fn windows_build() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        #[cfg(debug_assertions)]
        if let Some(b) = std::env::var("TZT_RIG_AS_BUILD")
            .ok()
            .and_then(|b| b.parse().ok())
        {
            return b;
        }
        #[cfg(windows)]
        {
            use winreg::enums::HKEY_LOCAL_MACHINE;
            winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
                .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
                .ok()
                .and_then(|b| b.trim().parse().ok())
                .unwrap_or(19045)
        }
        #[cfg(not(windows))]
        19045
    })
}

/// True on Windows 11.
pub fn is_windows_11() -> bool {
    windows_build() >= 22000
}

/// Puts back the windows VANTA changed while it ran: the see-through ones
/// as they were, the pinned ones let go. When VANTA quits, and part of
/// "Reset everything".
pub fn restore_windows() {
    #[cfg(windows)]
    {
        win::restore_opacity();
        win::restore_on_top();
    }
}

/// Pins the window in front on top (or unpins it): whether it is on top
/// now, or `None` when there is no window to pin.
pub fn toggle_on_top() -> Option<bool> {
    #[cfg(windows)]
    return win::toggle_on_top();
    #[cfg(not(windows))]
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::win::stepped;

    #[test]
    fn a_notch_is_a_tenth_and_a_window_never_goes_out_of_sight() {
        assert_eq!(stepped(255, -1.0), 230);
        assert_eq!(stepped(230, 1.0), 255);
        assert_eq!(stepped(255, 1.0), 255);
        assert_eq!(stepped(60, -5.0), 51);
        // Part of a notch, from a touchpad.
        assert_eq!(stepped(200, -0.25), 194);
    }
}
