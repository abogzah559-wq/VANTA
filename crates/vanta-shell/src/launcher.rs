//! Opening apps and bringing their windows forward, as a click on the
//! taskbar does (`04` S1.3). A port of the parts of Muelle 0.1.34's
//! `crates/muelle-shell/src/launcher.rs` (MIT) the bar uses: `open`,
//! `activate`, `minimize`. Muelle's Windows panels (Start, Quick Settings,
//! the hidden icons), its file manager replacement and its "Run as
//! administrator" are not ported; the order of an app's windows from front
//! to back ([`front_to_back`]) is VANTA's own.
#![allow(unsafe_code)]

use std::cell::RefCell;

use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetForegroundWindow, GetWindowLongW, IsIconic, IsWindow,
    IsWindowVisible, SendMessageTimeoutW, SetForegroundWindow, SetWindowPos, ShowWindowAsync,
    SwitchToThisWindow, ASFW_ANY, GWL_EXSTYLE, SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, WM_NULL, WS_EX_TOPMOST,
};

/// The bar never takes the focus, so Windows may refuse the foreground to the
/// app it starts and open it behind other windows. The click that asked for it
/// was the bar's, which lets the bar hand that right on.
pub fn allow_foreground() {
    // SAFETY: No pointers; failure only means Windows keeps its default.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Opens `id` (a program, a shortcut, `shell:AppsFolder\<AppUserModelID>`
/// or a browser profile) with its default verb, as a double-click in File
/// Explorer does: a new instance of a program that is running.
///
/// Waits until the shell has started it (not for the app to show a
/// window): call it off the UI thread, with COM initialized.
///
/// # Errors
/// When the shell cannot open it.
pub fn open(id: &str) -> windows::core::Result<()> {
    let profile = crate::browser_profiles::Profile::parse(id);
    if crate::browser_profiles::is_profile(id) && profile.is_none() {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    let arguments = profile
        .as_ref()
        .map(crate::browser_profiles::Profile::arguments);
    allow_foreground();
    // SAFETY: Suppresses system modal error popups (e.g. broken shell
    // extensions or missing ordinals).
    unsafe {
        let _ = SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
    let file = HSTRING::from(
        profile
            .as_ref()
            .map_or(id, |profile| profile.executable.as_str()),
    );
    let arguments = arguments.as_deref().map(HSTRING::from);
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // A disposable caller must finish activation (including DDE) before
        // its thread exits. This does not wait for the launched app to close.
        // SEE_MASK_FLAG_NO_UI suppresses shell error dialogs without hiding
        // UAC prompts.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: arguments
            .as_ref()
            .map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: The strings live for the duration of the call.
    unsafe { ShellExecuteExW(&mut request) }
}

/// Opens `what` (a file, a folder, a page, a page of Settings) as [`open`]
/// does, on a thread of its own, and tells `done` there how it went.
///
/// The shell asks other programs while it opens something: on the UI thread
/// what waits there would run in the middle of the click that asked.
///
/// # Errors
/// When there is no thread for it.
pub fn open_aside(
    what: String,
    done: impl FnOnce(windows::core::Result<()>) + Send + 'static,
) -> std::io::Result<()> {
    // The click was VANTA's: what it opens may come to the front.
    allow_foreground();
    std::thread::Builder::new()
        .name("vanta-open".into())
        .spawn(move || {
            // SAFETY: a new thread enters COM, and leaves it once it entered.
            unsafe {
                let entered =
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
                done(open(&what));
                if entered {
                    CoUninitialize();
                }
            }
        })
        .map(drop)
}

/// Of `windows`, those that are still windows, from the front to the back
/// of Windows' order of windows (minimised ones keep their place in it).
#[must_use]
pub fn front_to_back(windows: &[isize]) -> Vec<isize> {
    thread_local! {
        static FOUND: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    }
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> BOOL {
        FOUND.with_borrow_mut(|found| found.push(hwnd.0 as isize));
        true.into()
    }
    FOUND.with_borrow_mut(Vec::clear);
    // SAFETY: The callback only records handles, on this thread.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(0));
    }
    FOUND.with_borrow_mut(|found| {
        let order = std::mem::take(found);
        order.into_iter().filter(|w| windows.contains(w)).collect()
    })
}

/// Whether `hwnd` is minimised now, as Windows says (the apps' model hears
/// of it a moment later).
#[must_use]
pub fn minimized(hwnd: isize) -> bool {
    // SAFETY: A plain query; a gone window answers false.
    unsafe { IsIconic(HWND(hwnd as *mut _)) }.as_bool()
}

/// The window in front, which has the keyboard.
#[must_use]
pub fn foreground() -> isize {
    // SAFETY: No arguments.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Brings an app's windows to the foreground. `windows` is ordered from front
/// to back; the first window receives focus.
///
/// If all windows are minimized, restores only the first one.
pub fn activate(windows: &[isize]) {
    activate_with(windows, |front| {
        // SAFETY: The activation helper validates the handle before calling us.
        unsafe { bring_to_front(front) }
    });
}

fn activate_with(windows: &[isize], request_focus: impl FnOnce(HWND) -> bool) {
    let handles = || windows.iter().map(|&raw| HWND(raw as *mut _));
    // SAFETY: Requests targeting another process are queued, so its hung UI
    // cannot block the bar. Calls on a closed window fail without effect.
    unsafe {
        let valid = |hwnd: HWND| IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool();
        let Some(front) = handles()
            .find(|&hwnd| {
                valid(hwnd) && !IsIconic(hwnd).as_bool() && !crate::tracker::is_cloaked(hwnd)
            })
            .or_else(|| handles().find(|&hwnd| valid(hwnd) && !IsIconic(hwnd).as_bool()))
            .or_else(|| handles().find(|&hwnd| valid(hwnd)))
        else {
            return;
        };
        if IsIconic(front).as_bool() && !ShowWindowAsync(front, SW_RESTORE).as_bool() {
            // As in native Alt+Tab, this also restores elevated applications.
            SwitchToThisWindow(front, true);
        }
        // Restoration and focus are separate requests. A transient shell
        // flyout can reject activation, but must not leave the app minimized.
        if !request_focus(front) {
            return;
        }
        // Foreground activation is asynchronous across input queues. Wait
        // briefly for it to settle; never stack background peers on refusal.
        if SendMessageTimeoutW(
            front,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            100,
            None,
        )
        .0 == 0
        {
            return;
        }
        stack_group_behind(front, windows, || GetForegroundWindow());
    }
}

/// Requests focus once. A later user action, such as Alt+Tab, must win over
/// this request; synthetic mouse input must not force it back.
unsafe fn bring_to_front(hwnd: HWND) -> bool {
    // SAFETY: Calls on another window; they fail without effect if it is gone.
    unsafe { SetForegroundWindow(hwnd).as_bool() }
}

/// Stack peers beneath the confirmed foreground window, never above it.
/// This also keeps all peers behind the next app when native Alt+Tab wins.
fn stack_group_behind(front: HWND, windows: &[isize], foreground: impl Fn() -> HWND) {
    // SAFETY: Read-only checks and queued positioning of live top-level windows.
    unsafe {
        if foreground() != front || GetWindowLongW(front, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
        {
            return;
        }
        let mut previous = front;
        for &raw in windows {
            let hwnd = HWND(raw as *mut _);
            if foreground() != front {
                break;
            }
            if hwnd == front
                || !IsWindow(Some(hwnd)).as_bool()
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || crate::tracker::is_cloaked(hwnd)
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
            {
                continue;
            }
            if SetWindowPos(
                hwnd,
                Some(previous),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
            )
            .is_ok()
            {
                previous = hwnd;
            }
        }
    }
}

/// Minimizes an app's windows, as clicking the active app's taskbar button
/// does. Asynchronous, so an app that is not responding cannot block the bar.
pub fn minimize(windows: &[isize]) {
    for &raw in windows {
        let hwnd = HWND(raw as *mut _);
        // SAFETY: Calls on another window; they fail without effect if it is gone.
        unsafe {
            if IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && !crate::tracker::is_cloaked(hwnd)
            {
                let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::core::{w, HSTRING};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, ShowWindow, HWND_TOP, HWND_TOPMOST, SW_SHOWNOACTIVATE,
        WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
    };

    use super::*;

    #[test]
    fn what_is_opened_beside_does_not_keep_the_caller() {
        let (tx, rx) = std::sync::mpsc::channel();
        let missing = r"C:\VANTA has no such folder\file.txt".to_owned();
        open_aside(missing, move |r| {
            let _ = tx.send((r.is_err(), std::thread::current().id()));
        })
        .unwrap();
        let (failed, thread) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(failed, "a file that is not there was opened");
        assert_ne!(thread, std::thread::current().id());
    }

    /// Three windows of the test's own, shown without the focus; never the
    /// user's.
    struct Desktop {
        windows: Vec<HWND>,
    }

    impl Desktop {
        fn new() -> windows::core::Result<Self> {
            let mut desktop = Self {
                windows: Vec::new(),
            };
            // Only test-owned windows are moved or activated. The third covers
            // both side-by-side peers, like a maximized browser.
            for (index, (x, width)) in [(40, 240), (280, 240), (40, 480)].into_iter().enumerate() {
                // SAFETY: A plain window of a system class, destroyed on drop.
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_TOOLWINDOW,
                        w!("STATIC"),
                        &HSTRING::from(format!("VANTA stacking test {index}")),
                        WS_OVERLAPPEDWINDOW,
                        x,
                        40,
                        width,
                        240,
                        None,
                        None,
                        None,
                        None,
                    )?
                };
                desktop.windows.push(hwnd);
                // SAFETY: The test's own window, shown without activation.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
            Ok(desktop)
        }

        fn order(&self) -> Vec<isize> {
            let ours: Vec<isize> = self.windows.iter().map(|h| h.0 as isize).collect();
            front_to_back(&ours)
        }
    }

    impl Drop for Desktop {
        fn drop(&mut self) {
            // SAFETY: The test's own windows, made on this thread.
            unsafe {
                for &hwnd in &self.windows {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    #[test]
    #[ignore = "requires a Windows desktop; cloaks only a test-owned window without taking focus"]
    fn native_workspace_activation_prefers_visible_peers_and_preserves_background_cloaks(
    ) -> windows::core::Result<()> {
        use std::cell::Cell;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};

        let desktop = Desktop::new()?;
        let [cloaked, visible, _] = desktop.windows[..] else {
            unreachable!("three test windows");
        };
        let cloak = BOOL::from(true);
        // SAFETY: Only the fixture's own window is cloaked, never user apps.
        unsafe {
            DwmSetWindowAttribute(
                cloaked,
                DWMWA_CLOAK,
                (&raw const cloak).cast(),
                size_of::<BOOL>() as u32,
            )?;
        }
        assert!(crate::tracker::is_cloaked(cloaked));
        let group = [cloaked.0 as isize, visible.0 as isize];
        let selected = Cell::new(HWND::default());
        activate_with(&group, |target| {
            selected.set(target);
            false // Record the request without changing the user's foreground.
        });
        assert_eq!(selected.get(), visible);
        activate_with(&group[..1], |target| {
            selected.set(target);
            false
        });
        assert_eq!(
            selected.get(),
            cloaked,
            "a remote-only window remains activatable"
        );
        let before = desktop.order();
        stack_group_behind(visible, &group, || visible);
        assert_eq!(desktop.order(), before, "do not reposition a cloaked peer");
        minimize(&group[..1]);
        // SAFETY: Reads the test's own window.
        assert!(!unsafe { IsIconic(cloaked) }.as_bool());
        assert!(crate::tracker::is_cloaked(cloaked));
        Ok(())
    }

    #[test]
    #[ignore = "Requires a Windows desktop; briefly restores only a test-owned window"]
    fn native_minimized_window_restores_even_when_the_focus_request_is_refused(
    ) -> windows::core::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, MSG, PM_REMOVE, SW_SHOWMINNOACTIVE,
        };
        let desktop = Desktop::new()?;
        let target = desktop.windows[0];
        // SAFETY: Minimize only a window this fixture owns without activating it.
        unsafe {
            let _ = ShowWindow(target, SW_SHOWMINNOACTIVE);
        }
        // SAFETY: Reads the test's own window.
        assert!(unsafe { IsIconic(target) }.as_bool());
        activate_with(&[target.0 as isize], |_| false);
        let deadline = Instant::now() + Duration::from_millis(300);
        let mut message = MSG::default();
        // SAFETY: Drain this test thread's queue so asynchronous restoration
        // can complete. All windows are destroyed by the fixture afterwards.
        while unsafe { IsIconic(target) }.as_bool() && Instant::now() < deadline {
            // SAFETY: This thread's own queue; `message` lives through it.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            std::thread::yield_now();
        }
        // SAFETY: Reads the test's own window.
        assert!(!unsafe { IsIconic(target) }.as_bool());
        Ok(())
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop; positions only test-owned windows"]
    fn native_group_should_not_restack_after_foreground_changes() -> windows::core::Result<()> {
        let desktop = Desktop::new()?;
        let [left, right, cover] = desktop.windows[..] else {
            unreachable!("three test windows");
        };
        let group = [right.0 as isize, left.0 as isize];
        let raise = |hwnd: HWND, over: HWND| {
            // SAFETY: Moves only the test's own window in the order of windows.
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(over),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            }
        };
        // Inject the foreground identity to exercise the real native stacking
        // without fighting the foreground lock or interrupting the user's app.
        raise(right, HWND_TOP)?;
        stack_group_behind(right, &group, || right);
        assert_eq!(
            desktop.order(),
            [right.0 as isize, left.0 as isize, cover.0 as isize]
        );
        // The next app's position must cover both side-by-side peers.
        raise(cover, HWND_TOP)?;
        let order = desktop.order();
        assert_eq!(order[0], cover.0 as isize);
        // A stale activation must not restack the old group over the browser.
        stack_group_behind(right, &group, || cover);
        assert_eq!(desktop.order(), order);
        // An app's explicit always-on-top choice must not spread to peers.
        raise(left, HWND_TOPMOST)?;
        stack_group_behind(left, &[left.0 as isize, right.0 as isize], || left);
        assert_eq!(
            // SAFETY: Reads the test's own window.
            unsafe { GetWindowLongW(right, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0,
            0
        );
        Ok(())
    }
}
