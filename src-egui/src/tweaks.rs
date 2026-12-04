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
        GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// What the mouse hook does (read by the hook itself).
    static VOLUME_WHEEL: AtomicBool = AtomicBool::new(false);
    static ALT_DRAG: AtomicBool = AtomicBool::new(false);
    static WHEEL_OPACITY: AtomicBool = AtomicBool::new(false);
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
                let delta = f32::from(((info.mouseData >> 16) & 0xFFFF) as u16 as i16) / 120.0;
                let root = root_at(info.pt);
                if VOLUME_WHEEL.load(Ordering::Relaxed)
                    && matches!(
                        class_of(root).as_str(),
                        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                    )
                {
                    // Off the hook's thread: the hook must return at once.
                    std::thread::spawn(move || tzt_core::microphone::nudge_speakers(delta * 0.02));
                    return swallow;
                }
                if WHEEL_OPACITY.load(Ordering::Relaxed)
                    && down(VK_CONTROL.0)
                    && down(VK_SHIFT.0)
                    && !is_shell(root)
                {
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
            WM_MOUSEMOVE => {
                let h = DRAGGING.load(Ordering::Relaxed);
                if h != 0 {
                    let (from, rect) = *DRAG_FROM.lock().unwrap_or_else(|e| e.into_inner());
                    let x = rect.left + info.pt.x - from.x;
                    let y = rect.top + info.pt.y - from.y;
                    // SAFETY: a window from WindowFromPoint; no resize.
                    unsafe {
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

    pub fn set_mouse(volume_wheel: bool, alt_drag: bool, wheel_opacity: bool) {
        VOLUME_WHEEL.store(volume_wheel, Ordering::Relaxed);
        ALT_DRAG.store(alt_drag, Ordering::Relaxed);
        WHEEL_OPACITY.store(wheel_opacity, Ordering::Relaxed);
        if volume_wheel || alt_drag || wheel_opacity {
            ensure_hook();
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
            SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE).ok()?;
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

    /// Windows 11: the taskbar is XAML inside Explorer, so the look is laid
    /// by VANTA's shell engine loaded into Explorer (`vanta_shell.dll`).
    /// It keeps the look on its own; here it is told of a change, and loaded
    /// again when Explorer starts over.
    fn shell_look(style: &str, code: u8) {
        static LAST: AtomicU8 = AtomicU8::new(u8::MAX);
        static WATCH: AtomicBool = AtomicBool::new(false);
        if LAST.swap(code, Ordering::Relaxed) != code {
            vanta_shell::host::set_style(style);
            if code != 0 {
                // Off the UI thread: loading into Explorer can take a moment.
                let _ = std::thread::Builder::new()
                    .name("shell-load".into())
                    .spawn(load_shell);
            } else if vanta_shell::host::refresh() {
                // Windows' own look exactly as it draws it: Explorer starts
                // over without the engine.
                LOADED_IN.store(0, Ordering::Relaxed);
                let _ = std::thread::Builder::new()
                    .name("shell-normal".into())
                    .spawn(tzt_core::tweaks::restart_explorer);
            }
        }
        if code == 0 || WATCH.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("shell-engine".into())
            .spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if LAST.load(Ordering::Relaxed) == 0 {
                    continue;
                }
                let now = vanta_shell::host::explorer_pid().unwrap_or(0);
                if now != 0 && now != LOADED_IN.load(Ordering::Relaxed) {
                    // A new Explorer: give it a moment to build its taskbar.
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    load_shell();
                }
            });
    }

    /// The Explorer the engine was loaded into (its process id).
    static LOADED_IN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// Loads the engine into Explorer once per Explorer, or just tells it
    /// to read the look again.
    fn load_shell() {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(pid) = vanta_shell::host::explorer_pid() else {
            return;
        };
        if (LOADED_IN.load(Ordering::Relaxed) == pid || vanta_shell::host::refresh())
            && vanta_shell::host::found()
        {
            LOADED_IN.store(pid, Ordering::Relaxed);
            vanta_shell::host::refresh();
            return;
        }
        let Some(dll) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("vanta_shell.dll")))
        else {
            return;
        };
        if !dll.exists() {
            shell_log("shell engine: vanta_shell.dll is missing");
            return;
        }
        // Explorer starts over at most once per VANTA run for this.
        static RESTARTED: AtomicBool = AtomicBool::new(false);
        let result = if RESTARTED.load(Ordering::Relaxed) {
            vanta_shell::host::inject(&dll)
        } else {
            vanta_shell::host::load_and_reach(&dll, || {
                RESTARTED.store(true, Ordering::Relaxed);
                // On its own thread: the engine is loaded meanwhile, as the
                // new Explorer builds its taskbar.
                std::thread::spawn(tzt_core::tweaks::restart_explorer);
            })
        };
        match result {
            Ok(pid) => LOADED_IN.store(pid, Ordering::Relaxed),
            Err(e) => shell_log(&format!("shell engine: {e}")),
        }
    }

    fn shell_log(line: &str) {
        if let Some(dir) = crate::windows::aesthetics_page::data_dir() {
            tzt_core::debug::append_debug_log(&dir, line);
        }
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
            // The engine inside Explorer (shell-engine) isn't reliable yet on
            // Windows 11 26H2: it reaches the taskbar only when it arrives
            // while Explorer builds it. Off until it does; the look stays
            // Windows' own.
            let _ = (style, code, shell_look as fn(&str, u8));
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
pub fn set_mouse(volume_wheel: bool, alt_drag: bool, wheel_opacity: bool) {
    #[cfg(windows)]
    win::set_mouse(volume_wheel, alt_drag, wheel_opacity);
    #[cfg(not(windows))]
    let _ = (volume_wheel, alt_drag, wheel_opacity);
}

/// Hides the Start button from the taskbar (Windows 10), or shows it.
pub fn set_hide_start(on: bool) {
    #[cfg(windows)]
    win::set_hide_start(on);
    #[cfg(not(windows))]
    let _ = on;
}

/// Windows' build number (22000 and up is Windows 11), read once.
pub fn windows_build() -> u32 {
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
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

/// Pins the window in front on top (or unpins it); `None` when there is
/// no window to pin.
pub fn toggle_on_top() -> Option<bool> {
    #[cfg(windows)]
    return win::toggle_on_top();
    #[cfg(not(windows))]
    None
}
