//! Windows tweaks done from outside: the taskbar's look (clear, blurred or
//! acrylic; on Windows 11 laid by the shell engine inside Explorer), the
//! mouse wheel over the taskbar for the volume, Alt + drag to move a
//! window, Ctrl + Shift + wheel to make a window see-through, and a key to
//! keep a window on top.

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
    use std::sync::Mutex;
    use windows::core::s;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetDoubleClickTime, VK_CONTROL, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// What the mouse hook does (read by the hook itself).
    static VOLUME_WHEEL: AtomicBool = AtomicBool::new(false);
    static ALT_DRAG: AtomicBool = AtomicBool::new(false);
    static WHEEL_OPACITY: AtomicBool = AtomicBool::new(false);
    static MIDDLE_CLOSE: AtomicBool = AtomicBool::new(false);
    static DESKTOP_DOUBLE: AtomicBool = AtomicBool::new(false);
    /// The last press on the desktop: when (the hook's clock) and where.
    static DESKTOP_PRESS: Mutex<(u32, POINT)> = Mutex::new((0, POINT { x: 0, y: 0 }));
    /// The middle button went down on the taskbar and was swallowed: its
    /// release is swallowed too.
    static MIDDLE_HELD: AtomicBool = AtomicBool::new(false);
    /// The window being moved with Alt + drag (0 = none).
    static DRAGGING: AtomicIsize = AtomicIsize::new(0);
    static DRAG_FROM: Mutex<(POINT, RECT)> = Mutex::new((
        POINT { x: 0, y: 0 },
        RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
    ));

    fn class_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 64];
        // SAFETY: the buffer's length is passed.
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    fn root_at(pt: POINT) -> HWND {
        // SAFETY: plain window queries.
        unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) }
    }

    fn is_shell(hwnd: HWND) -> bool {
        matches!(
            class_of(hwnd).as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
        )
    }

    fn down(vk: u16) -> bool {
        // SAFETY: no arguments to check.
        unsafe { GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000 != 0 }
    }

    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            // SAFETY: for WH_MOUSE_LL, lparam points at an MSLLHOOKSTRUCT.
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let msg = wparam.0 as u32;
            if let Some(r) = handle(msg, info) {
                return r;
            }
        }
        // SAFETY: passes the event on, as every hook must.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    fn handle(msg: u32, info: &MSLLHOOKSTRUCT) -> Option<LRESULT> {
        let swallow = Some(LRESULT(1));
        match msg {
            WM_MOUSEWHEEL => {
                let volume = VOLUME_WHEEL.load(Ordering::Relaxed);
                let opacity =
                    WHEEL_OPACITY.load(Ordering::Relaxed) && down(VK_CONTROL.0) && down(VK_SHIFT.0);
                // Neither wheel choice can apply: the window under the
                // pointer is not even asked for (that question goes to
                // another program, and the wheel must not wait on it).
                if !wheel_needs_window(volume, opacity) {
                    return None;
                }
                let delta = f32::from(((info.mouseData >> 16) & 0xFFFF) as u16 as i16) / 120.0;
                let root = root_at(info.pt);
                if volume
                    && matches!(
                        class_of(root).as_str(),
                        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                    )
                {
                    // Off the hook's thread: the hook must return at once.
                    std::thread::spawn(move || tzt_core::microphone::nudge_speakers(delta * 0.02));
                    return swallow;
                }
                if opacity && !is_shell(root) {
                    change_opacity(root, delta);
                    return swallow;
                }
                None
            }
            WM_LBUTTONDOWN if ALT_DRAG.load(Ordering::Relaxed) && down(VK_MENU.0) => {
                let root = root_at(info.pt);
                // SAFETY: plain window queries.
                let skip = is_shell(root) || unsafe { IsZoomed(root).as_bool() };
                if skip {
                    return None;
                }
                let mut rect = RECT::default();
                // SAFETY: a valid RECT to fill.
                if unsafe { GetWindowRect(root, &mut rect) }.is_err() {
                    return None;
                }
                *DRAG_FROM.lock().unwrap_or_else(|e| e.into_inner()) = (info.pt, rect);
                DRAGGING.store(root.0 as isize, Ordering::Relaxed);
                swallow
            }
            WM_LBUTTONDOWN if DESKTOP_DOUBLE.load(Ordering::Relaxed) => {
                if matches!(class_of(root_at(info.pt)).as_str(), "Progman" | "WorkerW") {
                    let mut press = DESKTOP_PRESS.lock().unwrap_or_else(|e| e.into_inner());
                    let (at, was) = *press;
                    // SAFETY: no arguments.
                    let within = unsafe { GetDoubleClickTime() };
                    let near = (info.pt.x - was.x).abs() <= 4 && (info.pt.y - was.y).abs() <= 4;
                    if at != 0 && near && info.time.wrapping_sub(at) <= within {
                        *press = (0, info.pt);
                        // Answered off the hook's thread; the click itself
                        // goes on to Windows (on an icon it opens it).
                        crate::desktop_click::double_click(info.pt.x, info.pt.y);
                    } else {
                        *press = (info.time.max(1), info.pt);
                    }
                }
                None
            }
            WM_MOUSEMOVE => {
                let h = DRAGGING.load(Ordering::Relaxed);
                if h != 0 {
                    let (from, rect) = *DRAG_FROM.lock().unwrap_or_else(|e| e.into_inner());
                    let x = rect.left + info.pt.x - from.x;
                    let y = rect.top + info.pt.y - from.y;
                    // SAFETY: a window from WindowFromPoint; no resize.
                    unsafe {
                        crate::counters::count("windows: window placed");
                        let _ = SetWindowPos(
                            HWND(h as *mut _),
                            None,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
                None
            }
            WM_LBUTTONUP if DRAGGING.swap(0, Ordering::Relaxed) != 0 => swallow,
            WM_MBUTTONDOWN
                if MIDDLE_CLOSE.load(Ordering::Relaxed)
                    && info.dwExtraInfo != crate::taskbar_extras::OURS =>
            {
                let root = root_at(info.pt);
                if !matches!(
                    class_of(root).as_str(),
                    "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) {
                    return None;
                }
                MIDDLE_HELD.store(true, Ordering::Relaxed);
                // Answered off the hook's thread: which button it is takes
                // a moment to find out.
                crate::taskbar_extras::middle_click(root.0 as isize, info.pt.x, info.pt.y);
                swallow
            }
            WM_MBUTTONUP
                if info.dwExtraInfo != crate::taskbar_extras::OURS
                    && MIDDLE_HELD.swap(false, Ordering::Relaxed) =>
            {
                swallow
            }
            _ => None,
        }
    }

    /// One wheel notch: 10 % more or less see-through (never under 20 %).
    fn change_opacity(hwnd: HWND, delta: f32) {
        // SAFETY: plain window calls on a top-level window.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let mut alpha = 255u8;
            if ex & WS_EX_LAYERED.0 != 0 {
                let mut a = 0u8;
                let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                if GetLayeredWindowAttributes(hwnd, None, Some(&mut a), Some(&mut flags)).is_ok()
                    && flags.0 & LWA_ALPHA.0 != 0
                {
                    alpha = a;
                }
            } else {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
            }
            let next = (f32::from(alpha) + delta * 25.5).clamp(51.0, 255.0) as u8;
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), next, LWA_ALPHA);
        }
        remember(&SEE_THROUGH, hwnd);
    }

    /// The windows VANTA made see-through, and the ones it pinned on top:
    /// kept so they can be put back (`restore_windows`).
    static SEE_THROUGH: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
    static PINNED: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

    fn remember(list: &std::sync::Mutex<Vec<isize>>, hwnd: HWND) {
        if let Ok(mut l) = list.lock() {
            let h = hwnd.0 as isize;
            if !l.contains(&h) {
                l.push(h);
            }
        }
    }

    fn forget(list: &std::sync::Mutex<Vec<isize>>, hwnd: HWND) {
        if let Ok(mut l) = list.lock() {
            l.retain(|h| *h != hwnd.0 as isize);
        }
    }

    fn take(list: &std::sync::Mutex<Vec<isize>>) -> Vec<isize> {
        list.lock()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default()
    }

    /// Every window VANTA made see-through is solid again.
    pub fn restore_opacity() {
        for h in take(&SEE_THROUGH) {
            let hwnd = HWND(h as *mut core::ffi::c_void);
            // SAFETY: a window handle; one that is gone is skipped.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                }
            }
        }
    }

    /// Every window VANTA pinned on top is let go.
    pub fn restore_on_top() {
        for h in take(&PINNED) {
            let hwnd = HWND(h as *mut core::ffi::c_void);
            // SAFETY: a window handle; one that is gone is skipped.
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    crate::counters::count("windows: window placed");
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    fn ensure_hook() {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("mouse-tweaks".into())
            .spawn(|| {
                // SAFETY: a low-level hook needs this thread's message loop,
                // which runs below for the life of the app. The hook is in
                // place only while one of the mouse choices is on and no
                // game is in front: in a game the pointer goes straight to
                // the game, with nothing of VANTA's on its way.
                unsafe {
                    HOOK_THREAD.store(
                        windows::Win32::System::Threading::GetCurrentThreadId(),
                        Ordering::Relaxed,
                    );
                    crate::hub::on_front(|_| reconsider());
                    let mut held = None;
                    let mut msg = MSG::default();
                    loop {
                        let want =
                            hook_wanted(WANTED.load(Ordering::Relaxed), crate::hub::front().game);
                        if want && held.is_none() {
                            held = SetWindowsHookExW(WH_MOUSE_LL, Some(hook), None, 0).ok();
                        } else if !want {
                            if let Some(h) = held.take() {
                                let _ =
                                    windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(h);
                                // A drag or a press cut short by the hook
                                // going is over: nothing is left half-held
                                // for when the hook comes back.
                                DRAGGING.store(0, Ordering::Relaxed);
                                MIDDLE_HELD.store(false, Ordering::Relaxed);
                            }
                        }
                        if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                            return;
                        }
                    }
                }
            });
    }

    /// One of the mouse choices is on.
    static WANTED: AtomicBool = AtomicBool::new(false);
    /// The thread that holds the hook (0: not started).
    static HOOK_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// Whether a turn of the wheel needs to know which window is under the
    /// pointer: only when the volume choice is on, or the see-through one
    /// with its two keys held.
    pub(super) fn wheel_needs_window(volume: bool, opacity_with_keys: bool) -> bool {
        volume || opacity_with_keys
    }

    /// The hook is in place only when a choice needs it and no game is in
    /// front.
    pub(super) fn hook_wanted(any_choice_on: bool, game_in_front: bool) -> bool {
        any_choice_on && !game_in_front
    }

    /// Has the hook's thread decide again whether the hook should be there.
    fn reconsider() {
        let thread = HOOK_THREAD.load(Ordering::Relaxed);
        if thread != 0 {
            // SAFETY: an empty message posted to a thread of this process.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    thread,
                    windows::Win32::UI::WindowsAndMessaging::WM_NULL,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }

    pub fn set_mouse(
        volume_wheel: bool,
        alt_drag: bool,
        wheel_opacity: bool,
        middle_close: bool,
        desktop_double: bool,
    ) {
        DESKTOP_DOUBLE.store(desktop_double, Ordering::Relaxed);
        VOLUME_WHEEL.store(volume_wheel, Ordering::Relaxed);
        MIDDLE_CLOSE.store(middle_close, Ordering::Relaxed);
        ALT_DRAG.store(alt_drag, Ordering::Relaxed);
        // Turned off: the windows it made see-through are solid again.
        if WHEEL_OPACITY.swap(wheel_opacity, Ordering::Relaxed) && !wheel_opacity {
            restore_opacity();
        }
        let any = volume_wheel || alt_drag || wheel_opacity || middle_close || desktop_double;
        // Called each frame: only a change is news.
        if WANTED.swap(any, Ordering::Relaxed) != any {
            if any {
                ensure_hook();
            }
            reconsider();
        }
    }

    /// Keeps the window in front on top of the others, or lets it go.
    pub fn toggle_on_top() -> Option<bool> {
        // SAFETY: plain window calls on the foreground window.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return None;
            }
            let on = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0;
            let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
            crate::counters::count("windows: window placed");
            SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE).ok()?;
            if on {
                remember(&PINNED, hwnd);
            } else {
                forget(&PINNED, hwnd);
            }
            Some(on)
        }
    }

    // ── The Start button (Windows 10) ───────────────────────────────────

    static HIDE_START: AtomicBool = AtomicBool::new(false);

    fn start_button() -> Option<HWND> {
        // SAFETY: class names are NUL-terminated literals.
        unsafe {
            let tray = FindWindowA(s!("Shell_TrayWnd"), None).ok()?;
            FindWindowExA(Some(tray), None, s!("Start"), None).ok()
        }
    }

    pub fn set_hide_start(on: bool) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        let before = HIDE_START.swap(on, Ordering::Relaxed);
        if before && !on {
            if let Some(b) = start_button() {
                // SAFETY: Explorer's own button, shown again.
                unsafe {
                    let _ = ShowWindow(b, SW_SHOW);
                }
            }
        }
        if !on || STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("start-button".into())
            .spawn(|| loop {
                if HIDE_START.load(Ordering::Relaxed) {
                    if let Some(b) = start_button() {
                        // SAFETY: hides Explorer's button; Explorer may show
                        // it again after a restart, so this repeats.
                        unsafe {
                            if IsWindowVisible(b).as_bool() {
                                let _ = ShowWindow(b, SW_HIDE);
                            }
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            });
    }

    // ── The taskbar's look ──────────────────────────────────────────────

    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }

    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut Accent,
        size: usize,
    }

    type SetWca = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;

    /// 0 normal, 1 clear, 2 blur, 3 acrylic.
    static STYLE: AtomicU8 = AtomicU8::new(0);

    fn accent_for(style: u8) -> Accent {
        let (state, color) = match style {
            1 => (2, 0x0000_0000), // transparent gradient, fully clear
            2 => (3, 0x0000_0000), // blur behind
            3 => (4, 0x1000_0000), // acrylic, lightly tinted
            _ => (0, 0),
        };
        Accent {
            state,
            flags: 2,
            color,
            animation: 0,
        }
    }

    fn set_accent(f: SetWca, hwnd: HWND, style: u8) -> i32 {
        let mut accent = accent_for(style);
        let mut data = CompositionData {
            attribute: 19, // WCA_ACCENT_POLICY
            data: &mut accent,
            size: std::mem::size_of::<Accent>(),
        };
        // SAFETY: the documented-by-use layout of WINDOWCOMPOSITIONATTRIBDATA;
        // both structs live for the call.
        unsafe { f(hwnd, &mut data) }
    }

    fn taskbars() -> Vec<HWND> {
        let mut out = Vec::new();
        // SAFETY: class names are NUL-terminated literals.
        unsafe {
            if let Ok(h) = FindWindowA(s!("Shell_TrayWnd"), None) {
                out.push(h);
            }
            let mut after: Option<HWND> = None;
            while let Ok(h) = FindWindowExA(None, after, s!("Shell_SecondaryTrayWnd"), None) {
                out.push(h);
                after = Some(h);
            }
        }
        out
    }

    pub fn set_taskbar(style: &str) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        let code = match style {
            "clear" => 1,
            "blur" => 2,
            "acrylic" => 3,
            _ => 0,
        };
        if super::is_windows_11() {
            // Windows 11 draws its taskbar with XAML, which this window
            // effect doesn't reach: there the taskbar themes do it
            // (`shell_mods`, through the engine inside Explorer).
            return;
        }
        let before = STYLE.swap(code, Ordering::Relaxed);
        if before != code && code == 0 {
            // Back to Windows' own look once.
            if let Some(f) = load() {
                for h in taskbars() {
                    let _ = set_accent(f, h, 0);
                }
            }
        }
        if code == 0 || STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("taskbar-look".into())
            .spawn(|| {
                let Some(f) = load() else { return };
                // Windows redraws its own look when Start or a menu opens:
                // the chosen one is put back a few times a second.
                loop {
                    let style = STYLE.load(Ordering::Relaxed);
                    if style != 0 {
                        for h in taskbars() {
                            let _ = set_accent(f, h, style);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(if style != 0 {
                        150
                    } else {
                        1000
                    }));
                }
            });
    }

    fn load() -> Option<SetWca> {
        // SAFETY: user32 is loaded in every GUI process; the export's
        // signature is the one Windows has used since Windows 7.
        unsafe {
            let user32 = GetModuleHandleA(s!("user32.dll")).ok()?;
            let p = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                SetWca,
            >(p))
        }
    }
}

/// Sets what the mouse hook does (it starts once anything needs it).
pub fn set_mouse(
    volume_wheel: bool,
    alt_drag: bool,
    wheel_opacity: bool,
    middle_close: bool,
    desktop_double: bool,
) {
    #[cfg(windows)]
    win::set_mouse(
        volume_wheel,
        alt_drag,
        wheel_opacity,
        middle_close,
        desktop_double,
    );
    #[cfg(not(windows))]
    let _ = (
        volume_wheel,
        alt_drag,
        wheel_opacity,
        middle_close,
        desktop_double,
    );
}

/// Hides the Start button from the taskbar (Windows 10), or shows it.
pub fn set_hide_start(on: bool) {
    #[cfg(windows)]
    win::set_hide_start(on);
    #[cfg(not(windows))]
    let _ = on;
}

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

/// Where the taskbar sits: 0 left, 1 top, 2 right, 3 bottom (Windows 10;
/// Windows 11 keeps it at the bottom).
const STUCK: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";

pub fn taskbar_edge() -> Option<u8> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        let key = winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(STUCK)
            .ok()?;
        let raw = key.get_raw_value("Settings").ok()?;
        raw.bytes.get(12).copied().filter(|e| *e <= 3)
    }
    #[cfg(not(windows))]
    None
}

/// Moves the taskbar to an edge; Explorer restarts to show it.
pub fn set_taskbar_edge(edge: u8) -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
        let Ok(key) = winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(STUCK, KEY_READ | KEY_WRITE)
        else {
            return false;
        };
        let Ok(raw) = key.get_raw_value("Settings") else {
            return false;
        };
        let mut bytes = raw.bytes.to_vec();
        if bytes.len() <= 12 || edge > 3 {
            return false;
        }
        bytes[12] = edge;
        let value = winreg::RegValue {
            bytes: bytes.into(),
            vtype: raw.vtype,
        };
        if key.set_raw_value("Settings", &value).is_err() {
            return false;
        }
        std::thread::spawn(tzt_core::tweaks::restart_explorer);
        true
    }
    #[cfg(not(windows))]
    {
        let _ = edge;
        false
    }
}

/// Sets the taskbar's look ("normal", "clear", "blur", "acrylic").
pub fn set_taskbar(style: &str) {
    #[cfg(windows)]
    win::set_taskbar(style);
    #[cfg(not(windows))]
    let _ = style;
}

/// Puts back the windows VANTA changed while it ran: the see-through ones
/// solid, the pinned ones let go. Part of "Reset everything".
pub fn restore_windows() {
    #[cfg(windows)]
    {
        win::restore_opacity();
        win::restore_on_top();
    }
}

/// Pins the window in front on top (or unpins it); `None` when there is
/// no window to pin.
pub fn toggle_on_top() -> Option<bool> {
    #[cfg(windows)]
    return win::toggle_on_top();
    #[cfg(not(windows))]
    None
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn the_mouse_hook_is_never_there_while_a_game_is_in_front() {
        assert!(super::win::hook_wanted(true, false));
        assert!(!super::win::hook_wanted(true, true));
        assert!(!super::win::hook_wanted(false, false));
        assert!(!super::win::hook_wanted(false, true));
        // A wheel turn asks about the window under it only when it must.
        assert!(!super::win::wheel_needs_window(false, false));
        assert!(super::win::wheel_needs_window(true, false));
        assert!(super::win::wheel_needs_window(false, true));
    }
}
