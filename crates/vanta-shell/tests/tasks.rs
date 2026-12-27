//! The bar's model of open windows against Windows' own list (`04` S1.2's
//! done-when): another process opens and closes 30 windows, minimises,
//! flashes and cloaks some, and after each step the model, kept up to date
//! by events alone, holds exactly the windows `EnumWindows` lists as apps'.
//!
//! The windows are the fixture's own, far off screen and never activated;
//! each has a button on Windows' taskbar while it is open.

// `allow(unsafe_code)`: the fixture's windows and the message loop are
// Win32 calls with no safe wrapper.
#![allow(unsafe_code)]
#![cfg(windows)]

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use vanta_shell::{
    taskband::ProgressState,
    tasks::{Model, Watcher},
    tracker::{normalize_id, WindowTracker},
};
use windows::Win32::{
    Foundation::HWND,
    System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED},
    UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE},
};

/// How long a change may take to reach the model.
const DEADLINE: Duration = Duration::from_secs(3);

/// The fixture process, driven a line at a time.
struct Fixture {
    child: Child,
    input: ChildStdin,
    replies: Receiver<String>,
}

impl Fixture {
    fn start() -> Self {
        let mut child = Command::new(std::env::current_exe().expect("the test's own path"))
            .args(["--exact", "fixture", "--ignored", "--nocapture"])
            .env("VANTA_TASKS_FIXTURE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the fixture starts");
        let input = child.stdin.take().expect("its input");
        let output = child.stdout.take().expect("its output");
        let (send, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Some(reply) = line.strip_prefix("FIXTURE ") {
                    if send.send(reply.to_owned()).is_err() {
                        break;
                    }
                }
            }
        });
        Self {
            child,
            input,
            replies,
        }
    }

    /// Sends `command` and returns the fixture's answer.
    /// Meanwhile this thread's messages are delivered: an app's taskbar
    /// call (an overlay icon) waits for the bar's answer.
    fn ask(&mut self, command: &str) -> String {
        writeln!(self.input, "{command}").expect("the fixture listens");
        self.input.flush().expect("the fixture listens");
        let mut reply = None;
        pump_until(|| {
            reply = self.replies.try_recv().ok();
            reply.is_some()
        });
        let reply = reply.unwrap_or_else(|| panic!("no answer to {command}"));
        assert!(reply.starts_with("ok"), "{command}: {reply}");
        reply
    }

    /// Opens a window and returns it.
    fn open(&mut self) -> isize {
        self.ask("open")
            .split_whitespace()
            .nth(1)
            .and_then(|hwnd| hwnd.parse().ok())
            .expect("the window's handle")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = writeln!(self.input, "quit");
        let _ = self.input.flush();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Delivers this thread's messages (the watcher's events) until `done` or
/// the deadline.
fn pump_until(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let mut msg = MSG::default();
        // SAFETY: This thread's own queue; `msg` is ours.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if done() {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A window as compared: handle, app, minimised.
type Seen = (isize, String, bool);

/// The windows as the model holds them and as `EnumWindows` lists them
/// now (through the tracker's own filter, read afresh): handle, app,
/// minimised.
fn both(watcher: &Watcher) -> (Vec<Seen>, Vec<Seen>) {
    let mut model: Vec<_> = watcher
        .model()
        .apps
        .iter()
        .flat_map(|app| {
            app.windows
                .iter()
                .map(|window| (window.hwnd, app.id.clone(), window.minimized))
        })
        .collect();
    let mut listed: Vec<_> = WindowTracker::default()
        .list_with_workspaces(true)
        .into_iter()
        .map(|window| (window.hwnd, window.app_id, window.minimized))
        .collect();
    model.sort();
    listed.sort();
    (model, listed)
}

/// Waits until the model holds what `expect` asks and matches Windows' list.
fn settle(watcher: &Watcher, step: &str, expect: impl Fn(&Model) -> bool) {
    let matched = pump_until(|| {
        let (model, listed) = both(watcher);
        model == listed && expect(&watcher.model())
    });
    if !matched {
        let (model, listed) = both(watcher);
        let extra: Vec<_> = model.iter().filter(|w| !listed.contains(w)).collect();
        let missing: Vec<_> = listed.iter().filter(|w| !model.contains(w)).collect();
        panic!(
            "{step}: the model does not match Windows' list (or misses the step's change).\n\
             only in the model: {extra:?}\nonly in Windows' list: {missing:?}\nmodel: {:?}",
            watcher.model()
        );
    }
}

fn find(model: &Model, hwnd: isize) -> Option<&vanta_shell::tasks::Window> {
    model.windows().find(|window| window.hwnd == hwnd)
}

fn apartment() {
    // SAFETY: This test thread's apartment, for the windows' properties;
    // left to the thread's end.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

#[test]
fn the_model_follows_thirty_windows_opening_and_closing() {
    apartment();
    let watcher = Watcher::start().expect("the watcher starts");
    settle(&watcher, "at the start", |_| true);
    let mut fixture = Fixture::start();
    let program = normalize_id(&std::env::current_exe().unwrap().to_string_lossy());

    let mut opened = Vec::new();
    for n in 1..=30 {
        let hwnd = fixture.open();
        opened.push(hwnd);
        settle(&watcher, &format!("window {n} opened"), |model| {
            find(model, hwnd).is_some()
        });
    }
    // One app, its windows in the order they opened.
    let model = watcher.model();
    let app = model.app_of(opened[0]).expect("the fixture's app");
    assert_eq!(app.id, program);
    assert_eq!(
        app.windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(),
        opened
    );

    // Minimised and restored.
    for &hwnd in &opened[..3] {
        fixture.ask(&format!("minimize {hwnd}"));
    }
    settle(&watcher, "three minimised", |model| {
        opened[..3]
            .iter()
            .all(|&hwnd| find(model, hwnd).is_some_and(|w| w.minimized))
    });
    for &hwnd in &opened[..3] {
        fixture.ask(&format!("restore {hwnd}"));
    }
    settle(&watcher, "three restored", |model| {
        opened[..3]
            .iter()
            .all(|&hwnd| find(model, hwnd).is_some_and(|w| !w.minimized))
    });

    // Flashing: the button asks for attention until the window is
    // activated or closed.
    fixture.ask(&format!("flash {}", opened[3]));
    settle(&watcher, "one flashing", |model| {
        find(model, opened[3]).is_some_and(|w| w.flashing)
    });

    // Cloaked by its app (as a suspended Store app is): no button; back
    // when uncloaked.
    fixture.ask(&format!("cloak {}", opened[4]));
    settle(&watcher, "one cloaked", |model| {
        find(model, opened[4]).is_none()
    });
    fixture.ask(&format!("uncloak {}", opened[4]));
    settle(&watcher, "one uncloaked", |model| {
        find(model, opened[4]).is_some_and(|w| !w.elsewhere)
    });

    // Closed one at a time.
    for (n, &hwnd) in opened.iter().enumerate() {
        fixture.ask(&format!("close {hwnd}"));
        settle(&watcher, &format!("window {} closed", n + 1), |model| {
            find(model, hwnd).is_none()
        });
    }
    assert!(watcher.model().apps.iter().all(|app| app.id != program));
    drop(fixture);
    drop(watcher);
}

#[test]
#[ignore = "points the live taskbar's calls at the test for a moment and back"]
fn an_apps_progress_and_overlay_icon_reach_the_model_and_go_back_to_explorer() {
    use windows::{
        core::w,
        Win32::UI::WindowsAndMessaging::{FindWindowW, GetPropW},
    };
    apartment();
    // SAFETY: Read-only lookups on Explorer's taskbar.
    let before = unsafe {
        let tray = FindWindowW(w!("Shell_TrayWnd"), None).expect("a taskbar");
        (tray, GetPropW(tray, w!("TaskbandHWND")))
    };
    let watcher = Watcher::start().expect("the watcher starts");
    assert!(watcher.take_taskband());
    let mut fixture = Fixture::start();
    let hwnd = fixture.open();
    settle(&watcher, "opened", |model| find(model, hwnd).is_some());

    // As an app does: a taskbar list made after the bar took the calls.
    fixture.ask(&format!("progress {hwnd} 30"));
    settle(&watcher, "progress", |model| {
        find(model, hwnd)
            .and_then(|w| w.progress)
            .is_some_and(|p| p.state == ProgressState::Normal && (p.fraction - 0.3).abs() < 0.01)
    });
    fixture.ask(&format!("paused {hwnd}"));
    settle(&watcher, "paused", |model| {
        find(model, hwnd)
            .and_then(|w| w.progress)
            .is_some_and(|p| p.state == ProgressState::Paused)
    });
    fixture.ask(&format!("overlay {hwnd}"));
    settle(&watcher, "overlay", |model| {
        find(model, hwnd).is_some_and(|w| w.overlay.is_some())
    });
    fixture.ask(&format!("clear {hwnd}"));
    settle(&watcher, "cleared", |model| {
        find(model, hwnd).is_some_and(|w| w.overlay.is_none() && w.progress.is_none())
    });

    watcher.give_back_taskband();
    // SAFETY: Read-only lookup.
    let after = unsafe { GetPropW(before.0, w!("TaskbandHWND")) };
    assert_eq!(after, before.1, "the calls go back to Explorer");
    fixture.ask(&format!("close {hwnd}"));
    drop(fixture);
    drop(watcher);
}

/// The other process: opens windows and does to them what the test asks,
/// a line at a time on its input, answering `FIXTURE ok ...`.
#[test]
#[ignore = "the fixture process, started by the tests above"]
fn fixture() {
    use windows::{
        core::{w, BOOL, HSTRING},
        Win32::{
            Foundation::{LPARAM, WPARAM},
            Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK},
            System::{
                Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
                LibraryLoader::GetModuleHandleW,
                Threading::GetCurrentThreadId,
            },
            UI::{
                Shell::{ITaskbarList3, TaskbarList, TBPF_NOPROGRESS, TBPF_PAUSED},
                WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DestroyWindow, FlashWindowEx, GetMessageW,
                    LoadIconW, PostThreadMessageW, RegisterClassW, ShowWindow, FLASHWINFO,
                    FLASHW_TRAY, IDI_INFORMATION, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, WM_APP,
                    WNDCLASSW, WS_OVERLAPPEDWINDOW,
                },
            },
        },
    };
    unsafe extern "system" fn plain(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        // SAFETY: Default handling for the fixture's own window.
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    if std::env::var("VANTA_TASKS_FIXTURE").as_deref() != Ok("1") {
        return;
    }
    apartment();
    let (send, commands) = mpsc::channel::<String>();
    // SAFETY: Plain query.
    let thread = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
            // SAFETY: Wakes the fixture's thread; nothing is passed.
            let _ = unsafe { PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0)) };
        }
    });
    let reply = |text: &str| println!("FIXTURE {text}");
    // SAFETY: The fixture's own class and windows; only they are touched.
    unsafe {
        let instance = GetModuleHandleW(None).expect("the module");
        let class = w!("VantaTasksFixture");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(plain),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let mut list: Option<ITaskbarList3> = None;
        let mut count = 0;
        let mut msg = MSG::default();
        'run: while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !(msg.hwnd.is_invalid() && msg.message == WM_APP) {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            while let Ok(line) = commands.try_recv() {
                let mut words = line.split_whitespace();
                let verb = words.next().unwrap_or_default();
                let window = words
                    .next()
                    .and_then(|hwnd| hwnd.parse::<isize>().ok())
                    .map(|hwnd| HWND(hwnd as *mut _));
                let value: u64 = words.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let taskbar = |list: &mut Option<ITaskbarList3>| -> ITaskbarList3 {
                    list.get_or_insert_with(|| {
                        let made: ITaskbarList3 =
                            CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                                .expect("a taskbar list");
                        made.HrInit().expect("the taskbar list starts");
                        made
                    })
                    .clone()
                };
                match (verb, window) {
                    ("open", _) => {
                        count += 1;
                        let hwnd = CreateWindowExW(
                            Default::default(),
                            class,
                            &HSTRING::from(format!("VANTA tasks fixture {count}")),
                            WS_OVERLAPPEDWINDOW,
                            -20000,
                            -20000,
                            300,
                            200,
                            None,
                            None,
                            Some(instance.into()),
                            None,
                        )
                        .expect("a window");
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        reply(&format!("ok {}", hwnd.0 as isize));
                    }
                    ("close", Some(hwnd)) => {
                        let _ = DestroyWindow(hwnd);
                        reply("ok");
                    }
                    ("minimize", Some(hwnd)) => {
                        let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                        reply("ok");
                    }
                    ("restore", Some(hwnd)) => {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        reply("ok");
                    }
                    ("flash", Some(hwnd)) => {
                        let _ = FlashWindowEx(&FLASHWINFO {
                            cbSize: size_of::<FLASHWINFO>() as u32,
                            hwnd,
                            dwFlags: FLASHW_TRAY,
                            uCount: 1,
                            dwTimeout: 0,
                        });
                        reply("ok");
                    }
                    ("cloak" | "uncloak", Some(hwnd)) => {
                        let on = BOOL::from(verb == "cloak");
                        let done = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_CLOAK,
                            (&raw const on).cast(),
                            size_of::<BOOL>() as u32,
                        );
                        reply(&done.map_or_else(|e| format!("failed {e:?}"), |()| "ok".into()));
                    }
                    ("progress", Some(hwnd)) => {
                        let done = taskbar(&mut list).SetProgressValue(hwnd, value, 100);
                        reply(&done.map_or_else(|e| format!("failed {e:?}"), |()| "ok".into()));
                    }
                    ("paused", Some(hwnd)) => {
                        let done = taskbar(&mut list).SetProgressState(hwnd, TBPF_PAUSED);
                        reply(&done.map_or_else(|e| format!("failed {e:?}"), |()| "ok".into()));
                    }
                    ("overlay", Some(hwnd)) => {
                        let icon = LoadIconW(None, IDI_INFORMATION).expect("a system icon");
                        let done = taskbar(&mut list).SetOverlayIcon(hwnd, icon, w!("test"));
                        reply(&done.map_or_else(|e| format!("failed {e:?}"), |()| "ok".into()));
                    }
                    ("clear", Some(hwnd)) => {
                        let list = taskbar(&mut list);
                        let done = list
                            .SetOverlayIcon(hwnd, Default::default(), None)
                            .and_then(|()| list.SetProgressState(hwnd, TBPF_NOPROGRESS));
                        reply(&done.map_or_else(|e| format!("failed {e:?}"), |()| "ok".into()));
                    }
                    ("quit", _) => break 'run,
                    _ => reply(&format!("unknown: {line}")),
                }
            }
        }
    }
}
