//! Win32 helpers for the WorkerW desktop-wallpaper layer.
//!
//! Reparents a borderless window into the desktop `WorkerW` — the window that
//! sits *between* the wallpaper and the desktop icons — so the dashboard becomes
//! part of the wallpaper and survives `Win+D`, fullscreen apps and screen
//! switches. This is the technique used by Wallpaper Engine and Lively.
//!
//! Used only by the standalone `vanta-wallpaper` host process (never the main
//! app): if Explorer restarts, the WorkerW hierarchy is destroyed along with any
//! child window, so reparenting our *main* window would kill the app. The host
//! polls [`is_attached`] each tick and calls [`attach`] again if it has been
//! detached; if the host window itself is destroyed, the host process exits and
//! the main app relaunches it.
//!
//! The caller passes a cached `HWND` (as `isize`) rather than a window title:
//! once reparented, the window is a *child* of WorkerW and `FindWindow` (which
//! only searches top-level windows) can no longer locate it. See
//! `docs/architecture.md`.

#![allow(unsafe_code)]

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WAIT_TIMEOUT, WPARAM};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetWindowRect,
    SendMessageTimeoutW, SetParent, SetWindowPos, GA_PARENT, SMTO_NORMAL, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER,
};

/// The undocumented Progman message that forces creation of the split `WorkerW`
/// sibling behind the desktop icons. Sending it is a no-op if it already exists.
const WM_SPAWN_WORKERW: u32 = 0x052C;

/// `None` for 0, else the window handle.
fn as_hwnd(hwnd: isize) -> Option<HWND> {
    (hwnd != 0).then_some(HWND(hwnd as *mut _))
}

/// Class name of `hwnd` as a Rust string (empty if the call fails).
fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buf is a valid fixed-size buffer; GetClassNameW returns the length.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// The first window after `after` (or the first) under `parent` (`None` =
/// top level) with this class; `None` if there is none.
fn find_child(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    // SAFETY: `class` is a static NUL-terminated string; the handles are
    // None or windows Windows returned (validated by user32).
    unsafe { FindWindowExW(parent, after, class, PCWSTR::null()) }.ok()
}

/// Ask Progman to create the split `WorkerW` sibling that hosts the wallpaper
/// behind the desktop icons. Idempotent.
fn spawn_workerw(progman: HWND) {
    let mut result: usize = 0;
    // Windows 10 builds differ in which form they answer: `0xD, 1` is the
    // one Explorer itself uses for the wallpaper slideshow's cross-fade,
    // `0, 0` the older one. Both are harmless when the split exists.
    for (wparam, lparam) in [(0xD, 1), (0, 0)] {
        // SAFETY: progman is a valid HWND; lpdwResult points at a local usize.
        unsafe {
            crate::counters::count("windows: broadcast");
            SendMessageTimeoutW(
                progman,
                WM_SPAWN_WORKERW,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_NORMAL,
                1000,
                Some(&mut result),
            );
        }
    }
}

/// Callback for the legacy `WorkerW` search: the wallpaper `WorkerW` is the
/// sibling that follows the top-level window owning the `SHELLDLL_DefView`
/// (desktop-icon) child. Used as a fallback on older Windows 10 builds where the
/// icon view is not a direct child of Progman.
unsafe extern "system" fn enum_workerw(top: HWND, lparam: LPARAM) -> BOOL {
    if find_child(Some(top), None, w!("SHELLDLL_DefView")).is_some() {
        if let Some(worker) = find_child(None, Some(top), w!("WorkerW")) {
            // SAFETY: lparam is the `&mut Option<HWND>` find_wallpaper_workerw
            // passed, alive for the whole enumeration.
            unsafe { *(lparam.0 as *mut Option<HWND>) = Some(worker) };
            return BOOL(0); // stop enumeration
        }
    }
    BOOL(1) // continue
}

/// Locate the `WorkerW` that paints the wallpaper behind the desktop icons, or
/// `None` if not found.
///
/// Tries, in order:
/// 1. A `WorkerW` that is a *child* of Progman — the Windows 11 (24H2 and
///    later) layout, where `SHELLDLL_DefView` is also a direct child of
///    Progman and the wallpaper WorkerW sits behind it. Checked first, without
///    sending `WM_SPAWN_WORKERW`, because on Windows 11 that message spawns
///    useless extra top-level WorkerWs.
/// 2. Force the split via `WM_SPAWN_WORKERW`, then the Windows 10 layout: the
///    `WorkerW` sibling of the top-level window that owns `SHELLDLL_DefView`.
/// 3. The top-level `WorkerW` right after Progman (some older builds).
fn find_wallpaper_workerw() -> Option<HWND> {
    // SAFETY: static NUL-terminated class name; no title.
    let progman = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }.ok()?;

    // 1. Windows 11: the wallpaper WorkerW is a child of Progman.
    if let Some(child) = find_child(Some(progman), None, w!("WorkerW")) {
        return Some(child);
    }

    // 2. Windows 10: force the split, then the WorkerW after the icons' one.
    spawn_workerw(progman);
    // Windows 11 makes its wallpaper WorkerW inside Progman on that message.
    if let Some(child) = find_child(Some(progman), None, w!("WorkerW")) {
        return Some(child);
    }
    let mut result: Option<HWND> = None;
    // SAFETY: `result` outlives the enumeration, and `enum_workerw` reads the
    // lparam as what it is.
    unsafe {
        let _ = EnumWindows(
            Some(enum_workerw),
            LPARAM(&mut result as *mut Option<HWND> as isize),
        );
    }
    if result.is_some() {
        return result;
    }

    // 3. The sibling after Progman.
    find_child(None, Some(progman), w!("WorkerW"))
}

/// Where a window goes when Explorer has no wallpaper `WorkerW` (Windows 10
/// can refuse the split, e.g. right after the background changed): straight
/// into Progman, below its desktop-icon view — between the picture Progman
/// paints and the icons. Returns Progman and the icon view.
fn progman_and_icons() -> Option<(HWND, HWND)> {
    // SAFETY: static NUL-terminated class name; no title.
    let progman = unsafe { FindWindowW(w!("Progman"), PCWSTR::null()) }.ok()?;
    let icons = find_child(Some(progman), None, w!("SHELLDLL_DefView"))?;
    Some((progman, icons))
}

/// Reparent the window `hwnd` into the wallpaper `WorkerW`, keeping it at its
/// current screen position (translated into WorkerW-client coordinates so it does
/// not jump on multi-monitor setups). Returns `true` on success.
pub fn attach(hwnd: isize) -> bool {
    let Some(hwnd) = as_hwnd(hwnd) else {
        return false;
    };
    let (parent_wnd, below) = match find_wallpaper_workerw() {
        Some(workerw) => (workerw, None),
        None => match progman_and_icons() {
            Some((progman, icons)) => (progman, Some(icons)),
            None => return false,
        },
    };
    // SAFETY: hwnd and the parent are valid; RECTs are written by GetWindowRect.
    unsafe {
        let mut wnd = RECT::default();
        let mut parent = RECT::default();
        if GetWindowRect(hwnd, &mut wnd).is_err() || GetWindowRect(parent_wnd, &mut parent).is_err()
        {
            return false;
        }
        let _ = SetParent(hwnd, Some(parent_wnd));
        // After reparenting, child coordinates are relative to the parent's
        // origin (the top-left of the virtual screen). Translate our screen
        // rect so the window stays exactly where it was placed. All physical
        // pixels. In Progman it goes right below the icons.
        let flags = if below.is_some() {
            SWP_NOACTIVATE
        } else {
            SWP_NOZORDER | SWP_NOACTIVATE
        };
        crate::counters::count("windows: window placed");
        let _ = SetWindowPos(
            hwnd,
            below,
            wnd.left - parent.left,
            wnd.top - parent.top,
            wnd.right - wnd.left,
            wnd.bottom - wnd.top,
            flags,
        );
    }
    true
}

/// True when the window is currently a child of a `WorkerW`. The host polls this
/// each tick and re-[`attach`]es if Explorer rebuilt the hierarchy underneath it.
pub fn is_attached(hwnd: isize) -> bool {
    let Some(hwnd) = as_hwnd(hwnd) else {
        return false;
    };
    // GA_PARENT (unlike GetParent) returns the real parent, not the owner — which
    // matters because we don't set WS_CHILD on the reparented window.
    // SAFETY: a read-only query; user32 validates `hwnd`.
    let parent = unsafe { GetAncestor(hwnd, GA_PARENT) };
    if parent.is_invalid() {
        return false;
    }
    match window_class(parent).as_str() {
        "WorkerW" => true,
        // The fallback; a WorkerW that turns up later is better, as Progman
        // also holds the icons.
        "Progman" => find_child(Some(parent), None, w!("WorkerW")).is_none(),
        _ => false,
    }
}

/// The window's top-left on the screen, in physical pixels — for a window in
/// WorkerW too (#690).
pub fn screen_pos(hwnd: isize) -> Option<[f32; 2]> {
    let hwnd = as_hwnd(hwnd)?;
    // SAFETY: hwnd is a window handle; the RECT is written by GetWindowRect.
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r)
            .is_ok()
            .then_some([r.left as f32, r.top as f32])
    }
}

/// Moves a window in WorkerW so its top-left is at screen position `pos`
/// (physical pixels): a child's position is relative to the WorkerW, which
/// spans the virtual screen and moves with it (#690).
pub fn move_to_screen(hwnd: isize, pos: [f32; 2]) -> bool {
    let Some(hwnd) = as_hwnd(hwnd) else {
        return false;
    };
    // SAFETY: hwnd is a window handle; its parent comes from GetAncestor and
    // its RECT from GetWindowRect.
    unsafe {
        let parent = GetAncestor(hwnd, GA_PARENT);
        let mut p = RECT::default();
        if parent.is_invalid() || GetWindowRect(parent, &mut p).is_err() {
            return false;
        }
        crate::counters::count("windows: window placed");
        SetWindowPos(
            hwnd,
            None,
            pos[0].round() as i32 - p.left,
            pos[1].round() as i32 - p.top,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .is_ok()
    }
}

/// True if the process with id `pid` is still running. Used by the host to exit
/// when its supervising parent (the main `vanta` app) has gone, so it never
/// lingers as an orphan painting the wallpaper.
pub fn process_alive(pid: u32) -> bool {
    // SAFETY: OpenProcess/WaitForSingleObject/CloseHandle on a plain pid.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            // Could not open — treat as gone (the parent has exited or we lack
            // rights; either way the host should not outlive a missing parent).
            return false;
        };
        let r = WaitForSingleObject(handle, 0);
        let _ = CloseHandle(handle);
        // WAIT_TIMEOUT means the process handle is not signalled → still running.
        r == WAIT_TIMEOUT
    }
}

#[cfg(all(test, windows))]
mod tests {
    //! #702: against a real (hidden) window, checked through the windows
    //! crate.
    use super::*;
    use crate::test_win::TestWindow;
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GA_PARENT as PARENT,
    };

    /// The class of the window's real parent.
    fn parent_class(w: &TestWindow) -> String {
        // SAFETY: a read-only query on the test's own window.
        let parent = unsafe { GetAncestor(w.hwnd, PARENT) };
        let mut buf = [0u16; 256];
        // SAFETY: `buf` is a writable buffer; its length is passed.
        let n = unsafe { GetClassNameW(parent, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    #[test]
    fn a_window_goes_into_the_wallpaper_where_it_was_and_moves_there() {
        let w = TestWindow::hidden("workerw");
        let before = w.rect();
        assert!(!is_attached(w.raw()));
        if !attach(w.raw()) {
            // No desktop wallpaper window (a session without Explorer).
            eprintln!("no WorkerW here: attach not tested");
            return;
        }
        // Windows 10 and early 11: the wallpaper WorkerW. Windows 11 24H2
        // and later, before Explorer made that WorkerW: Progman itself,
        // below the icons.
        let parent = parent_class(&w);
        assert!(parent == "WorkerW" || parent == "Progman", "{parent}");
        assert!(is_attached(w.raw()));
        // Same place on the screen as before.
        assert_eq!(w.rect(), before);
        assert_eq!(
            screen_pos(w.raw()),
            Some([before.left as f32, before.top as f32])
        );

        // Moved to a screen position, from inside the WorkerW.
        assert!(move_to_screen(w.raw(), [-31000.6, -31500.4]));
        let moved = w.rect();
        assert_eq!((moved.left, moved.top), (-31001, -31500));
        assert_eq!(
            (moved.right - moved.left, moved.bottom - moved.top),
            (before.right - before.left, before.bottom - before.top)
        );
        assert_eq!(screen_pos(w.raw()), Some([-31001.0, -31500.0]));
    }

    #[test]
    fn a_zero_handle_is_never_attached() {
        assert!(!attach(0));
        assert!(!is_attached(0));
        assert_eq!(screen_pos(0), None);
        assert!(!move_to_screen(0, [0.0, 0.0]));
    }

    #[test]
    fn screen_pos_of_a_top_level_window() {
        let w = TestWindow::hidden("pos");
        let r = w.rect();
        assert_eq!(screen_pos(w.raw()), Some([r.left as f32, r.top as f32]));
    }

    #[test]
    fn a_process_is_alive_until_it_has_exited() {
        assert!(process_alive(std::process::id()));
        let mut child = std::process::Command::new(tzt_core::tweaks::system_tool("cmd"))
            .args(["/C", "exit 0"])
            .spawn()
            .expect("cmd starts");
        let pid = child.id();
        child.wait().unwrap();
        // The handle `child` holds keeps the pid from being reused yet.
        assert!(!process_alive(pid));
        drop(child);
        // The idle process can't be opened: counted as gone.
        assert!(!process_alive(0));
    }
}
