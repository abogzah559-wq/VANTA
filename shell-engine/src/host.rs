//! The side VANTA runs: loads the engine into Explorer, and asks it to read
//! the look again.
use crate::{KEY, STYLE_EVENT};
use windows::core::PCWSTR;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The process that owns the taskbar.
pub fn explorer_pid() -> Option<u32> {
    let class = wide("Shell_TrayWnd");
    // SAFETY: a class name; the window may be gone (then None).
    let hwnd = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.ok()?;
    let mut pid = 0u32;
    // SAFETY: a window handle just found.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// Stores the look for the engine.
pub fn set_style(style: &str) -> bool {
    use winreg_lite::set;
    set(KEY, "TaskbarStyle", style)
}

/// The last gate before the engine is handed to a process: it goes only
/// into Windows' own shell programs, from Windows' own folder, and never
/// into anything else (a game, a browser, any other program), whoever
/// asked and whatever window or process id was passed.
fn only_the_shell(pid: u32) -> Result<(), String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: a handle opened here, read once and closed; the buffer is of
    // the length passed.
    let ok = unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return Err("not loaded: the program could not be named".into());
        };
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        ok
    };
    if !ok {
        return Err("not loaded: the program could not be named".into());
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    if crate::is_shell_program(&path, &windows) {
        Ok(())
    } else {
        Err(format!("not loaded: {path} is not part of Windows' shell"))
    }
}

/// Loads the engine (`dll`, a full path) into Explorer. Each attempt
/// uses a new connection name, as Windows wants.
pub fn inject(dll: &std::path::Path) -> Result<u32, String> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        RegisterWindowMessageW, SendMessageTimeoutW, SetWindowsHookExW, UnhookWindowsHookEx,
        HOOKPROC, SMTO_ABORTIFHUNG, WH_CALLWNDPROC,
    };
    let class = wide("Shell_TrayWnd");
    // SAFETY: a class name; the window may be gone.
    let tray = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
        .map_err(|_| "the taskbar isn't there")?;
    let mut pid = 0u32;
    // SAFETY: a window handle just found.
    let tid = unsafe { GetWindowThreadProcessId(tray, Some(&mut pid)) };
    if tid == 0 {
        return Err("the taskbar isn't there".into());
    }
    only_the_shell(pid)?;
    let path = wide(&dll.to_string_lossy());
    let msg_name = wide(crate::LOAD_MESSAGE);
    // Every thread with a window in the taskbar: its XAML may run on a
    // thread of its own, and only that thread's engine sees it.
    let targets: Vec<(u32, windows::Win32::Foundation::HWND)> = vec![(tid, tray)];
    unsafe extern "system" fn each(
        h: windows::Win32::Foundation::HWND,
        l: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: l is the Vec below, alive for the walk.
        let v = unsafe { &mut *(l.0 as *mut Vec<(u32, windows::Win32::Foundation::HWND)>) };
        // SAFETY: a window from the walk.
        let t = unsafe { GetWindowThreadProcessId(h, None) };
        if t != 0 && !v.iter().any(|(x, _)| *x == t) {
            v.push((t, h));
        }
        true.into()
    }
    // Every window of Explorer, top-level and inside: the taskbar's XAML
    // can live on a thread of its own, with a window of its own.
    struct Walk {
        pid: u32,
        found: Vec<(u32, windows::Win32::Foundation::HWND)>,
    }
    unsafe extern "system" fn top(
        h: windows::Win32::Foundation::HWND,
        l: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: l is the Walk below, alive for the walk.
        let w = unsafe { &mut *(l.0 as *mut Walk) };
        let mut p = 0u32;
        // SAFETY: a window from the walk.
        unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
        if p == w.pid {
            // SAFETY: as above.
            let t = unsafe { GetWindowThreadProcessId(h, None) };
            if t != 0 && !w.found.iter().any(|(x, _)| *x == t) {
                w.found.push((t, h));
            }
            // SAFETY: the callback only touches `w.found`.
            let _ = unsafe {
                windows::Win32::UI::WindowsAndMessaging::EnumChildWindows(
                    Some(h),
                    Some(each),
                    LPARAM(&mut w.found as *mut _ as isize),
                )
            };
        }
        true.into()
    }
    let mut walk = Walk {
        pid,
        found: targets,
    };
    // SAFETY: the callback only touches `walk`, alive for the call.
    let _ = unsafe {
        windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(top),
            LPARAM(&mut walk as *mut Walk as isize),
        )
    };
    let targets = walk.found;
    // SAFETY: our own library, loaded here only to hand Windows its hook;
    // each hook is taken away once its thread has run it.
    unsafe {
        let module = LoadLibraryW(PCWSTR(path.as_ptr()))
            .map_err(|e| format!("can't open the engine ({e})"))?;
        let proc = GetProcAddress(module, windows::core::s!("VantaCallWndHook"))
            .ok_or("the engine has no hook")?;
        let proc: HOOKPROC = Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(i32, WPARAM, LPARAM) -> windows::Win32::Foundation::LRESULT,
        >(proc));
        let msg = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
        {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(std::env::temp_dir().join("vanta-shell.log"))
            {
                let list: Vec<u32> = targets.iter().map(|(t, _)| *t).collect();
                let _ = writeln!(f, "host: hooking threads {list:?}");
            }
        }
        for (thread, window) in targets {
            let Ok(hook) = SetWindowsHookExW(WH_CALLWNDPROC, proc, Some(module.into()), thread)
            else {
                continue;
            };
            let mut out = 0usize;
            SendMessageTimeoutW(
                window,
                msg,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                10_000,
                Some(&mut out),
            );
            let _ = UnhookWindowsHookEx(hook);
        }
    }
    // The engine answers once it runs on the taskbar's thread; until
    // Explorer has built its taskbar it can't, and the caller tries
    // again later.
    for _ in 0..20 {
        if refresh() {
            return Ok(pid);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("the taskbar isn't ready yet".into())
}

/// The running process named `exe` ("StartMenuExperienceHost.exe"), if
/// there is one.
pub fn pid_of(exe: &str) -> Option<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a snapshot of the process list, walked and closed here.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case(exe) {
                    found = Some(entry.th32ProcessID);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        found
    }
}

/// Loads the engine (`dll`, a full path the process can read) into the
/// process named `exe`: the Start menu's or the notification centre's.
/// Their windows aren't among the ones `EnumWindows` lists, so every
/// top-level window is asked for, one after the other. Returns the
/// process it was loaded into.
pub fn inject_into(dll: &std::path::Path, exe: &str) -> Result<u32, String> {
    let pid = pid_of(exe).ok_or("it isn't running")?;
    inject_into_pid(dll, pid).map(|()| pid)
}

/// Every File Explorer window that is open, as a number that names it.
pub fn folder_windows() -> Vec<isize> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let class = wide("CabinetWClass");
    let mut found = Vec::new();
    let mut at = None;
    for _ in 0..2_000 {
        // SAFETY: walks the top-level windows of that class; `at` is the
        // one before.
        let Ok(h) = (unsafe { FindWindowExW(None, at, PCWSTR(class.as_ptr()), PCWSTR::null()) })
        else {
            break;
        };
        found.push(h.0 as isize);
        at = Some(h);
    }
    found
}

/// Loads the engine (`dll`) on the thread of one File Explorer window (from
/// [`folder_windows`]): each such window has a thread, and XAML, of its
/// own. The engine starts there once, however often this is asked.
pub fn inject_window(dll: &std::path::Path, window: isize) -> Result<(), String> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        RegisterWindowMessageW, SendMessageTimeoutW, SetWindowsHookExW, UnhookWindowsHookEx,
        HOOKPROC, SMTO_ABORTIFHUNG, WH_CALLWNDPROC,
    };
    let window = HWND(window as *mut std::ffi::c_void);
    // SAFETY: only asks whose the window is (0 if it is gone).
    let mut owner = 0u32;
    // SAFETY: only asks whose the window is (0 if it is gone).
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    if thread == 0 {
        return Err("the window is gone".into());
    }
    only_the_shell(owner)?;
    let path = wide(&dll.to_string_lossy());
    let msg_name = wide(crate::LOAD_MESSAGE);
    // SAFETY: as in `inject_into_pid`: our own library, loaded here only to
    // hand Windows its hook, which is taken away once the thread has run it.
    unsafe {
        let module = LoadLibraryW(PCWSTR(path.as_ptr()))
            .map_err(|e| format!("can't open the engine ({e})"))?;
        let proc = GetProcAddress(module, windows::core::s!("VantaCallWndHook"))
            .ok_or("the engine has no hook")?;
        let proc: HOOKPROC = Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(i32, WPARAM, LPARAM) -> windows::Win32::Foundation::LRESULT,
        >(proc));
        let msg = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
        let hook = SetWindowsHookExW(WH_CALLWNDPROC, proc, Some(module.into()), thread)
            .map_err(|e| format!("its thread couldn't be reached ({e})"))?;
        let mut out = 0usize;
        SendMessageTimeoutW(
            window,
            msg,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            5_000,
            Some(&mut out),
        );
        let _ = UnhookWindowsHookEx(hook);
    }
    Ok(())
}

/// [`inject_into`], for a process known by its id.
pub fn inject_into_pid(dll: &std::path::Path, pid: u32) -> Result<(), String> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    only_the_shell(pid)?;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, RegisterWindowMessageW, SendMessageTimeoutW, SetWindowsHookExW,
        UnhookWindowsHookEx, HOOKPROC, SMTO_ABORTIFHUNG, WH_CALLWNDPROC,
    };
    let mut targets: Vec<(u32, HWND)> = Vec::new();
    let mut at: Option<HWND> = None;
    for _ in 0..20_000 {
        // SAFETY: walks the top-level windows; `at` is the one before.
        let Ok(h) = (unsafe { FindWindowExW(None, at, PCWSTR::null(), PCWSTR::null()) }) else {
            break;
        };
        let mut owner = 0u32;
        // SAFETY: a window from the walk.
        let thread = unsafe { GetWindowThreadProcessId(h, Some(&mut owner)) };
        if owner == pid && thread != 0 && !targets.iter().any(|(t, _)| *t == thread) {
            targets.push((thread, h));
        }
        at = Some(h);
    }
    if targets.is_empty() {
        return Err("it has no window yet".into());
    }
    let path = wide(&dll.to_string_lossy());
    let msg_name = wide(crate::LOAD_MESSAGE);
    // SAFETY: our own library, loaded here only to hand Windows its hook;
    // each hook is taken away once its thread has run it.
    unsafe {
        let module = LoadLibraryW(PCWSTR(path.as_ptr()))
            .map_err(|e| format!("can't open the engine ({e})"))?;
        let proc = GetProcAddress(module, windows::core::s!("VantaCallWndHook"))
            .ok_or("the engine has no hook")?;
        let proc: HOOKPROC = Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(i32, WPARAM, LPARAM) -> windows::Win32::Foundation::LRESULT,
        >(proc));
        let msg = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
        let mut hooked = 0;
        for (thread, window) in targets {
            let Ok(hook) = SetWindowsHookExW(WH_CALLWNDPROC, proc, Some(module.into()), thread)
            else {
                continue;
            };
            hooked += 1;
            let mut out = 0usize;
            SendMessageTimeoutW(
                window,
                msg,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                10_000,
                Some(&mut out),
            );
            let _ = UnhookWindowsHookEx(hook);
        }
        if hooked == 0 {
            return Err("no thread of it could be reached".into());
        }
    }
    Ok(())
}

/// True once a loaded engine has found the taskbar's background.
pub fn found() -> bool {
    use windows::Win32::System::Threading::SYNCHRONIZATION_SYNCHRONIZE;
    let name = wide(crate::FOUND_EVENT);
    // SAFETY: opens the engine's event by name, if it exists.
    match unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
        Ok(ev) => {
            // SAFETY: our handle, closed so the event lives only with
            // the engine.
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(ev) };
            true
        }
        Err(_) => false,
    }
}

/// Loads the engine and makes sure it reaches the taskbar: the engine
/// only sees the taskbar while Explorer builds it, so when it is loaded
/// into a taskbar already built it finds nothing — then Explorer starts
/// over once and the engine is loaded as it builds the taskbar again.
/// `restart` starts Explorer over (VANTA's own way).
pub fn load_and_reach(dll: &std::path::Path, restart: impl Fn()) -> Result<u32, String> {
    let pid = inject(dll)?;
    for i in 0..60 {
        if found() {
            return Ok(pid);
        }
        // Arrived after the taskbar was built: a button that comes and
        // goes gives the engine a new element to start its walk from.
        if i == 10 {
            poke_taskbar();
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    restart();
    let start = std::time::Instant::now();
    let mut last = String::new();
    while start.elapsed() < std::time::Duration::from_secs(40) {
        match explorer_pid() {
            Some(p) if p != pid => match inject(dll) {
                Ok(p) => {
                    // Explorer builds the taskbar a little after its
                    // XAML is up: give it time.
                    // The taskbar's XAML may come up on a thread that
                    // had no window yet: every new thread gets the hook.
                    for i in 0..250 {
                        if found() {
                            return Ok(p);
                        }
                        if i % 5 == 4 {
                            let _ = inject(dll);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    return Err("the engine didn't find the taskbar".into());
                }
                Err(e) => last = e,
            },
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err(format!("the taskbar didn't come back in time ({last})"))
}

/// Shows a window with a taskbar button for a moment, off screen, so
/// the taskbar makes (and drops) a button.
pub fn poke_taskbar() {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WNDCLASSW,
        WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
    };
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: the default handling for our own window.
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let class = wide("VantaTaskbarPoke");
    let title = wide("VANTA");
    // SAFETY: our own class and window, destroyed below; messages for it
    // are pumped meanwhile.
    unsafe {
        let Ok(module) = GetModuleHandleW(PCWSTR::null()) else {
            return;
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        let Ok(h) = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            -32000,
            -32000,
            10,
            10,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(900) {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let _ = DestroyWindow(h);
    }
}

/// Tells a loaded engine to read the look again.
pub fn refresh() -> bool {
    let name = wide(STYLE_EVENT);
    // SAFETY: opens the engine's event by name, if it exists.
    match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
        // SAFETY: our handle, closed right after: a handle left open
        // would keep the event (and a dead engine) alive here.
        Ok(ev) => unsafe {
            let ok = SetEvent(ev).is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(ev);
            ok
        },
        Err(_) => false,
    }
}

/// A REG_SZ under HKCU, without another crate.
mod winreg_lite {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
    };

    pub fn set(key: &str, name: &str, value: &str) -> bool {
        let k: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let mut h = HKEY::default();
        // SAFETY: strings alive for the calls; the key closed after.
        unsafe {
            if RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), &mut h).is_err() {
                return false;
            }
            let bytes = std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 2);
            let ok = RegSetValueExW(h, PCWSTR(n.as_ptr()), None, REG_SZ, Some(bytes)).is_ok();
            let _ = RegCloseKey(h);
            ok
        }
    }
}
