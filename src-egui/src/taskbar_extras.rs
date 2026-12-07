//! Two things the taskbar does while VANTA runs, both from outside it:
//!
//! * a middle click on an app's button closes that app's window (the one
//!   used last when it has several) instead of opening another one. A
//!   button whose app has no window open keeps Windows' own middle click;
//! * the taskbar stays in view and slides away only while a window fills
//!   its screen. Windows' own auto-hide is switched for that, and put back
//!   the moment the window is restored, the option is turned off, or VANTA
//!   quits.

/// How surely a window belongs to a taskbar button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// The names Windows itself groups by are the same.
    Sure,
    /// The button's name holds the program's file name.
    Likely,
    No,
}

/// Does the window (the app name it carries, if any, and its program's
/// path) belong to the taskbar button named `button`?
///
/// A button is named by an app name ("Microsoft.WindowsTerminal_x!App",
/// "Chrome"), by its program's full path, or by a path that starts with a
/// known folder's id ("{6D80...}\notepad.exe").
pub fn fit(button: &str, app_name: Option<&str>, exe: &str) -> Fit {
    let button = button.trim().to_lowercase();
    let exe = exe.to_lowercase();
    if button.is_empty() {
        return Fit::No;
    }
    if let Some(name) = app_name.map(str::trim).filter(|n| !n.is_empty()) {
        // A window that carries a name is grouped by it and nothing else.
        return if name.to_lowercase() == button {
            Fit::Sure
        } else {
            Fit::No
        };
    }
    if button == exe {
        return Fit::Sure;
    }
    if button.starts_with('{') {
        if let Some((_, rest)) = button.split_once('}') {
            if rest.starts_with('\\') && rest.len() > 1 && exe.ends_with(rest) {
                return Fit::Sure;
            }
        }
        return Fit::No;
    }
    if button.contains('\\') {
        return Fit::No;
    }
    // A name the program gave itself, which cannot be read from outside:
    // it nearly always holds the program's file name.
    let stem = exe
        .rsplit('\\')
        .next()
        .unwrap_or(&exe)
        .trim_end_matches(".exe");
    if stem.len() >= 3 && button.contains(stem) {
        Fit::Likely
    } else {
        Fit::No
    }
}

/// The window to close for a button: the first sure one front to back,
/// else the first likely one.
pub fn pick<'a, T>(button: &str, windows: &'a [(T, Option<String>, String)]) -> Option<&'a T> {
    let mut likely = None;
    for (w, name, exe) in windows {
        match fit(button, name.as_deref(), exe) {
            Fit::Sure => return Some(w),
            Fit::Likely if likely.is_none() => likely = Some(w),
            _ => {}
        }
    }
    likely
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Mutex;
    use std::time::Duration;
    use windows::core::{w, BOOL, BSTR, GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, PROPERTYKEY, WPARAM};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
        MOUSEINPUT,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use windows::Win32::UI::Shell::{
        SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Marks the middle click VANTA plays back itself, so its own hook
    /// lets it through.
    pub const OURS: usize = 0x5641_4E54;

    // ── Middle click ────────────────────────────────────────────────────

    /// System.AppUserModel.ID: the name a window is grouped by.
    const APP_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };

    fn pid_of(h: HWND) -> u32 {
        let mut pid = 0u32;
        // SAFETY: a valid place for the process id.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    }

    /// The program's path and, for a packaged app, its app name.
    fn process(pid: u32) -> Option<(String, Option<String>)> {
        // SAFETY: the handle is closed below; buffers' lengths are passed.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let exe = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .ok()
            .map(|()| String::from_utf16_lossy(&buf[..len as usize]));
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            let packaged = (GetApplicationUserModelId(h, &mut n, Some(PWSTR(name.as_mut_ptr()))).0
                == 0
                && n > 1)
                .then(|| String::from_utf16_lossy(&name[..n as usize - 1]));
            let _ = CloseHandle(h);
            Some((exe?, packaged))
        }
    }

    /// The app name the window itself carries, if it has one.
    fn window_app_name(h: HWND) -> Option<String> {
        // SAFETY: plain COM calls; the store is released when dropped.
        unsafe {
            let store: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
            let value = store.GetValue(&APP_ID).ok()?;
            let text = BSTR::try_from(&value).ok()?.to_string();
            (!text.trim().is_empty()).then_some(text)
        }
    }

    fn cloaked(h: HWND) -> bool {
        let mut c = 0u32;
        // SAFETY: a 4-byte place for the answer.
        let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut c as *mut u32).cast(), 4) };
        c != 0
    }

    fn all_windows() -> Vec<HWND> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: l is the Vec below, alive for the walk.
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`, alive for the call.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut Vec<HWND> as isize)) };
        all
    }

    /// The windows that have a place on the taskbar, front to back, each
    /// with the app name it is grouped by (when one can be read) and its
    /// program's path.
    pub(super) fn window_programs() -> Vec<String> {
        app_windows().into_iter().map(|(_, _, exe)| exe).collect()
    }

    fn app_windows() -> Vec<(isize, Option<String>, String)> {
        let mut out = Vec::new();
        for h in all_windows() {
            // SAFETY: read-only queries on a window from EnumWindows.
            let shown = unsafe {
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
                IsWindowVisible(h).as_bool()
                    && !cloaked(h)
                    && (ex & WS_EX_APPWINDOW.0 != 0
                        || (!owned && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0))
            };
            if !shown {
                continue;
            }
            let Some((exe, packaged)) = process(pid_of(h)) else {
                continue;
            };
            out.push((h.0 as isize, window_app_name(h).or(packaged), exe));
        }
        out
    }

    /// The name of the taskbar button under the point, if there is one.
    /// The taskbar's buttons are read and the one holding the point kept:
    /// asking for "the element at the point" stops at the taskbar itself.
    fn button_at(uia: &IUIAutomation, bar: HWND, pt: POINT) -> Option<String> {
        // SAFETY: plain UI Automation reads.
        unsafe {
            let root = uia.ElementFromHandle(bar).ok()?;
            let all = root
                .FindAll(TreeScope_Descendants, &uia.CreateTrueCondition().ok()?)
                .ok()?;
            for i in 0..all.Length().ok()? {
                let Ok(el) = all.GetElement(i) else { continue };
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                if pt.x < r.left || pt.x >= r.right || pt.y < r.top || pt.y >= r.bottom {
                    continue;
                }
                let id = el
                    .CurrentAutomationId()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                if let Some(rest) = id.strip_prefix("Appid:") {
                    return Some(rest.trim().to_owned());
                }
            }
            None
        }
    }

    /// The middle click Windows would have had, played back.
    fn play_back() {
        let click = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    dwExtraInfo: OURS,
                    ..Default::default()
                },
            },
        };
        let both = [click(MOUSEEVENTF_MIDDLEDOWN), click(MOUSEEVENTF_MIDDLEUP)];
        // SAFETY: two filled inputs and their size.
        unsafe { SendInput(&both, std::mem::size_of::<INPUT>() as i32) };
    }

    /// What a middle click at the point would do: `Some(window)` to close,
    /// `None` to leave the click to Windows.
    fn target(uia: &IUIAutomation, bar: HWND, pt: POINT) -> Option<isize> {
        let button = button_at(uia, bar, pt)?;
        let windows = app_windows();
        super::pick(&button, &windows).copied()
    }

    static CLICKS: Mutex<Option<Sender<(isize, i32, i32)>>> = Mutex::new(None);

    /// A middle click on the taskbar at this point (called from the mouse
    /// hook, which has already swallowed it): answered on another thread.
    pub fn middle_click(bar: isize, x: i32, y: i32) {
        let mut slot = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            let (tx, rx) = channel::<(isize, i32, i32)>();
            let made = std::thread::Builder::new()
                .name("taskbar-middle".into())
                .spawn(move || {
                    // SAFETY: COM for this thread, for its whole life.
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    // SAFETY: plain COM creation on this thread.
                    let uia: Option<IUIAutomation> =
                        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
                            .ok();
                    for (bar, x, y) in rx {
                        match uia
                            .as_ref()
                            .and_then(|u| target(u, HWND(bar as *mut _), POINT { x, y }))
                        {
                            // SAFETY: a posted message; a window that is
                            // gone ignores it. The same as its own close
                            // button: it may still ask to save.
                            Some(h) => unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(h as *mut _)),
                                    WM_SYSCOMMAND,
                                    WPARAM(SC_CLOSE as usize),
                                    LPARAM(0),
                                );
                            },
                            None => play_back(),
                        }
                    }
                });
            if made.is_err() {
                return;
            }
            *slot = Some(tx);
        }
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send((bar, x, y));
        }
    }

    // ── Hidden only while a window fills the screen ─────────────────────

    static HIDE: AtomicBool = AtomicBool::new(false);
    /// VANTA switched Windows' auto-hide on (and so must switch it off).
    static SWITCHED: AtomicBool = AtomicBool::new(false);

    fn auto_hide() -> bool {
        let mut d = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        // SAFETY: a filled APPBARDATA of ours.
        let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) };
        state as u32 & ABS_AUTOHIDE != 0
    }

    fn set_auto_hide(on: bool) {
        // SAFETY: plain window lookup; the struct is ours.
        unsafe {
            let mut d = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default(),
                lParam: LPARAM(if on { ABS_AUTOHIDE as isize } else { 0 }),
                ..Default::default()
            };
            SHAppBarMessage(ABM_SETSTATE, &mut d);
        }
    }

    fn taskbars() -> Vec<HWND> {
        let mut out = Vec::new();
        // SAFETY: class names are NUL-terminated literals.
        unsafe {
            if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
                out.push(h);
            }
            let mut after: Option<HWND> = None;
            while let Ok(h) =
                FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
            {
                out.push(h);
                after = Some(h);
            }
        }
        out
    }

    /// The windows filling a screen that has a taskbar.
    fn windows_filling_a_screen() -> Vec<isize> {
        // SAFETY: read-only window queries.
        unsafe {
            let screens: Vec<isize> = taskbars()
                .into_iter()
                .map(|t| MonitorFromWindow(t, MONITOR_DEFAULTTONEAREST).0 as isize)
                .collect();
            // A development build can be told to count one window only
            // (TZT_RIG_FILL_ONLY=<part of its title>), to try this out
            // whatever else is open.
            static ONLY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
            let only = ONLY.get_or_init(|| {
                cfg!(debug_assertions)
                    .then(|| std::env::var("TZT_RIG_FILL_ONLY").ok())
                    .flatten()
            });
            let fills = |h: &HWND| {
                let h = *h;
                if let Some(part) = only {
                    let mut buf = [0u16; 128];
                    let n = GetWindowTextW(h, &mut buf).max(0) as usize;
                    if !String::from_utf16_lossy(&buf[..n]).contains(part.as_str()) {
                        return false;
                    }
                }
                IsWindowVisible(h).as_bool()
                    && IsZoomed(h).as_bool()
                    && !IsIconic(h).as_bool()
                    && !cloaked(h)
                    && screens
                        .contains(&(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize))
            };
            all_windows()
                .into_iter()
                .filter(fills)
                .map(|h| h.0 as isize)
                .collect()
        }
    }

    /// Remembers across a crash that auto-hide is VANTA's doing.
    fn marker() -> Option<std::path::PathBuf> {
        crate::windows::aesthetics_page::data_dir().map(|d| d.join("taskbar-hidden.on"))
    }

    fn switch(on: bool) {
        set_auto_hide(on);
        SWITCHED.store(on, Ordering::Relaxed);
        if let Some(m) = marker() {
            if on {
                let _ = std::fs::write(m, b"");
            } else {
                let _ = std::fs::remove_file(m);
            }
        }
    }

    /// The taskbar back in view if VANTA is what hid it.
    pub fn show_again() {
        let left_over = marker().is_some_and(|m| m.exists());
        if SWITCHED.load(Ordering::Relaxed) || left_over {
            switch(false);
        }
    }

    pub fn set_hide(on: bool) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        let was = HIDE.swap(on, Ordering::Relaxed);
        if was != on {
            // A window made large by its own button gives no notice of
            // its own: the hub listens to the one in front for it.
            crate::hub::follow_front_size(on);
        }
        if was && !on {
            crate::hub::follow_sizes_of(Vec::new());
            show_again();
        }
        // Called each frame: only the turning on is news.
        if on && !was {
            if let Some(tx) = POKE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
            {
                let _ = tx.send(());
            }
        }
        if !on || STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        // Asleep until the windows on screen change (one made, closed,
        // brought forward, made small or large), or this is turned on.
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        *POKE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx.clone());
        crate::hub::on_window_change(move || {
            if HIDE.load(Ordering::Relaxed) {
                let _ = tx.send(());
            }
        });
        let _ = std::thread::Builder::new()
            .name("taskbar-hide".into())
            .spawn(move || {
                let look = || {
                    if HIDE.load(Ordering::Relaxed) {
                        let filling = windows_filling_a_screen();
                        let filled = !filling.is_empty();
                        // One of them going back to its size is news
                        // Windows gives no notice of.
                        crate::hub::follow_sizes_of(filling);
                        let ours = SWITCHED.load(Ordering::Relaxed);
                        if filled && !ours && !auto_hide() {
                            switch(true);
                        } else if !filled && ours {
                            switch(false);
                        }
                    }
                };
                loop {
                    look();
                    if rx.recv().is_err() {
                        return;
                    }
                    // The notice comes as the window starts to change: a
                    // look once it has, and one more after its animation.
                    std::thread::sleep(Duration::from_millis(120));
                    look();
                    std::thread::sleep(Duration::from_millis(350));
                    while rx.try_recv().is_ok() {}
                }
            });
    }

    /// Wakes the watch (the choice was just turned on).
    static POKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> =
        std::sync::Mutex::new(None);

    pub fn hides() -> bool {
        HIDE.load(Ordering::Relaxed)
    }
}

#[cfg(windows)]
pub use win::OURS;

/// The program file of every app window open now.
pub fn window_programs() -> Vec<String> {
    win::window_programs()
}

/// A middle click on this taskbar at this point, already swallowed by the
/// mouse hook: closes the app's window, or plays the click back.
pub fn middle_click(bar: isize, x: i32, y: i32) {
    #[cfg(windows)]
    win::middle_click(bar, x, y);
    #[cfg(not(windows))]
    let _ = (bar, x, y);
}

/// The taskbar hidden only while a window fills its screen, or as Windows
/// keeps it.
/// The taskbar is hidden by VANTA while a window fills the screen.
pub fn hides_when_filled() -> bool {
    #[cfg(windows)]
    {
        win::hides()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn set_hide_when_filled(on: bool) {
    #[cfg(windows)]
    win::set_hide(on);
    #[cfg(not(windows))]
    let _ = on;
}

/// The taskbar back in view if VANTA is what hid it: when VANTA quits,
/// when it starts after a crash, and in "Reset everything".
pub fn leave() {
    #[cfg(windows)]
    win::show_again();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_window_goes_by_its_name_alone() {
        assert_eq!(fit("Chrome", Some("chrome"), r"C:\x\chrome.exe"), Fit::Sure);
        assert_eq!(fit("Chrome", Some("Other"), r"C:\x\chrome.exe"), Fit::No);
        assert_eq!(
            fit(r"C:\x\chrome.exe", Some("Other"), r"C:\x\chrome.exe"),
            Fit::No
        );
    }

    #[test]
    fn a_path_button_wants_that_very_program() {
        assert_eq!(fit(r"C:\Apps\A.exe", None, r"c:\apps\a.exe"), Fit::Sure);
        assert_eq!(fit(r"C:\Apps\A.exe", None, r"c:\apps\b.exe"), Fit::No);
    }

    #[test]
    fn a_known_folder_button_matches_the_path_under_it() {
        let b = r"{6D809377-6AF0-444B-8957-A3773F02200E}\Tool\tool.exe";
        assert_eq!(fit(b, None, r"C:\Program Files\Tool\tool.exe"), Fit::Sure);
        assert_eq!(fit(b, None, r"C:\Program Files\Other\tool.exe"), Fit::No);
        assert_eq!(fit("{bad", None, r"C:\a.exe"), Fit::No);
    }

    #[test]
    fn a_name_the_program_gave_itself_is_matched_by_its_file() {
        assert_eq!(
            fit("com.squirrel.Discord.Discord", None, r"C:\d\Discord.exe"),
            Fit::Likely
        );
        assert_eq!(fit("Chrome", None, r"C:\x\firefox.exe"), Fit::No);
        // Too short a file name proves nothing.
        assert_eq!(fit("Maps", None, r"C:\x\ma.exe"), Fit::No);
    }

    #[test]
    fn the_sure_window_wins_over_a_likely_one_in_front() {
        let windows = vec![
            (1, None, r"C:\x\chrome.exe".to_owned()),
            (2, Some("Chrome".to_owned()), r"C:\x\chrome.exe".to_owned()),
            (3, Some("Chrome".to_owned()), r"C:\x\chrome.exe".to_owned()),
        ];
        assert_eq!(pick("Chrome", &windows), Some(&2));
        assert_eq!(pick("Chrome", &windows[..1]), Some(&1));
        assert_eq!(pick("Edge", &windows), None);
    }
}
