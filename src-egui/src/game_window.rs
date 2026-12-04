//! What the overlay needs to know about the window in front, and keeping the
//! overlay out of captures.
//!
//! Window handles here may be stale; user32 validates them and fails
//! harmlessly (see `win_opacity`).

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// The desktop and the taskbar are not games, even when they fill a screen.
const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// True when `window` covers `monitor` entirely.
pub fn covers(window: [i32; 4], monitor: [i32; 4]) -> bool {
    window[0] <= monitor[0]
        && window[1] <= monitor[1]
        && window[2] >= monitor[2]
        && window[3] >= monitor[3]
}

/// True while the window in front is full screen (a game, a video) and is
/// not the desktop, the taskbar or one of this app's own windows.
pub fn foreground_is_fullscreen() -> bool {
    foreground_fullscreen_screen().is_some()
}

/// The screen (left, top, right, bottom) the window in front fills, when
/// it is full screen and not the desktop, the taskbar or this app's own.
pub fn foreground_fullscreen_screen() -> Option<[i32; 4]> {
    // SAFETY: no arguments; a null window is checked below.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `hwnd` is from the system and `pid` a valid out-pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    // SAFETY: no arguments.
    if pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let mut class = [0u16; 64];
    // SAFETY: `class` is a writable buffer of the length passed.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if SHELL_CLASSES.contains(&class.as_str()) {
        return None;
    }
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out-pointer; a stale window fails.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return None;
    }
    // SAFETY: plain value argument.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is sized and writable.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return None;
    }
    let m = info.rcMonitor;
    let screen = [m.left, m.top, m.right, m.bottom];
    covers([rect.left, rect.top, rect.right, rect.bottom], screen).then_some(screen)
}

/// Keeps `hwnd` out of screenshots, recordings and streams (`on`), or lets
/// it be captured again. Windows 10 2004 and later; a no-op before.
pub fn exclude_from_capture(hwnd: isize, on: bool) -> bool {
    if hwnd == 0 {
        return false;
    }
    // A development build can be told to stay visible to screenshots, so
    // its own panels can be checked in them.
    let on =
        on && !(cfg!(debug_assertions) && std::env::var_os("TZT_RIG_SHOW_IN_CAPTURE").is_some());
    let affinity = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    // SAFETY: plain value arguments; user32 validates the handle.
    unsafe { SetWindowDisplayAffinity(HWND(hwnd as *mut _), affinity) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::covers;

    #[test]
    fn a_window_covers_its_screen_only_when_it_spans_it() {
        let screen = [0, 0, 2560, 1440];
        assert!(covers([0, 0, 2560, 1440], screen));
        // Borderless windows often overhang by a few pixels.
        assert!(covers([-8, -8, 2568, 1448], screen));
        assert!(!covers([0, 0, 2560, 1400], screen));
        assert!(!covers([100, 0, 2560, 1440], screen));
    }
}
