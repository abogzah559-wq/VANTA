//! The guard as a program (`01` §10), with this test program standing in
//! for `vanta.exe` ([`stand_in`]). What the stand-in holds is a cursor
//! clip one pixel short of the whole screen, for well under a second at a
//! time, and always given back by the end.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use vanta_core::guard::{
    self as link, held_file, win::Event, Held, Link, Outcome, Watch, MICROPHONE_BACK, RECOVERED,
};
use vanta_core::paths::DATA_DIR_VAR;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ClipCursor, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics,
    IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW, PostThreadMessageW, RegisterClassW,
    ShowWindow, MSG, PM_REMOVE, QS_ALLINPUT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, WM_HOTKEY, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const GUARD: &str = env!("CARGO_BIN_EXE_vanta-guard");
/// What [`stand_in`] does: `app`, `sleep` or `window`.
const MODE: &str = "VANTA_GUARD_TEST_MODE";
/// How long a stand-in lives at most, should a test fail before ending it.
const STAND_IN_LIFE: Duration = Duration::from_secs(60);

/// The cursor clip and the hotkey are the whole session's: one test at a
/// time.
static SCREEN: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    SCREEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The command that runs [`stand_in`]; anything after it (the guard adds
/// [`RECOVERED`]) is taken as a name, not an option.
fn stand_in_command() -> Vec<OsString> {
    let me = std::env::current_exe().unwrap();
    [me.into_os_string()]
        .into_iter()
        .chain(["stand_in", "--exact", "--ignored", "--nocapture", "--"].map(OsString::from))
        .collect()
}

fn spawn_stand_in(mode: &str, dir: &Path) -> Child {
    let command = stand_in_command();
    Command::new(&command[0])
        .args(&command[1..])
        .env(MODE, mode)
        .env(DATA_DIR_VAR, dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// The virtual screen less its last column of pixels: a clip no one
/// notices, and not the "no clip" rectangle.
fn almost_whole_screen() -> RECT {
    // SAFETY: plain queries.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    RECT {
        left: x,
        top: y,
        right: x + w - 1,
        bottom: y + h,
    }
}

fn as_held(r: RECT) -> Held {
    Held::CursorClip {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn clip_now() -> RECT {
    link::win::clip().unwrap()
}

/// Gives the clip back if it is still the tests' (a failed test included).
struct ClipBack;

impl Drop for ClipBack {
    fn drop(&mut self) {
        if clip_now() == almost_whole_screen() {
            // SAFETY: no rectangle: the clip is released.
            let _ = unsafe { ClipCursor(None) };
        }
    }
}

/// Ends a stand-in that is not a child of the test (one the guard
/// started).
fn end(pid: u32) {
    // SAFETY: plain values; the handle is closed here.
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, 1);
            let _ = CloseHandle(p);
        }
    }
}

/// Waits up to `limit` for `done`; how long it took.
fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> Option<Duration> {
    let at = Instant::now();
    while at.elapsed() < limit {
        if done() {
            return Some(at.elapsed());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

/// The stand-ins holding in `dir`: their process and how they started.
fn holding(dir: &Path) -> Vec<(u32, String)> {
    let mut all: Vec<(u32, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let pid = name.strip_prefix("holding-")?.parse().ok()?;
            Some((pid, std::fs::read_to_string(e.path()).ok()?))
        })
        .collect();
    all.sort();
    all
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: the default for every message.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Plays `vanta.exe` for the other tests, in the way [`MODE`] says;
/// nothing without it.
#[test]
#[ignore = "run by the other tests as the app"]
fn stand_in() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let dir = vanta_core::paths::data_dir().unwrap();
    let me = std::process::id();
    let started = Instant::now();
    match mode.as_str() {
        "app" => {
            let recovered = std::env::args().any(|a| a == RECOVERED);
            let watch = Watch {
                pid: me,
                link: 1,
                dir: dir.clone(),
                recovered,
                left_off: None,
                start: stand_in_command(),
            };
            let guard = Link::start(Path::new(GUARD), &watch).unwrap();
            assert!(guard.wait_ready(Duration::from_secs(20)));
            let ours = almost_whole_screen();
            link::hold(&dir, as_held(ours)).unwrap();
            // SAFETY: a valid rectangle.
            unsafe { ClipCursor(Some(&ours)) }.unwrap();
            let how = if recovered { "recovered" } else { "first" };
            std::fs::write(dir.join(format!("holding-{me}")), how).unwrap();
            while started.elapsed() < STAND_IN_LIFE {
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(ClipBack);
            link::release(&dir, &as_held(ours)).unwrap();
        }
        // Started by a guard: with what.
        "asked" => {
            let with = std::env::args().next_back().unwrap();
            std::fs::write(dir.join("asked"), with).unwrap();
        }
        "sleep" => {
            while started.elapsed() < STAND_IN_LIFE {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        "window" => {
            // SAFETY: a class and an off-screen window of this thread,
            // shown without taking the focus; its messages are handled
            // below.
            let hwnd = unsafe {
                let instance = GetModuleHandleW(None).unwrap().into();
                let class = WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: instance,
                    lpszClassName: w!("VANTA.GuardTest"),
                    ..Default::default()
                };
                RegisterClassW(&class);
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("VANTA.GuardTest"),
                    w!("VANTA guard test"),
                    WS_POPUP,
                    -32000,
                    -32000,
                    10,
                    10,
                    None,
                    None,
                    Some(instance),
                    None,
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                hwnd
            };
            std::fs::write(
                dir.join(format!("window-{me}")),
                (hwnd.0 as isize).to_string(),
            )
            .unwrap();
            while started.elapsed() < STAND_IN_LIFE {
                let mut msg = MSG::default();
                // SAFETY: this thread's queue; a valid out slot.
                unsafe {
                    MsgWaitForMultipleObjects(None, false, 50, QS_ALLINPUT);
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        _ => panic!("no mode {mode}"),
    }
}

/// `01` §10, with a cursor clip for the taskbar: killed (as Task Manager
/// does), the app gets Windows' state back within a second and is started
/// again; the started-again app killed within a minute is left off.
#[test]
fn a_killed_app_gets_its_state_back_within_a_second_and_is_started_again_once() {
    let _one = one_at_a_time();
    let _back = ClipBack;
    let dir = tempfile::tempdir().unwrap();
    let ours = almost_whole_screen();
    let mut first = spawn_stand_in("app", dir.path());
    let ended = || {
        for (pid, _) in holding(dir.path()) {
            end(pid);
        }
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(
            wait_for(Duration::from_secs(30), || holding(dir.path()).len() == 1).is_some(),
            "the stand-in never held"
        );
        assert_eq!(holding(dir.path()), [(first.id(), "first".to_owned())]);
        assert_eq!(clip_now(), ours);

        first.kill().unwrap();
        let took = wait_for(Duration::from_secs(3), || clip_now() != ours);
        let took = took.expect("the clip was never given back");
        eprintln!("given back {took:?} after the kill");
        assert!(took < Duration::from_secs(1), "given back after {took:?}");
        let _ = first.wait();
        assert!(!held_file(dir.path(), first.id()).exists());

        assert!(
            wait_for(Duration::from_secs(30), || holding(dir.path()).len() == 2).is_some(),
            "not started again"
        );
        let again = holding(dir.path())
            .into_iter()
            .find(|(pid, _)| *pid != first.id())
            .unwrap();
        assert_eq!(again.1, "recovered");
        assert_eq!(clip_now(), ours);

        end(again.0);
        let took = wait_for(Duration::from_secs(3), || clip_now() != ours);
        let took = took.expect("the clip was never given back the second time");
        eprintln!("given back {took:?} after the second kill");
        assert!(took < Duration::from_secs(1), "given back after {took:?}");
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(holding(dir.path()).len(), 2, "started a third time");
        assert!(!held_file(dir.path(), again.0).exists());
    }));
    ended();
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
}

/// The app's end of a link, played by the test, and its guard.
struct Guarded {
    ready: Event,
    panic: Event,
    stop: Event,
    guard: Child,
}

impl Guarded {
    fn start(watch: &Watch) -> Guarded {
        let name = |what| link::event(watch.pid, watch.link, what);
        Guarded {
            ready: Event::create(&name(link::READY)).unwrap(),
            panic: Event::create(&name(link::PANIC)).unwrap(),
            stop: Event::create(&name(link::STOP)).unwrap(),
            guard: Command::new(GUARD)
                .args(watch.args())
                .env(MODE, "asked")
                .env(DATA_DIR_VAR, &watch.dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        }
    }

    fn outcome(mut self) -> Option<Outcome> {
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.guard.try_wait().unwrap() {
                return Outcome::from_code(status.code()? as u32);
            }
            if Instant::now() > limit {
                let _ = self.guard.kill();
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn watching(dir: &Path, pid: u32, start: Vec<OsString>) -> Watch {
    Watch {
        pid,
        link: 7,
        dir: dir.to_owned(),
        recovered: false,
        left_off: None,
        start,
    }
}

/// A clip that is not the one now, so giving it back changes nothing.
fn not_the_clip() -> Held {
    Held::CursorClip {
        left: 1,
        top: 2,
        right: 3,
        bottom: 4,
    }
}

fn write_held(dir: &Path, pid: u32, all: &[Held]) {
    let file = held_file(dir, pid);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, serde_json::to_vec(all).unwrap()).unwrap();
}

/// How the app ended decides what the guard does after giving back.
#[test]
fn the_guard_does_what_the_app_s_end_calls_for() {
    let dir = tempfile::tempdir().unwrap();
    let me = std::env::current_exe().unwrap();
    let quits = || {
        Command::new(&me)
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let dies = || {
        Command::new(&me)
            .arg("--no-such-option")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let lists = vec![me.clone().into_os_string(), "--list".into()];

    let mut app = quits();
    write_held(dir.path(), app.id(), &[not_the_clip()]);
    let guard = Guarded::start(&watching(dir.path(), app.id(), lists.clone()));
    assert_eq!(guard.outcome(), Some(Outcome::Quit));
    assert!(!held_file(dir.path(), app.id()).exists());
    let _ = app.wait();

    let mut app = dies();
    let guard = Guarded::start(&watching(dir.path(), app.id(), lists.clone()));
    assert_eq!(guard.outcome(), Some(Outcome::Restarted));
    let _ = app.wait();

    let mut app = dies();
    let missing = vec![dir.path().join("missing.exe").into_os_string()];
    let guard = Guarded::start(&watching(dir.path(), app.id(), missing));
    assert_eq!(guard.outcome(), Some(Outcome::StartFailed));
    let _ = app.wait();

    let mut app = dies();
    let watch = Watch {
        recovered: true,
        ..watching(dir.path(), app.id(), lists.clone())
    };
    let guard = Guarded::start(&watch);
    assert_eq!(guard.outcome(), Some(Outcome::LeftOff));
    let _ = app.wait();

    // No link: the guard cannot be told anything, so it gives back at once.
    let mut app = spawn_stand_in("sleep", dir.path());
    write_held(dir.path(), app.id(), &[not_the_clip()]);
    let unlinked = Command::new(GUARD)
        .args(watching(dir.path(), app.id(), lists.clone()).args())
        .status()
        .unwrap();
    assert_eq!(
        Outcome::from_code(unlinked.code().unwrap() as u32),
        Some(Outcome::Unwatched)
    );
    assert!(!held_file(dir.path(), app.id()).exists());
    let _ = app.kill();
    let _ = app.wait();

    let no_arguments = Command::new(GUARD).status().unwrap();
    assert_eq!(
        Outcome::from_code(no_arguments.code().unwrap() as u32),
        Some(Outcome::Arguments)
    );
}

/// Told to stop (nothing held any more), the guard ends and touches
/// nothing: the app may already hold something new under another link.
#[test]
fn a_stopped_guard_ends_and_leaves_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = spawn_stand_in("sleep", dir.path());
    write_held(dir.path(), app.id(), &[not_the_clip()]);
    let guard = Guarded::start(&watching(dir.path(), app.id(), vec!["unused".into()]));
    assert!(guard.ready.wait(Duration::from_secs(20)));
    guard.stop.set();
    assert_eq!(guard.outcome(), Some(Outcome::Stopped));
    assert!(held_file(dir.path(), app.id()).exists());
    let _ = app.kill();
    let _ = app.wait();
}

/// Posts the hotkey to every thread of process `pid`, as Windows does
/// for the thread that registered it; whether one took it.
fn press_hotkey(pid: u32) -> bool {
    // SAFETY: a snapshot closed here; valid entries.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else {
            return false;
        };
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut posted = false;
        let mut more = Thread32First(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32OwnerProcessID == pid {
                posted |=
                    PostThreadMessageW(entry.th32ThreadID, WM_HOTKEY, WPARAM(1), LPARAM(0)).is_ok();
            }
            more = Thread32Next(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        posted
    }
}

/// Whether this thread can take Ctrl+Alt+Shift+V (it gives it back at
/// once): false while another program, a guard, has it.
fn hotkey_is_free() -> bool {
    let chord = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
    // SAFETY: a hotkey of this thread, given back at once.
    unsafe {
        let free = RegisterHotKey(None, 99, chord, 0x56).is_ok();
        if free {
            let _ = UnregisterHotKey(None, 99);
        }
        free
    }
}

/// `01` §10: the guard takes Ctrl+Alt+Shift+V; the hotkey gives
/// everything back, hides the app's windows without its UI thread and
/// tells the app; the microphone's effect is VANTA's own to take away, in
/// a program the guard starts for it (`06` M7).
#[test]
fn the_hotkey_gives_back_hides_the_app_and_tells_it() {
    let _one = one_at_a_time();
    let _back = ClipBack;
    let dir = tempfile::tempdir().unwrap();
    let mut app = spawn_stand_in("window", dir.path());
    let window_file = dir.path().join(format!("window-{}", app.id()));
    assert!(wait_for(Duration::from_secs(30), || window_file.exists()).is_some());
    let hwnd: isize = std::fs::read_to_string(&window_file)
        .unwrap()
        .parse()
        .unwrap();
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: a window handle; a stale one only reads false.
    let shown = || unsafe { IsWindowVisible(hwnd) }.as_bool();
    assert!(shown());

    let ours = almost_whole_screen();
    write_held(dir.path(), app.id(), &[as_held(ours), Held::Microphone]);
    // SAFETY: a valid rectangle.
    unsafe { ClipCursor(Some(&ours)) }.unwrap();
    assert!(
        hotkey_is_free(),
        "Ctrl+Alt+Shift+V belongs to another program"
    );
    let guard = Guarded::start(&watching(dir.path(), app.id(), stand_in_command()));
    assert!(guard.ready.wait(Duration::from_secs(20)));
    assert!(
        wait_for(Duration::from_secs(5), || !hotkey_is_free()).is_some(),
        "the guard never took Ctrl+Alt+Shift+V"
    );
    assert!(wait_for(Duration::from_secs(5), || press_hotkey(guard.guard.id())).is_some());
    assert!(guard.panic.wait(Duration::from_secs(5)));
    assert_ne!(clip_now(), ours);
    assert!(!held_file(dir.path(), app.id()).exists());
    assert!(wait_for(Duration::from_secs(5), || !shown()).is_some());
    assert_eq!(guard.outcome(), Some(Outcome::Panicked));
    let asked = || std::fs::read_to_string(dir.path().join("asked"));
    let with = wait_for(Duration::from_secs(20), || {
        asked().is_ok_and(|a| a == MICROPHONE_BACK)
    });
    assert!(with.is_some(), "{:?}", asked());
    let _ = app.kill();
    let _ = app.wait();
}

/// The toast a started-again app that dies at once leaves (`01` §10): it
/// shows on this screen, so it is run by hand. It is found in Windows'
/// notification history under VANTA's app id, then taken out of it.
#[test]
#[ignore = "shows a toast; run by hand"]
fn the_left_off_toast_shows() {
    let dir = tempfile::tempdir().unwrap();
    let me = std::env::current_exe().unwrap();
    let mut app = Command::new(&me)
        .arg("--no-such-option")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let watch = Watch {
        recovered: true,
        left_off: Some((
            "تُرك VANTA مغلقاً".into(),
            "توقف مرتين خلال دقيقة، وعاد شريط مهام ويندوز.".into(),
        )),
        ..watching(dir.path(), app.id(), vec!["unused".into()])
    };
    let guard = Guarded::start(&watch);
    assert_eq!(guard.outcome(), Some(Outcome::LeftOff));
    let _ = app.wait();

    use windows::core::HSTRING;
    use windows::UI::Notifications::ToastNotificationManager;
    // SAFETY: plain values; "already initialised" is fine.
    let _ = unsafe {
        windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
    };
    let id = HSTRING::from(vanta_core::paths::APP_ID);
    let (tag, group) = (
        HSTRING::from(link::TOAST_TAG),
        HSTRING::from(link::TOAST_GROUP),
    );
    let history = ToastNotificationManager::History().unwrap();
    let ours = |t: &windows::UI::Notifications::ToastNotification| {
        t.Tag().is_ok_and(|x| x == tag) && t.Group().is_ok_and(|x| x == group)
    };
    let found = wait_for(Duration::from_secs(5), || {
        history.GetHistoryWithId(&id).is_ok_and(|all| {
            (0..all.Size().unwrap_or(0)).any(|i| all.GetAt(i).is_ok_and(|t| ours(&t)))
        })
    });
    history.RemoveGroupedTagWithId(&tag, &group, &id).unwrap();
    assert!(found.is_some(), "the toast is not in Windows' history");
    eprintln!("the toast was in Windows' history after {found:?}; taken out");
}
