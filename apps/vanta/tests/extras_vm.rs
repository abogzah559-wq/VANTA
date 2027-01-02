//! The Tweaks page's handy extras (`07` P2) on a real Windows 11, with real
//! input: the lab VM only (`VANTA_VM=1`), one step at a time
//! (`VANTA_STEP`). Each step prints what it did and checks what Windows
//! says; Character Map is the window it works on, and is closed after.
//!
//! Steps: `mouse` (Alt + drag, Ctrl + Shift + wheel and back, the wheel
//! over the taskbar, a middle click there), `front` (kept on top and let
//! go; never the desktop), `stick` (dragged by its title to the screen's
//! edge and to another window's, and not once it is off), `icons` (a double
//! click on the empty desktop hides its icons and brings them back),
//! `quiet` (Windows' do not disturb on and off, four seconds each),
//! `taskbar` (hidden while a window fills the screen, back after, the
//! user's own setting kept), `die` (the same, then this process ends at
//! once: its guard, `vanta-guard.exe` beside it, gives the setting back),
//! `after` (what the guard left), `menu` (the tray icon's menu closed with
//! Esc gives the keys back to the window that had them).
#![cfg(windows)]
#![allow(unsafe_code)]

use std::time::{Duration, Instant};

use vanta::home::extras::{self, Extra};
use vanta::home::mouse;
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{Ledger, System, Target, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Waits up to `ms` for `f`; whether it came.
fn until(ms: u64, f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if f() {
            return true;
        }
        pause(20);
    }
    f()
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    // SAFETY: one filled input and its size.
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "Windows took the input");
    pause(30);
}

fn key(vk: VIRTUAL_KEY, down: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if down {
                    KEYBD_EVENT_FLAGS(0)
                } else {
                    KEYEVENTF_KEYUP
                },
                ..Default::default()
            },
        },
    };
    // SAFETY: one filled input and its size.
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "Windows took the key");
    pause(30);
}

/// The pointer to a place on the main screen, as a mouse that is moved.
fn point(x: i32, y: i32) {
    // SAFETY: plain questions.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // Windows' 0 to 65535 across the screen, in the middle of the pixel.
    let part = |at: i32, of: i32| (at * 65536 + 32768) / of;
    mouse_input(
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
        part(x, w),
        part(y, h),
        0,
    );
}

fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: a valid place for the answer.
    unsafe { GetWindowRect(h, &mut r) }.unwrap();
    r
}

/// `h` in front as a user brings it there: a click on its title (Windows
/// refuses a program that is not in front itself).
fn to_front(h: HWND) {
    let r = rect(h);
    point(r.left + 120, r.top + 15);
    mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0);
    mouse_input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
    // Past the double-click time.
    pause(800);
    // SAFETY: no arguments.
    assert_eq!(unsafe { GetForegroundWindow() }, h, "in front");
}

fn class(name: PCWSTR) -> Option<HWND> {
    // SAFETY: a NUL-terminated class name.
    unsafe { FindWindowW(name, PCWSTR::null()) }.ok()
}

fn ex_style(h: HWND) -> u32 {
    // SAFETY: a plain question about a window.
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 }
}

/// Character Map, opened, in front, at a place of its own.
struct CharMap(HWND, std::process::Child);

impl CharMap {
    fn open() -> CharMap {
        let program = std::process::Command::new("charmap.exe").spawn().unwrap();
        assert!(until(10_000, || window_of(program.id()).is_some()));
        pause(800);
        let h = window_of(program.id()).expect("Character Map opened");
        // SAFETY: a plain call on a window.
        unsafe { SetWindowPos(h, None, 420, 160, 0, 0, SWP_NOSIZE | SWP_NOZORDER) }.unwrap();
        pause(300);
        to_front(h);
        CharMap(h, program)
    }

    /// Its title, in Windows' language.
    fn title(&self) -> String {
        let mut text = [0u16; 200];
        // SAFETY: a buffer of its own.
        let n = unsafe { GetWindowTextW(self.0, &mut text) };
        String::from_utf16_lossy(&text[..n as usize])
    }

    fn there(&self) -> bool {
        // SAFETY: a plain question.
        unsafe { IsWindow(Some(self.0)) }.as_bool()
    }
}

impl Drop for CharMap {
    fn drop(&mut self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        // SAFETY: a posted message; a window that is gone ignores it.
        unsafe {
            let _ = PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let _ = self.1.wait();
    }
}

/// The visible window of the program `pid`, with a title.
fn window_of(pid: u32) -> Option<HWND> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    unsafe extern "system" fn each(h: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the pair below, for the length of the call.
        unsafe {
            let found = &mut *(found.0 as *mut (u32, Option<HWND>));
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == found.0 && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                found.1 = Some(h);
                return false.into();
            }
        }
        true.into()
    }
    let mut found = (pid, None);
    // SAFETY: the pair outlives the call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM((&raw mut found) as isize));
    }
    found.1
}

/// Another program's window that can be made to fill the screen: this
/// test's own program again (step `window`); it ends with this one.
struct Large(HWND, std::process::Child);

impl Large {
    fn open() -> Large {
        let program = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "vm_step"])
            .env("VANTA_STEP", "window")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        assert!(until(10_000, || window_of(program.id()).is_some()));
        pause(500);
        let h = window_of(program.id()).unwrap();
        to_front(h);
        Large(h, program)
    }

    fn show(&self, how: SHOW_WINDOW_CMD) {
        // SAFETY: a plain call on a window.
        unsafe {
            let _ = ShowWindowAsync(self.0, how);
        }
    }
}

impl Drop for Large {
    fn drop(&mut self) {
        let _ = self.1.kill();
        let _ = self.1.wait();
    }
}

/// The window of [`Large`], in its own program, for a minute.
fn step_window() {
    // SAFETY: a class Windows has ready, on this thread; it is destroyed
    // with the process.
    let _window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("Static"),
            w!("VANTA extras"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            300,
            200,
            600,
            400,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    pump(60_000);
}

/// Handles this thread's messages for `ms`.
fn pump(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: this thread's own messages.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        pause(10);
    }
}

fn auto_hide() -> bool {
    Windows.read(&Target::TaskbarAutoHide) == Ok(Value::Flag { on: true })
}

fn volume() -> Option<i32> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    // SAFETY: plain COM reads; the objects are released when dropped.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        Some((volume.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as i32)
    }
}

/// The middle of the taskbar button whose name holds `name`.
fn taskbar_button(name: &str) -> Option<POINT> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};
    let bar = class(w!("Shell_TrayWnd"))?;
    // SAFETY: plain UI Automation reads.
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = uia.ElementFromHandle(bar).ok()?;
        let all = root
            .FindAll(TreeScope_Descendants, &uia.CreateTrueCondition().ok()?)
            .ok()?;
        (0..all.Length().ok()?).find_map(|i| {
            let el = all.GetElement(i).ok()?;
            let id = el.CurrentAutomationId().ok()?.to_string();
            let called = el.CurrentName().ok()?.to_string();
            if !id.starts_with("Appid:") || !called.contains(name) {
                return None;
            }
            let r = el.CurrentBoundingRectangle().ok()?;
            Some(POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            })
        })
    }
}

fn on(e: Extra) {
    extras::set(e, true);
    assert!(until(2000, mouse::held), "the mouse is listened to");
}

fn step_mouse() {
    let map = CharMap::open();
    // Alt + drag from the middle of it, where a drag alone does nothing.
    on(Extra::AltDrag);
    let from = rect(map.0);
    let (x, y) = ((from.left + from.right) / 2, (from.top + from.bottom) / 2);
    point(x, y);
    key(VK_MENU, true);
    mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0);
    for i in 1..=10 {
        point(x + i * 12, y + i * 7);
    }
    mouse_input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
    key(VK_MENU, false);
    pause(300);
    let to = rect(map.0);
    println!("drag: {from:?} -> {to:?}");
    assert_eq!((to.left - from.left, to.top - from.top), (120, 70));
    assert_eq!(to.right - to.left, from.right - from.left, "its size stays");
    // Alt let go opened no menu.
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a structure of the stated size.
    unsafe {
        let thread = GetWindowThreadProcessId(map.0, None);
        GetGUIThreadInfo(thread, &mut gui).unwrap();
    }
    assert_eq!(gui.flags.0 & GUI_INMENUMODE.0, 0, "no menu after the drag");

    // Three notches down with both keys: 30 % see-through; off: as it was.
    on(Extra::WheelOpacity);
    let was = ex_style(map.0);
    let r = rect(map.0);
    point((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    key(VK_CONTROL, true);
    key(VK_SHIFT, true);
    for _ in 0..3 {
        mouse_input(MOUSEEVENTF_WHEEL, 0, 0, -120);
    }
    key(VK_SHIFT, false);
    key(VK_CONTROL, false);
    pause(300);
    let mut alpha = 0u8;
    // SAFETY: a valid place for the answer.
    unsafe { GetLayeredWindowAttributes(map.0, None, Some(&mut alpha), None) }.unwrap();
    println!("see-through: {alpha}");
    assert!((177..=180).contains(&alpha), "{alpha}");
    extras::set(Extra::WheelOpacity, false);
    pause(300);
    assert_eq!(ex_style(map.0), was, "as it was");

    // The wheel over the taskbar.
    on(Extra::VolumeWheel);
    let bar = rect(class(w!("Shell_TrayWnd")).unwrap());
    point(bar.left + 6, (bar.top + bar.bottom) / 2);
    match volume() {
        Some(before) => {
            let turn = if before > 50 { -120 } else { 120 };
            for _ in 0..3 {
                mouse_input(MOUSEEVENTF_WHEEL, 0, 0, turn);
            }
            pause(500);
            let after = volume().unwrap();
            println!("volume: {before} -> {after}");
            assert_eq!((after - before).abs(), 6, "2 % a notch");
            for _ in 0..3 {
                mouse_input(MOUSEEVENTF_WHEEL, 0, 0, -turn);
            }
        }
        None => println!("volume: no speakers here"),
    }

    // A middle click on its taskbar button closes it.
    on(Extra::MiddleClose);
    let at = taskbar_button(&map.title()).expect("its taskbar button");
    point(at.x, at.y);
    mouse_input(MOUSEEVENTF_MIDDLEDOWN, 0, 0, 0);
    mouse_input(MOUSEEVENTF_MIDDLEUP, 0, 0, 0);
    let closed = until(5000, || !map.there());
    println!("middle click: closed {closed}");
    assert!(closed);

    for e in Extra::ALL {
        extras::set(e, false);
    }
    assert!(until(2000, || !mouse::held()), "let go");
}

fn step_front() {
    let map = CharMap::open();
    // VANTA does not wait for the window's program to do it.
    let on_top = |on: bool| until(1000, || (ex_style(map.0) & WS_EX_TOPMOST.0 != 0) == on);
    assert_eq!(vanta::tweaks::title_in_front(), map.title());
    assert_eq!(vanta::tweaks::toggle_on_top(), Some(true));
    assert!(on_top(true));
    assert_eq!(vanta::tweaks::toggle_on_top(), Some(false));
    assert!(on_top(false));
    // Pinned again, then VANTA quits.
    assert_eq!(vanta::tweaks::toggle_on_top(), Some(true));
    assert!(on_top(true));
    extras::end();
    assert!(on_top(false), "let go at the end");
    for shell in [w!("Progman"), w!("Shell_TrayWnd")] {
        let h = class(shell).unwrap();
        let was = ex_style(h);
        assert_eq!(vanta::tweaks::toggle_window(h), None);
        assert_eq!(ex_style(h), was, "left alone");
    }
    println!("front: ok");
}

/// Drags `h` by its title until its visible left edge is 5 pixels right of
/// `edge`, lets it go, and says where that edge is.
fn dragged_beside(h: HWND, edge: i32) -> i32 {
    to_front(h);
    let r = rect(h);
    let (x, y) = (r.left + 120, r.top + 15);
    point(x, y);
    mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0);
    let way = seen_left(h) - edge - 5;
    for step in 1..=20 {
        point(x - way * step / 20, y);
    }
    pause(200);
    mouse_input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
    pause(300);
    seen_left(h)
}

fn step_stick() {
    use vanta::window_snap::{save, start, Mode, Saved};
    // Beside another window, only when windows stick to windows too.
    let other = Large::open();
    // SAFETY: a plain call on a window.
    unsafe { SetWindowPos(other.0, None, 20, 200, 300, 300, SWP_NOZORDER) }.unwrap();
    pause(300);
    let beside = seen(other.0).right;
    let place = |h: HWND| {
        // SAFETY: a plain call on a window.
        unsafe { SetWindowPos(h, None, beside + 60, 260, 0, 0, SWP_NOSIZE | SWP_NOZORDER) }
            .unwrap();
        pause(300);
    };
    let small = CharMap::open();
    for (mode, sticks) in [
        (Mode::Windows, true),
        (Mode::Edges, false),
        (Mode::Off, false),
    ] {
        save(&Saved { mode });
        start();
        pause(500);
        place(small.0);
        let at = dragged_beside(small.0, beside);
        println!("beside a window, {mode:?}: {} from it", at - beside);
        assert_eq!(at == beside, sticks, "{mode:?}");
    }
    // Off, not to the screen's edge either.
    let at = dragged_beside(small.0, 0);
    println!("the screen's edge, off: {at}");
    assert_ne!(at, 0);
    drop((small, other));
    let map = CharMap::open();
    save(&Saved { mode: Mode::Edges });
    start();
    pause(500);
    let r = rect(map.0);
    // By its title, to the left: the visible edge stops at the screen's
    // while the pointer goes 8 pixels past it.
    let (x, y) = (r.left + 120, r.top + 15);
    point(x, y);
    mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0);
    // To 5 pixels short of the edge, and 5 past where it stops.
    let seen = seen_left(map.0);
    let mut stops = Vec::new();
    for gone in (4..=seen - 5).step_by(4).chain([seen - 5, seen, seen + 5]) {
        point(x - gone, y);
        if gone >= seen - 5 {
            pause(200);
            stops.push(seen_left(map.0));
        }
    }
    println!("stops: {stops:?}");
    let at = seen_left(map.0);
    mouse_input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
    pause(300);
    println!("stick: {seen} -> {at}, after {}", seen_left(map.0));
    assert_eq!(at, 0, "at the edge exactly");
    assert_eq!(seen_left(map.0), 0);
}

/// Where the window's visible left edge is.
fn seen_left(h: HWND) -> i32 {
    seen(h).left
}

/// What is seen of the window, its shadow left out.
fn seen(h: HWND) -> RECT {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    let mut r = RECT::default();
    // SAFETY: a valid place of the size given.
    unsafe {
        DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .unwrap();
    r
}

/// The desktop's list of icons is there to see, as the window itself says.
fn icons_seen() -> bool {
    // SAFETY: plain questions about Explorer's windows.
    unsafe {
        let find = |parent, name| FindWindowExW(parent, None, name, PCWSTR::null()).ok();
        let mut view = class(w!("Progman")).and_then(|p| find(Some(p), w!("SHELLDLL_DefView")));
        let mut after = None;
        while view.is_none() {
            let Ok(worker) = FindWindowExW(None, after, w!("WorkerW"), PCWSTR::null()) else {
                break;
            };
            view = find(Some(worker), w!("SHELLDLL_DefView"));
            after = Some(worker);
        }
        let list = find(Some(view.expect("the desktop")), w!("SysListView32"));
        IsWindowVisible(list.expect("its icons")).as_bool()
    }
}

fn step_icons(dir: &std::path::Path) {
    use vanta::aesthetics::desktop_icons_shown;
    let choose = |on| {
        let mut s = vanta_core::settings::load_settings(dir);
        s.tweak_desktop_double = on;
        vanta_core::settings::persist_settings(dir, &s).unwrap();
        extras::follow();
        pause(800);
    };
    let desktop = || {
        for (key, up) in [
            (VK_LWIN, false),
            (VK_D, false),
            (VK_D, true),
            (VK_LWIN, true),
        ] {
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        dwFlags: if up {
                            KEYEVENTF_KEYUP
                        } else {
                            KEYBD_EVENT_FLAGS(0)
                        },
                        ..Default::default()
                    },
                },
            };
            // SAFETY: one filled input and its size.
            unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        }
        pause(1500);
    };
    let twice = || {
        // SAFETY: plain questions.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        point(w * 3 / 5, h * 3 / 5);
        for _ in 0..2 {
            mouse_input(MOUSEEVENTF_LEFTDOWN, 0, 0, 0);
            mouse_input(MOUSEEVENTF_LEFTUP, 0, 0, 0);
            pause(60);
        }
        pause(2500);
    };
    assert!(desktop_icons_shown() && icons_seen(), "the VM's own");
    desktop();
    choose(true);
    assert!(mouse::held(), "the clicks are heard");
    twice();
    println!(
        "double click: shown {}, seen {}",
        desktop_icons_shown(),
        icons_seen()
    );
    assert!(!desktop_icons_shown() && !icons_seen(), "hidden");
    twice();
    assert!(desktop_icons_shown() && icons_seen(), "back");
    choose(false);
    twice();
    assert!(desktop_icons_shown() && icons_seen(), "off: nothing");
    // The page's own switch does what the double click does.
    vanta::aesthetics::toggle_desktop_icons();
    assert!(until(3000, || !desktop_icons_shown() && !icons_seen()));
    vanta::aesthetics::toggle_desktop_icons();
    assert!(until(3000, || desktop_icons_shown() && icons_seen()));
    desktop();
    extras::end();
    println!("icons: ok");
}

/// Windows' do not disturb, on and as it was.
fn step_quiet() {
    use vanta_shell::quiet::{is_on, set};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    // SAFETY: this thread's own, before anything of COM.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
    let was = is_on().expect("Windows says whether it is on");
    println!("do not disturb: {was}");
    for on in [!was, was] {
        set(on).unwrap();
        assert!(until(3000, || is_on() == Some(on)), "to {on}");
        println!("set to {on}: read back {:?}", is_on());
        pause(4000);
    }
}

fn step_taskbar(die: bool) {
    let dir = vanta_core::paths::data_dir().unwrap();
    assert!(!auto_hide(), "the VM's own setting is off");
    let win = Large::open();
    pause(500);
    extras::set(Extra::HideFilled, true);
    pause(1500);
    assert!(!auto_hide(), "nothing fills the screen");
    // Its own button, a maximise from outside, and minimised while large.
    for (name, fill, back) in [
        ("large", SW_MAXIMIZE, SW_RESTORE),
        ("large, then minimised", SW_MAXIMIZE, SW_MINIMIZE),
    ] {
        win.show(fill);
        pause(2000);
        println!("{name}: hidden {}", auto_hide());
        assert!(auto_hide(), "{name}");
        assert!(vanta::taskbar_extras::hidden());
        if die {
            println!("die: hidden, ending now");
            std::process::abort();
        }
        win.show(back);
        pause(2000);
        println!("{name}, back: hidden {}", auto_hide());
        assert!(!auto_hide(), "{name}, back");
        assert!(!Ledger::sources_in(&dir)
            .iter()
            .any(|s| s == vanta_shell::taskbar::FILLED));
    }
    // Turned off while it is hidden: back at once.
    win.show(SW_MAXIMIZE);
    pause(2000);
    assert!(auto_hide());
    extras::set(Extra::HideFilled, false);
    pause(1000);
    assert!(!auto_hide(), "off: back in view");
    // And when VANTA quits.
    extras::set(Extra::HideFilled, true);
    pause(2000);
    assert!(auto_hide());
    extras::end();
    assert!(!auto_hide(), "VANTA quit: back in view");
    println!("taskbar: ok");
}

/// The tray icon's menu, whose hidden window takes the keys, as the bar's
/// menus do: closed with Esc, the keys are with the window before again.
fn step_menu() {
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    let chars = CharMap::open();
    let ui = vanta_ui::ui::Ui::new().unwrap();
    let menu = vanta::home::menu::TrayMenu::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        || String::from("Here"),
        |_| {},
    )
    .unwrap();
    // The last input is this program's: only then may it take the front.
    key(VK_F13, true);
    key(VK_F13, false);
    menu.open(600, 500, true).unwrap();
    pump(800);
    assert!(menu.is_open());
    // SAFETY: no arguments.
    let front = || unsafe { GetForegroundWindow() };
    assert_eq!(Some(front()), menu.window().hwnd(), "the menu has the keys");
    key(VK_ESCAPE, true);
    key(VK_ESCAPE, false);
    pump(800);
    assert!(!menu.is_open(), "Esc closes it");
    assert_eq!(front(), chars.0, "Character Map has the keys again");
    println!("menu: the front went to the menu and came back");
}

#[test]
#[ignore = "the lab VM: VANTA_VM=1 and VANTA_STEP"]
fn vm_step() {
    assert_eq!(std::env::var("VANTA_VM").as_deref(), Ok("1"));
    let dir = std::path::PathBuf::from(std::env::var("VANTA_DATA_DIR").expect("a data folder"));
    std::fs::create_dir_all(&dir).unwrap();
    // Only what a step turns on.
    if !dir.join("vanta-settings.json").exists() {
        for e in Extra::ALL {
            extras::set(e, false);
        }
    }
    match std::env::var("VANTA_STEP").as_deref() {
        Ok("window") => step_window(),
        Ok("mouse") => step_mouse(),
        Ok("front") => step_front(),
        Ok("stick") => step_stick(),
        Ok("icons") => step_icons(&dir),
        Ok("quiet") => step_quiet(),
        Ok("taskbar") => step_taskbar(false),
        Ok("die") => step_taskbar(true),
        Ok("menu") => step_menu(),
        Ok("after") => {
            println!(
                "after: hidden {}, ledger {:?}",
                auto_hide(),
                Ledger::sources_in(&dir)
            );
            assert!(!auto_hide(), "the guard gave it back");
            assert!(Ledger::sources_in(&dir).is_empty());
        }
        other => panic!("no step {other:?}"),
    }
}
