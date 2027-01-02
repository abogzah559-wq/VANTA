//! The VANTA bar takes the Windows taskbar's place and gives it back
//! (`04` S1.1), on this computer's own screens: turned on and off, the
//! taskbar is hidden and shown again with the user's own auto-hide setting,
//! and maximised windows end at the bar; with `vanta.exe` killed while the
//! bar is on, the guard gives the taskbar back within a second. While it
//! is on, the bar keeps the open windows (`04` S1.2) and takes apps' calls
//! to their taskbar buttons; they go back to Explorer with the taskbar.
//!
//! Each test first gives back what an earlier run that did not finish may
//! have left, and gives it back again if it fails.
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/frames.rs"]
mod frames;
#[path = "support/samples.rs"]
mod samples;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use vanta::home::settings::no_options;
use vanta::home::{bar, App};
use vanta_core::guard::{self, Held};
use vanta_core::ledger::{windows::Windows, Ledger};
use vanta_shell::taskbar;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, TerminateProcess, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, SystemParametersInfoW,
    WindowFromPoint, GWL_EXSTYLE, SM_CMONITORS, SM_CYSCREEN, SPI_GETWORKAREA,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

/// Windows' main taskbar, if Explorer shows one.
fn shell() -> Option<HWND> {
    // SAFETY: a plain lookup.
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()
}

/// Whether Windows' taskbar is hidden as VANTA hides it.
fn ghosted() -> bool {
    let ghost = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
    // SAFETY: a plain query; a gone window reads 0.
    shell().is_some_and(|h| unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } & ghost == ghost)
}

/// Where apps' calls to their taskbar buttons go now (`TaskbandHWND`),
/// and the class of that window.
fn taskband() -> (isize, String) {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetPropW};
    let Some(tray) = shell() else {
        return (0, String::new());
    };
    // SAFETY: plain lookups; `name` is ours.
    unsafe {
        let held = GetPropW(tray, w!("TaskbandHWND"));
        let mut name = [0u16; 64];
        let len = GetClassNameW(HWND(held.0), &mut name);
        (
            held.0 as isize,
            String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)]),
        )
    }
}

/// The open windows as the bar's model holds them and as Windows lists
/// them now, by handle.
fn tasks_and_windows() -> Option<(Vec<isize>, Vec<isize>)> {
    let mut model: Vec<isize> = bar::tasks()?.windows().map(|w| w.hwnd).collect();
    let mut listed: Vec<isize> = vanta_shell::tracker::WindowTracker::default()
        .list_with_workspaces(true)
        .iter()
        .map(|w| w.hwnd)
        .collect();
    model.sort_unstable();
    listed.sort_unstable();
    Some((model, listed))
}

/// Windows' auto-hide setting now.
fn auto_hide() -> bool {
    let mut data = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: `data` is ours, its size set.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    state & ABS_AUTOHIDE as usize != 0
}

/// The primary screen's work area.
fn work_area() -> RECT {
    let mut r = RECT::default();
    // SAFETY: `r` is the out value SPI_GETWORKAREA writes.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&raw mut r as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .unwrap();
    r
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: `r` is ours.
    unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
    r
}

fn screens() -> usize {
    // SAFETY: a plain query.
    unsafe { GetSystemMetrics(SM_CMONITORS) as usize }
}

fn private_bytes() -> usize {
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: this process; `c` is ours, its size set.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut c as *mut _, c.cb) }.unwrap();
    c.PrivateUsage
}

/// The processor's cycles a thread of this process has used.
fn thread_cycles(id: u32) -> u64 {
    use windows::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
    let mut cycles = 0;
    // SAFETY: an open for reading, closed at once; `cycles` is ours.
    unsafe {
        let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id).unwrap();
        QueryThreadCycleTime(thread, &mut cycles).unwrap();
        CloseHandle(thread).unwrap();
    }
    cycles
}

/// This process's processor time so far: its cycles at the processor's
/// nominal frequency. Exact, where `GetProcessTimes` charges whole 15.6 ms
/// clock ticks to whichever thread runs when one falls.
fn cpu() -> Duration {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
    let (mut cycles, mut mhz, mut size) = (0u64, 0u32, 4u32);
    // SAFETY: this process; `cycles` is ours. A read-only registry value
    // into `mhz`, its size given.
    unsafe {
        QueryProcessCycleTime(GetCurrentProcess(), &mut cycles).unwrap();
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("~MHz"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut mhz).cast()),
            Some(&mut size),
        )
        .ok()
        .unwrap();
    }
    // Not what the tests' own guard of the desktop used.
    let guard: u64 = common::guard_threads().into_iter().map(thread_cycles).sum();
    let bar = cycles.saturating_sub(guard);
    Duration::from_secs_f64(bar as f64 / (f64::from(mhz) * 1e6))
}

/// Where these tests keep their files: cargo's folder for them, or the one a
/// copied test program is given.
fn scratch(name: &str) -> PathBuf {
    std::env::var_os("VANTA_TEST_FILES")
        .map_or_else(|| env!("CARGO_TARGET_TMPDIR").into(), PathBuf::from)
        .join(name)
}

/// VANTA in `language`, on a Windows in it: the bar runs as Windows' own
/// taskbar does there.
fn speak(language: &str) {
    vanta::i18n::set_language(language);
    vanta::i18n::pretend_windows_reads(Some(language == "ar"));
}

/// The bar's data folder: one for the whole program, as the guard's link
/// keeps the first it is given.
fn data() -> PathBuf {
    let dir = scratch("bar-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    // Every test starts with the default clock and no theme, whatever a
    // test that stopped half way left saved (a docked clock moves the
    // zones; a theme on the bar darkens it). The hidden icons stay behind
    // their arrow: which of them are out is the user's.
    let mut s = vanta_core::settings::load_settings(&dir);
    let themes = vanta_core::theme::Themes::default();
    let clock = vanta_core::clock::Clock::default();
    let runs_as_windows = s.bar_direction == "windows";
    if s.clock != clock || s.themes != themes || !s.bar_tray_arrow || !runs_as_windows {
        s.bar_direction = "windows".to_owned();
        s.clock = clock;
        s.themes = themes;
        s.bar_tray_arrow = true;
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
    }
    dir
}

/// `vanta-guard.exe` beside this test program, where the app looks for it:
/// copied from where the workspace builds it.
fn guard_beside() {
    lift_foreground_lock();
    let exe = std::env::current_exe().unwrap();
    let built = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join(guard::PROGRAM);
    let beside = exe.with_file_name(guard::PROGRAM);
    assert!(
        built.exists(),
        "{} is not built: cargo build -p vanta-guard",
        built.display()
    );
    let stamp = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if stamp(&built) != stamp(&beside) {
        std::fs::copy(&built, &beside).unwrap();
    }
}

/// What this session's foreground lock was, until a test ends ([`Back`]).
static FOREGROUND_LOCK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// Windows gives the foreground to a click a person makes; to what a test
/// sends only while the session's lock on it is over, which another program
/// may have made endless. None while the test runs.
fn lift_foreground_lock() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETFOREGROUNDLOCKTIMEOUT, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    FOREGROUND_LOCK.get_or_init(|| {
        let mut was = 0u32;
        // SAFETY: the number asked for, in one of ours.
        let read = unsafe {
            SystemParametersInfoW(
                SPI_GETFOREGROUNDLOCKTIMEOUT,
                0,
                Some((&raw mut was).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        lock_foreground(0);
        // None: a test that was ended left it so. Windows' own is 200 s.
        if read.is_err() || was == 0 {
            200_000
        } else {
            was
        }
    });
}

fn lock_foreground(ms: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_SETFOREGROUNDLOCKTIMEOUT, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    // SAFETY: this session's only, not saved; the number goes as the
    // pointer itself.
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_SETFOREGROUNDLOCKTIMEOUT,
            0,
            Some(ms as usize as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
}

/// What the ledger in `dir` holds for the bar.
fn recorded(dir: &Path) -> bool {
    let _ledger = vanta_core::ledger::lock();
    Ledger::open(dir, &Windows).unwrap().has(taskbar::SOURCE)
}

/// Gives back whatever is still the bar's when dropped (a failed test).
struct Back(PathBuf);

impl Drop for Back {
    fn drop(&mut self) {
        if std::thread::panicking() {
            bar::end();
        }
        taskbar::give_back(&self.0);
        if let Some(&was) = FOREGROUND_LOCK.get() {
            lock_foreground(was);
        }
    }
}

/// Turns the app until `done`, for `limit` at most.
fn turn_until(app: &App, limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let at = Instant::now();
    while !done() {
        if at.elapsed() > limit {
            return false;
        }
        app.turn(Duration::from_millis(10)).unwrap();
    }
    true
}

/// What turning the bar on and off measured.
struct Measured {
    private_bytes: usize,
    painted: Duration,
    idle_cpu: Duration,
    idle_redraws: u64,
    /// The bar's windows listed again meanwhile: other apps' windows
    /// changed.
    idle_reads: u64,
}

/// Turns the bar on and off `times` times, checking each time; measures
/// the first.
fn on_and_off(times: usize) -> Option<Measured> {
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let Some(shell) = shell() else {
        eprintln!("no Windows taskbar here: nothing to take over");
        return None;
    };
    let (user, area, deep) = (auto_hide(), work_area(), {
        let r = rect_of(shell);
        r.bottom - r.top
    });
    let band = taskband();
    speak("en");
    let before = private_bytes();
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let mut measured = None;
    let mut made = None;
    for time in 0..times {
        app.set_bar(true).unwrap();
        assert!(
            turn_until(&app, Duration::from_secs(10), || bar::taken()
                && bar::screens() == screens()),
            "turn {time}: not taken"
        );
        assert!(ghosted(), "turn {time}: the taskbar shows");
        assert!(auto_hide(), "turn {time}: auto-hide is off");
        assert!(
            recorded(&dir) || user,
            "turn {time}: the ledger has not the setting"
        );
        // With it the transitions of the windows that are open, where
        // Windows animates them.
        let held = guard::held(&dir, std::process::id());
        assert!(
            held.contains(&Held::Taskbar),
            "turn {time}: the guard does not hold the taskbar: {held:?}"
        );
        // The bars along the bottom, as deep as the taskbar was; maximised
        // windows end at the primary one.
        let bars: Vec<RECT> = bar::windows()
            .iter()
            .filter_map(|w| w.hwnd())
            .map(rect_of)
            .collect();
        assert_eq!(bars.len(), screens());
        // The open windows, as Windows lists them; apps' taskbar calls
        // come to the bar.
        assert!(
            turn_until(&app, Duration::from_secs(5), || tasks_and_windows()
                .is_some_and(|(model, listed)| model == listed)),
            "turn {time}: the bar's windows are not Windows' {:?}",
            tasks_and_windows()
        );
        assert_eq!(taskband().1, "VantaTaskband", "turn {time}");
        // Named for assistive technology, as Windows' own taskbar is.
        for w in bar::windows() {
            let mut name = [0u16; 64];
            // SAFETY: a live window of this thread; `name` is ours.
            let len = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                    w.hwnd().unwrap(),
                    &mut name,
                )
            };
            assert_eq!(String::from_utf16_lossy(&name[..len as usize]), "VANTA bar");
        }
        // SAFETY: a plain query.
        let bottom = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let primary = bars
            .iter()
            .find(|r| r.left <= 0 && 0 < r.right && r.bottom == bottom)
            .copied()
            .expect("a bar along the primary screen's bottom");
        assert_eq!(primary.bottom - primary.top, deep, "turn {time}");
        assert!(
            turn_until(&app, Duration::from_secs(5), || work_area().bottom
                == primary.top),
            "turn {time}: the work area ends at {}, the bar begins at {}",
            work_area().bottom,
            primary.top
        );
        if time == 0 {
            // The apps' icons came: loading them is not idle.
            assert!(turn_until(&app, Duration::from_secs(10), || {
                !vanta::home::bar_apps::loading()
            }));
            // Nor is what follows the first drawing (Windows' libraries
            // settle, the threads that read things end), nor the clock's
            // next minute.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap();
            let past = now.as_secs() % 60;
            let wait = if past < 50 { 3 } else { 63 - past };
            app.turn(Duration::from_secs(wait)).unwrap();
            let ui = app.ui().unwrap();
            made = Some(std::rc::Rc::downgrade(&ui));
            // Idle as the app is: one wait on the thread's messages, 5 s
            // long, as its loop waits with nothing to do (a loop of short
            // waits would measure the test's own wake-ups).
            let (redraws, spent, reads) = (ui.surfaces().redraws(), cpu(), bar::task_reads());
            app.turn(Duration::from_secs(5)).unwrap();
            measured = Some(Measured {
                private_bytes: private_bytes().saturating_sub(before),
                painted: bar::painted_after().unwrap(),
                idle_cpu: cpu() - spent,
                idle_redraws: ui.surfaces().redraws() - redraws,
                idle_reads: bar::task_reads().unwrap_or(0) - reads.unwrap_or(0),
            });
        }

        app.set_bar(false).unwrap();
        assert!(
            turn_until(&app, Duration::from_secs(10), || !bar::holds_ui()),
            "turn {time}: not given back"
        );
        assert!(!ghosted(), "turn {time}: the taskbar is still hidden");
        assert!(bar::tasks().is_none());
        assert_eq!(taskband(), band, "turn {time}: apps' calls not Explorer's");
        assert_eq!(
            auto_hide(),
            user,
            "turn {time}: auto-hide is not the user's"
        );
        assert!(!recorded(&dir), "turn {time}: the ledger still has it");
        assert!(guard::held(&dir, std::process::id()).is_empty());
        assert!(
            turn_until(&app, Duration::from_secs(5), || work_area() == area),
            "turn {time}: the work area is not back"
        );
    }
    // With the bar off the UI goes, as with nothing shown: nothing of the
    // bar keeps it.
    assert!(turn_until(&app, Duration::from_secs(5), || app
        .ui()
        .is_none()));
    assert!(
        made.is_some_and(|ui| ui.upgrade().is_none()),
        "the UI was kept"
    );
    app.quit();
    app.end();
    drop(back);
    assert_eq!(auto_hide(), user);
    measured
}

#[test]
fn turned_on_and_off_the_bar_takes_the_taskbar_s_place_and_gives_it_back() {
    let _only = common::exclusive();
    on_and_off(2);
}

/// `04` S1.1's done-when, and S1's budget: on and off 20 times.
#[test]
#[ignore = "takes the taskbar 20 times; run for S1.1's done-when"]
fn twenty_times_on_and_off() {
    let _only = common::exclusive();
    let Some(m) = on_and_off(20) else {
        return;
    };
    eprintln!(
        "enabling the bar: {:.1} MB private bytes; first paint {:?} after the takeover; \
         idle 5 s: {:?} processor time, {} redraws, windows listed {} times",
        m.private_bytes as f64 / 1_048_576.0,
        m.painted,
        m.idle_cpu,
        m.idle_redraws,
        m.idle_reads
    );
    // S1's 12 MB were for its own bar; the clock, the weather and the
    // status area came after it. Windows keeps what is drawn in sheets of
    // 3 MB, and more screens need more of them: the whole process, with
    // every screen's bar, is held to its 45 MB by `xtask measure`.
    if screens() == 1 {
        assert!(m.private_bytes <= 20 << 20, "the whole bar: 20 MB");
    }
    // S1's 150 ms are the release build's, whose log has them ("bar: shown
    // ... ms after"); this one, not optimised, takes about twice as long.
    let budget = if cfg!(debug_assertions) { 300 } else { 150 };
    assert!(
        m.painted <= Duration::from_millis(budget),
        "S1's budget: 150 ms"
    );
    assert_eq!(m.idle_redraws, 0, "S1's budget: no redraws idle");
    assert!(
        m.idle_cpu <= Duration::from_millis(10),
        "S1's budget: 0 % idle"
    );
}

/// Ends a process the test did not start (the one the guard started
/// again) with `code`.
fn end(pid: u32, code: u32) {
    // SAFETY: plain values; the handle is closed here.
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, code);
            let _ = CloseHandle(p);
        }
    }
}

/// The apps holding the taskbar in `dir`, by their guard's records.
fn holding(dir: &Path) -> Vec<u32> {
    std::fs::read_dir(dir.join("guard"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_prefix("held-")?
                .strip_suffix(".json")?
                .parse()
                .ok()
        })
        .filter(|&pid| guard::held(dir, pid).contains(&Held::Taskbar))
        .collect()
}

/// Waits for `done`, for `limit` at most; how long it took.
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

/// `04` S1.1's done-when and `03` F4.2's: `vanta.exe` killed 5 times with
/// the bar on (as Task Manager ends it, exit code 1) gives the taskbar
/// back within a second with the user's auto-hide. The guard starts it
/// again each time; that one, once it has the taskbar too, is ended with
/// exit code 0, which the guard does not start again.
#[test]
#[ignore = "kills vanta.exe 5 times with the taskbar taken; run for S1.1's done-when"]
fn killed_five_times_the_taskbar_comes_back_within_a_second() {
    let _only = common::exclusive();
    let dir = scratch("bar-kill");
    std::fs::create_dir_all(&dir).unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_vanta"));
    assert!(
        program.with_file_name(guard::PROGRAM).exists(),
        "vanta-guard.exe is not built beside vanta.exe: cargo build -p vanta-guard"
    );
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let user = auto_hide();
    let band = taskband();
    let mut settings = vanta_core::settings::load_settings(&dir);
    settings.vanta_bar = true;
    vanta_core::settings::persist_settings(&dir, &settings).unwrap();
    let start = || -> Child {
        Command::new(program)
            .arg("--background")
            .env("VANTA_DATA_DIR", &dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let taken = |pid: u32| {
        wait_for(Duration::from_secs(30), || {
            ghosted() && auto_hide() && holding(&dir) == [pid] && taskband().1 == "VantaTaskband"
        })
        .is_some()
    };
    // Apps' taskbar calls go back to Explorer with the taskbar.
    let given_back = || {
        wait_for(Duration::from_secs(3), || {
            !ghosted() && auto_hide() == user && holding(&dir).is_empty() && taskband() == band
        })
    };
    let mut leftover = Vec::new();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for kill in 1..=5 {
            let mut app = start();
            leftover.push(app.id());
            assert!(
                taken(app.id()),
                "kill {kill}: the bar never took the taskbar"
            );
            app.kill().unwrap();
            let took = given_back().expect("never given back");
            eprintln!("kill {kill}: the taskbar back {took:?} after the kill");
            assert!(
                took < Duration::from_secs(1),
                "kill {kill}: back after {took:?}"
            );
            assert!(!recorded(&dir), "kill {kill}: the ledger still has it");
            let _ = app.wait();
            // Started again by the guard, it takes the taskbar again.
            let again = wait_for(Duration::from_secs(30), || holding(&dir).len() == 1)
                .map(|_| holding(&dir)[0])
                .expect("not started again with the taskbar");
            leftover.push(again);
            assert!(taken(again));
            end(again, 0);
            let took = given_back().expect("never given back after the quit");
            eprintln!("kill {kill}: started again, ended: the taskbar back after {took:?}");
        }
    }));
    for pid in leftover {
        end(pid, 0);
    }
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    assert_eq!(auto_hide(), user);
    assert!(!ghosted());
}

/// The bar's switch on the Aesthetics page: on, described, as the bar.
fn switch(app: &App) -> Option<(vanta_ui::layout::NodeId, bool)> {
    let s = app.settings()?;
    let snapshot = s.view().snapshot()?;
    snapshot
        .elements
        .iter()
        .find(|e| e.access.name == "VANTA bar" && e.access.role == vanta_ui::widgets::Role::Switch)
        .map(|e| {
            (
                e.access.node,
                e.access.checked == Some(vanta_ui::widgets::Checked::On),
            )
        })
}

/// Aesthetics → Taskbar → "VANTA bar": the switch turns the bar on and
/// saves it; turned off elsewhere (the Overview's strip, the panic
/// hotkey), the switch follows.
#[test]
fn the_switch_on_the_aesthetics_page_turns_the_bar_on_and_follows_it() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_SPACE;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let user = auto_hide();
    speak("en");
    App::start(vanta::home::content(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let settings = app.settings().unwrap();
    settings.choose(vanta::home::pages::aesthetics()).unwrap();
    assert!(turn_until(&app, Duration::from_secs(5), || switch(&app)
        .is_some_and(|(_, on)| !on)));
    let caption = "VANTA's own taskbar in place of Windows', on every screen. \
                   Off, Windows' taskbar is left as it is.";
    let snapshot = settings.view().snapshot().unwrap();
    assert!(snapshot
        .elements
        .iter()
        .any(|e| e.access.name == "VANTA bar" && e.access.description == caption));
    drop(snapshot);

    // Space on the focused switch turns the bar on, and it is saved.
    let (node, _) = switch(&app).unwrap();
    let window = settings.window().clone();
    window.focus(Some(node), Some(true));
    let hwnd = window.hwnd().unwrap();
    let key = |msg: u32, lparam: isize| {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe {
            SendMessageW(
                hwnd,
                msg,
                Some(WPARAM(usize::from(VK_SPACE.0))),
                Some(LPARAM(lparam)),
            )
        };
    };
    key(WM_KEYDOWN, 1);
    key(WM_KEYUP, 1 | (1 << 30) | (1 << 31));
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    assert!(ghosted());
    assert!(vanta_core::settings::load_settings(&dir).vanta_bar);
    assert!(switch(&app).is_some_and(|(_, on)| on));

    // Turned off elsewhere: the switch shows it; the setting is off.
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    assert!(switch(&app).is_some_and(|(_, on)| !on));
    assert!(!vanta_core::settings::load_settings(&dir).vanta_bar);
    assert!(!ghosted());
    assert_eq!(auto_hide(), user);
    drop((settings, window));
    app.quit();
    app.end();
}

/// VANTA's settings window has its button on VANTA's bar, as on Windows'
/// taskbar: minimised, it comes back from there; hidden, its button goes.
/// The bar itself is no app.
#[test]
fn vanta_s_own_window_has_its_button_on_the_bar() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    speak("en");
    App::start(vanta::home::content(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ours = app.settings().unwrap().window().hwnd().unwrap().0 as isize;
    let button = || {
        bar::tasks()?
            .apps
            .into_iter()
            .find(|a| a.windows.iter().any(|w| w.hwnd == ours))
            .map(|a| a.id)
    };
    assert!(
        turn_until(&app, Duration::from_secs(3), || button().is_some()),
        "opened, it is in the model"
    );
    let id = button().unwrap();
    let w = primary_bar();
    assert!(
        turn_until(&app, Duration::from_secs(3), || app_of(&w, &id)
            .is_some_and(|s| s.drawn)),
        "and to be seen on the bar"
    );
    let bars: Vec<isize> = bar::windows()
        .iter()
        .map(|w| w.hwnd().unwrap().0 as isize)
        .collect();
    assert!(
        !bar::tasks()
            .unwrap()
            .windows()
            .any(|w| bars.contains(&w.hwnd)),
        "the bar is no app"
    );
    minimise(ours);
    let small = || {
        bar::tasks()
            .unwrap()
            .windows()
            .any(|w| w.hwnd == ours && w.minimized)
    };
    assert!(
        turn_until(&app, Duration::from_secs(3), small),
        "minimised, the bar knows"
    );
    rest(&app, 500);
    click_at(&w, middle_of(&w, &id), 0);
    assert!(
        turn_until(&app, Duration::from_secs(3), || !iconic(ours) && !small()),
        "a click on its button brings it back"
    );
    app.hide_settings();
    assert!(
        turn_until(&app, Duration::from_secs(3), || button().is_none()),
        "hidden, its button goes"
    );
    drop(w);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    app.quit();
    app.end();
}

/// An app opened while the bar shows comes into it, to be seen, with every
/// look: the plate a look lays behind an app was once asked for narrower
/// than nothing, as its button is laid out only after it is made, and
/// Windows' refusal left a gap in the row.
#[test]
fn an_app_opened_later_is_seen_on_the_bar() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    for (look, parts) in whole_looks() {
        set_look(&dir, &parts);
        bar::relook();
        settle(&app);
        rest(&app, 300);
        let w = primary_bar();
        let before = app.ui().unwrap().errors();
        let apps = Windowed::open(&[("Bar later", 1)]);
        let id = &apps.ids[0].clone();
        assert!(
            turn_until(&app, Duration::from_secs(20), || app_of(&w, id)
                .is_some_and(|s| s.icon && s.drawn)),
            "{look}: it came with its icon: {:?}",
            app_of(&w, id)
        );
        rest(&app, 500);
        let there = app_of(&w, id).unwrap();
        assert!(there.drawn && there.mark.is_some(), "{look}: {there:?}");
        assert_eq!(app.ui().unwrap().errors(), before, "{look}: refused");
        drop(apps);
        assert!(
            turn_until(&app, Duration::from_secs(5), || app_of(&w, id).is_none()),
            "{look}: closed, its button goes"
        );
    }
    set_look(&dir, &vanta_core::bar_look::BarLook::default());
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    app.quit();
    app.end();
}

/// What the screen shows in `r` (physical pixels), to `<dir>/<name>.bmp`.
fn write_screen(r: RECT, dir: &str, name: &str) {
    std::fs::write(format!("{dir}/{name}.bmp"), grab(r).bmp()).unwrap();
}

/// The screen's `r` as it shows now, physical pixels.
fn grab(r: RECT) -> common::Image {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let section =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, section.into());
        BitBlt(
            dc,
            0,
            0,
            width,
            height,
            Some(screen),
            r.left,
            r.top,
            SRCCOPY | CAPTUREBLT,
        )
        .unwrap();
        let bgra =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        common::Image {
            width,
            height,
            bgra,
        }
    }
}

/// The settings window on the Aesthetics page, made in `look` on `ui`,
/// to `<dir>/<what>-<look>.bmp`; with `focus`, the switch focused too
/// (`<dir>/<what>-focus-<look>.bmp`).
fn write_page(ui: &std::rc::Rc<vanta_ui::ui::Ui>, look: (bool, &str), dir: &str, what: &str) {
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETFOCUS};
    let (arabic, name) = look;
    speak(if arabic { "ar" } else { "en" });
    let theme = if name.ends_with("light") {
        Theme::Light
    } else {
        Theme::Dark
    };
    let direction = if arabic {
        Direction::Rtl
    } else {
        Direction::Ltr
    };
    let s = SettingsWindow::new(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: vanta::home::pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    let window = s.window().clone();
    window.show(false);
    // SAFETY: a message to this thread's window.
    unsafe { SendMessageW(window.hwnd().unwrap(), WM_SETFOCUS, None, None) };
    let rest = || {
        let motion = std::rc::Rc::clone(ui.motion());
        ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
            .unwrap();
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
    };
    rest();
    let shot = |file: String| {
        let image = common::capture(window.hwnd().unwrap(), false).unwrap();
        std::fs::write(format!("{dir}/{file}.bmp"), image.bmp()).unwrap();
    };
    shot(format!("{what}-{name}"));
    let switch = s.view().snapshot().unwrap().elements.into_iter().find(|e| {
        e.access.role == vanta_ui::widgets::Role::Switch
            && e.access.name == vanta::i18n::tr("VANTA bar")
    });
    if let Some(e) = switch {
        window.focus(Some(e.access.node), Some(true));
        rest();
        shot(format!("{what}-focus-{name}"));
    }
    drop(s);
    window.close();
}

/// S1.1's pictures (`02` §12): the screen's bottom with Windows' taskbar
/// (`windows-<mode>`), then with the bar in its place (`bar-<mode>`), in
/// Windows' own mode; the Aesthetics page with the switch on and off, its
/// focus ring too, in each look (`on-<look>`, `off-<look>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_shots --
/// --ignored`. With `VANTA_BAR_THEME=<id>`, the bar shows that theme
/// (`04` S6, "also on the bar").
#[test]
#[ignore = "takes the taskbar and writes pictures; run by hand"]
fn bar_shots() {
    const LOOKS: [(bool, &str); 4] = [
        (false, "en-dark"),
        (true, "ar-dark"),
        (false, "en-light"),
        (true, "ar-light"),
    ];
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    let themed = std::env::var("VANTA_BAR_THEME").ok();
    if let Some(id) = &themed {
        samples::theme(&dir, id);
    }
    let mut s = vanta_core::settings::load_settings(&dir);
    s.themes = vanta_core::theme::Themes {
        on_bar: themed.is_some(),
        current: themed,
    };
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    guard_beside();
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    let shell = shell().expect("a Windows taskbar");
    let user = auto_hide();
    let bottom = rect_of(shell);
    // The taskbar and twice its depth above it: where maximised windows end.
    let strip = RECT {
        top: bottom.top - 2 * (bottom.bottom - bottom.top),
        ..bottom
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    write_screen(strip, &out, &format!("windows-{mode}"));
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    // Its apps' icons came, and what moves has settled.
    assert!(turn_until(&app, Duration::from_secs(10), || {
        !vanta::home::bar_apps::loading()
    }));
    let at = Instant::now();
    while at.elapsed() < Duration::from_millis(500) {
        app.turn(Duration::from_millis(50)).unwrap();
    }
    for w in bar::windows() {
        for s in vanta::home::bar_apps::shown(&w) {
            eprintln!("{s:?}");
        }
    }
    write_screen(strip, &out, &format!("bar-{mode}"));
    let ui = app.ui().unwrap();
    for (arabic, look) in LOOKS {
        write_page(&ui, (arabic, look), &out, "on");
    }
    drop(ui);
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    assert!(turn_until(&app, Duration::from_secs(5), || app
        .ui()
        .is_none()));
    let ui = vanta_ui::ui::Ui::new().unwrap();
    for (arabic, look) in LOOKS {
        write_page(&ui, (arabic, look), &out, "off");
    }
    drop(ui);
    speak("en");
    app.quit();
    app.end();
    assert_eq!(auto_hide(), user);
    assert!(!ghosted());
}

/// The bar held on until the file `VANTA_HOLD` names appears (five
/// minutes at most), for looking at it from outside:
/// `VANTA_HOLD=<file> cargo test -p vanta --test bar bar_held -- --ignored`.
#[test]
#[ignore = "takes the taskbar until told; run by hand"]
fn bar_held() {
    let until = std::env::var("VANTA_HOLD").expect("VANTA_HOLD names a file");
    let _ = std::fs::remove_file(&until);
    let _only = common::exclusive();
    let dir = data();
    guard_beside();
    let _back = Back(dir.clone());
    taskbar::give_back(&dir);
    let user = auto_hide();
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    std::fs::write(format!("{until}.on"), "on").unwrap();
    turn_until(&app, Duration::from_secs(300), || {
        Path::new(&until).exists()
    });
    let _ = std::fs::remove_file(format!("{until}.on"));
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    assert_eq!(auto_hide(), user);
    assert!(!ghosted());
}

// ------------------------------------------------- the apps on the bar (S1.3)

/// The test's apps, as the bar names them; none is open when it starts.
const CHARMAP: &str = r"c:\windows\system32\charmap.exe";
const MSINFO: &str = r"c:\windows\system32\msinfo32.exe";
/// Pinned by a dropped shortcut, never opened.
const DXDIAG: &str = r"c:\windows\system32\dxdiag.exe";

/// `wParam`'s keys with a mouse message.
const MK_LBUTTON: usize = 0x0001;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;

/// The bar along the primary screen's bottom.
fn primary_bar() -> vanta_ui::Window {
    // SAFETY: a plain query.
    let bottom = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    bar::windows()
        .into_iter()
        .find(|w| {
            let r = rect_of(w.hwnd().unwrap());
            r.left <= 0 && 0 < r.right && r.bottom == bottom
        })
        .expect("a bar along the primary screen's bottom")
}

fn apps_of(w: &vanta_ui::Window) -> Vec<vanta::home::bar_apps::Shown> {
    vanta::home::bar_apps::shown(w)
}

fn ids_of(w: &vanta_ui::Window) -> Vec<String> {
    apps_of(w).into_iter().map(|s| s.id).collect()
}

fn app_of(w: &vanta_ui::Window, id: &str) -> Option<vanta::home::bar_apps::Shown> {
    apps_of(w).into_iter().find(|s| s.id == id)
}

/// Where `id`'s button is, DIPs in its bar.
fn middle_of(w: &vanta_ui::Window, id: &str) -> (f32, f32) {
    let r = app_of(w, id)
        .unwrap_or_else(|| panic!("{id} is not on the bar"))
        .frame;
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// `at` (DIPs in `w`) on the screen, physical pixels.
fn on_screen(w: &vanta_ui::Window, at: (f32, f32)) -> (i32, i32) {
    let r = rect_of(w.hwnd().unwrap());
    let s = w.scale();
    (
        r.left + (at.0 * s).round() as i32,
        r.top + (at.1 * s).round() as i32,
    )
}

/// Sends a mouse message at `at` (DIPs in `w`'s client area).
fn mouse(w: &vanta_ui::Window, msg: u32, keys: usize, at: (f32, f32)) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let s = w.scale();
    let (x, y) = ((at.0 * s).round() as i32, (at.1 * s).round() as i32);
    let l = ((y & 0xFFFF) << 16) | (x & 0xFFFF);
    // SAFETY: a message to this thread's window.
    unsafe {
        SendMessageW(
            w.hwnd().unwrap(),
            msg,
            Some(WPARAM(keys)),
            Some(LPARAM(l as isize)),
        )
    };
}

/// A click at `at` with `keys` held, as Windows sends it.
fn click_at(w: &vanta_ui::Window, at: (f32, f32), keys: usize) {
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
    mouse(w, WM_MOUSEMOVE, keys, at);
    mouse(w, WM_LBUTTONDOWN, MK_LBUTTON | keys, at);
    mouse(w, WM_LBUTTONUP, keys, at);
}

/// A drag from `from` to `to` (DIPs in `w`; past its edges too), in steps.
fn drag_to(app: &App, w: &vanta_ui::Window, from: (f32, f32), to: (f32, f32)) {
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
    mouse(w, WM_MOUSEMOVE, 0, from);
    mouse(w, WM_LBUTTONDOWN, MK_LBUTTON, from);
    for step in 1..=12 {
        let t = step as f32 / 12.0;
        let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        mouse(w, WM_MOUSEMOVE, MK_LBUTTON, at);
        app.turn(Duration::from_millis(16)).unwrap();
    }
    mouse(w, WM_LBUTTONUP, 0, to);
    rest(app, 400);
}

/// Turns the app for `ms`.
fn rest(app: &App, ms: u64) {
    let at = Instant::now();
    while at.elapsed() < Duration::from_millis(ms) {
        app.turn(Duration::from_millis(10)).unwrap();
    }
}

/// `id`'s windows as the bar's model holds them, in the order they opened.
fn windows_of(id: &str) -> Vec<isize> {
    bar::tasks()
        .and_then(|m| m.apps.into_iter().find(|a| a.id == id))
        .map(|a| a.windows.into_iter().map(|w| w.hwnd).collect())
        .unwrap_or_default()
}

fn iconic(hwnd: isize) -> bool {
    // SAFETY: a plain query; a gone window reads false.
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(hwnd as *mut _)) }.as_bool()
}

fn minimise(hwnd: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWMINNOACTIVE};
    // SAFETY: a window of an app the test opened.
    unsafe {
        let _ = ShowWindow(HWND(hwnd as *mut _), SW_SHOWMINNOACTIVE);
    }
}

fn foreground() -> isize {
    // SAFETY: a plain query.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize
}

/// Closes the windows of the test's apps, and ends their programs if they
/// stay: the apps were not open when it started.
struct Opened;

impl Opened {
    fn close(id: &str) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        for hwnd in listed(id) {
            // SAFETY: a window of an app the test opened.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        for id in [CHARMAP, MSINFO, DXDIAG] {
            for hwnd in listed(id) {
                let mut pid = 0;
                // SAFETY: a plain query.
                unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
                end(pid, 0);
            }
        }
    }
}

/// `id`'s windows as Windows lists them now.
fn listed(id: &str) -> Vec<isize> {
    vanta_shell::tracker::WindowTracker::default()
        .list_with_workspaces(true)
        .into_iter()
        .filter(|w| w.app_id == id)
        .map(|w| w.hwnd)
        .collect()
}

/// A data object for `files`, as File Explorer gives one when they are
/// dragged.
fn dragged(file: &Path) -> windows::Win32::System::Com::IDataObject {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};
    // SAFETY: COM is on this thread (the UI's); the path outlives the call.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None).unwrap();
        item.BindToHandler(None, &BHID_DataObject).unwrap()
    }
}

/// A shortcut to `program` at `link`.
fn shortcut(link: &Path, program: &str) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM is on this thread; the strings outlive the calls.
    unsafe {
        let made: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        made.SetPath(&HSTRING::from(program)).unwrap();
        made.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(link.as_os_str()), true)
            .unwrap();
    }
}

/// Holds `file` over `at` (DIPs in `w`) for `ms`, then lets go there:
/// what the bar said it would do on entering and on the drop.
fn hold_and_drop(
    app: &App,
    w: &vanta_ui::Window,
    file: &Path,
    at: (f32, f32),
    ms: u64,
) -> (u32, u32) {
    use windows::Win32::Foundation::POINTL;
    use windows::Win32::System::Ole::{
        DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    let target = vanta::home::bar_drop::target(w.hwnd().unwrap());
    let data = dragged(file);
    let (x, y) = on_screen(w, at);
    let point = POINTL { x, y };
    let all = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    let (mut entered, mut dropped) = (all, all);
    // SAFETY: the target's own methods, with live arguments.
    unsafe {
        target
            .DragEnter(&data, MODIFIERKEYS_FLAGS(0), point, &mut entered)
            .unwrap();
        let mut over = all;
        target
            .DragOver(MODIFIERKEYS_FLAGS(0), point, &mut over)
            .unwrap();
    }
    rest(app, ms);
    // SAFETY: as above.
    unsafe {
        target
            .Drop(&data, MODIFIERKEYS_FLAGS(0), point, &mut dropped)
            .unwrap();
    }
    rest(app, 300);
    (entered.0, dropped.0)
}

/// `04` S1.3's done-when on this computer's own screen, against
/// `_dev/research/taskbar-parity.md` (each step names its rows). Pinning
/// and unpinning from the menu (rows 7 to 9) come with the menu in S1.5:
/// `vanta_shell::order`'s tests hold what they do to the order.
#[test]
fn the_bar_s_apps_do_what_windows_11_s_taskbar_does() {
    use vanta::home::bar_apps;
    use vanta_shell::order;
    use windows::Win32::System::Ole::{DROPEFFECT_LINK, DROPEFFECT_NONE};
    use windows::Win32::UI::WindowsAndMessaging::{WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEWHEEL};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    for id in [CHARMAP, MSINFO, DXDIAG] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    let scratch = scratch("bar-apps");
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let pins_file = dir.join("bar-pins.json");
    // VANTA's own pins: System Information alone.
    order::save(&pins_file, &[MSINFO.to_owned()]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let on = |app: &std::rc::Rc<App>| {
        app.set_bar(true).unwrap();
        assert!(turn_until(app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        let w = primary_bar();
        assert!(turn_until(app, Duration::from_secs(5), || app_of(
            &w, MSINFO
        )
        .is_some()));
        w
    };
    let mut w = on(&app);

    // Every app has its icon.
    assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
        .iter()
        .all(|s| s.icon)));

    // 1: the pinned app first, not running.
    let ids = ids_of(&w);
    assert_eq!(ids[0], MSINFO, "{ids:?}");
    assert!(app_of(&w, MSINFO).is_some_and(|s| s.pinned && s.windows == 0));

    // Not running, it says its name under the pointer (0.2.4 said nothing).
    let pointer = Pointer::keep();
    pointer.away();
    rest(&app, 300);
    pointer.to(&w, middle_of(&w, MSINFO));
    let named = || vanta::home::bar_apps::named(&w);
    assert!(
        turn_for(&app, Duration::from_secs(3), || named().is_some()).is_some(),
        "no name under the pointer"
    );
    let name = app_of(&w, MSINFO).unwrap().name;
    assert_eq!(named(), Some((MSINFO.to_owned(), name)));
    // Its menu opens: the name does not stay over it.
    context_at(&w, middle_of(&w, MSINFO));
    let menu = || vanta::home::bar_menu::current().filter(|m| m.is_open());
    assert!(turn_for(&app, Duration::from_secs(3), || menu().is_some()).is_some());
    assert!(turn_for(&app, Duration::from_secs(1), || named().is_none()).is_some());
    rest(&app, 1000);
    assert_eq!(named(), None, "its name over its menu");
    menu().unwrap().close().unwrap();
    rest(&app, 400);
    pointer.away();
    assert!(turn_for(&app, Duration::from_secs(3), || named().is_none()).is_some());
    drop(pointer);

    // 2: an app that is not pinned opens: its button comes after the others.
    let mut started = Command::new(CHARMAP).spawn().unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(10), || app_of(&w, CHARMAP)
            .is_some_and(|s| s.windows == 1)),
        "Character Map did not come"
    );
    assert_eq!(ids_of(&w).last().map(String::as_str), Some(CHARMAP));

    // 17, 3: a click on the pinned app starts it, under its one button.
    click_at(&w, middle_of(&w, MSINFO), 0);
    assert!(
        turn_until(&app, Duration::from_secs(30), || app_of(&w, MSINFO)
            .is_some_and(|s| s.windows >= 1)),
        "System Information did not start"
    );
    let ids = ids_of(&w);
    assert_eq!(ids.iter().filter(|i| *i == MSINFO).count(), 1, "{ids:?}");
    assert_eq!(ids[0], MSINFO);
    // Its window shows over it from now on, named.
    {
        let pointer = Pointer::keep();
        pointer.to(&w, middle_of(&w, MSINFO));
        let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
        let shows = || previews.showing().is_some_and(|(id, _)| id == MSINFO);
        assert!(turn_for(&app, Duration::from_secs(3), shows).is_some());
        rest(&app, 700);
        assert_eq!(vanta::home::bar_apps::named(&w), None);
        pointer.away();
        let gone = || previews.showing().is_none();
        assert!(turn_for(&app, Duration::from_secs(3), gone).is_some());
    }

    // 22, 23: a middle click and a Shift+click open new instances.
    let at = middle_of(&w, CHARMAP);
    mouse(&w, WM_MBUTTONDOWN, 0x0010, at);
    mouse(&w, WM_MBUTTONUP, 0, at);
    assert!(
        turn_until(&app, Duration::from_secs(10), || windows_of(CHARMAP).len()
            == 2),
        "the middle click opened no new Character Map"
    );
    click_at(&w, middle_of(&w, CHARMAP), MK_SHIFT);
    assert!(
        turn_until(&app, Duration::from_secs(10), || windows_of(CHARMAP).len()
            == 3),
        "Shift+click opened no new Character Map"
    );
    assert_eq!(app_of(&w, CHARMAP).unwrap().windows, 3);

    // 6: one of several windows closes: the button stays where it is.
    let place = ids_of(&w).iter().position(|i| i == CHARMAP);
    let third = windows_of(CHARMAP)[2];
    {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        // SAFETY: a window the test opened.
        unsafe { PostMessageW(Some(HWND(third as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) }
            .unwrap();
    }
    assert!(turn_until(&app, Duration::from_secs(10), || windows_of(
        CHARMAP
    )
    .len()
        == 2));
    assert_eq!(ids_of(&w).iter().position(|i| i == CHARMAP), place);

    // 22 with "Middle click closes the app" on (`07` P2's handy extras):
    // the one used last closes, and no new one opens.
    {
        use vanta::home::extras::{self, Extra};
        click_at(&w, middle_of(&w, CHARMAP), MK_SHIFT);
        assert!(turn_until(&app, Duration::from_secs(10), || windows_of(
            CHARMAP
        )
        .len()
            == 3));
        rest(&app, 500);
        let before = windows_of(CHARMAP);
        // Nothing outside the bar is listened to for it here.
        extras::use_fake(true);
        extras::set(Extra::MiddleClose, true);
        assert!(extras::doing().bar_close && !extras::doing().mouse.middle_close);
        let at = middle_of(&w, CHARMAP);
        mouse(&w, WM_MBUTTONDOWN, 0x0010, at);
        mouse(&w, WM_MBUTTONUP, 0, at);
        assert!(
            turn_until(&app, Duration::from_secs(10), || windows_of(CHARMAP).len()
                == 2),
            "the middle click closed no Character Map"
        );
        rest(&app, 500);
        let after = windows_of(CHARMAP);
        assert!(after.len() == 2 && after.iter().all(|h| before.contains(h)));
        extras::set(Extra::MiddleClose, false);
        extras::use_fake(false);
    }

    // 21 (S1.5): a click on an app of several windows, minimised,
    // shows them over its button and brings none back (18 is the app of
    // one window below).
    let maps = windows_of(CHARMAP);
    for &m in &maps {
        minimise(m);
    }
    assert!(turn_until(&app, Duration::from_secs(5), || maps
        .iter()
        .all(|&m| iconic(m))));
    let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
    click_at(&w, middle_of(&w, CHARMAP), 0);
    assert!(
        turn_until(&app, Duration::from_secs(2), || previews
            .showing()
            .is_some_and(|(id, _)| id == CHARMAP)),
        "the click showed no Character Map windows"
    );
    assert!(maps.iter().all(|&m| iconic(m)), "a Character Map came back");
    previews.close();
    assert!(turn_until(&app, Duration::from_secs(2), || previews
        .showing()
        .is_none()));
    // Windows gives the foreground to the bar on a click a person makes,
    // not always on one a test sends: the steps below check what the bar
    // does to the windows, and the foreground where Windows gave it.
    let mut kept = Vec::new();

    // 18, 19, 20, with an app of one window: a click on it minimised
    // restores it; in front minimises it; a double click minimises it and
    // brings it back.
    let info = windows_of(MSINFO)[0];
    minimise(info);
    assert!(turn_until(&app, Duration::from_secs(5), || iconic(info)));
    click_at(&w, middle_of(&w, MSINFO), 0);
    assert!(
        turn_until(&app, Duration::from_secs(5), || !iconic(info)),
        "System Information did not come back"
    );
    if turn_until(&app, Duration::from_secs(3), || foreground() == info) {
        // The app in front shows it.
        assert!(turn_until(&app, Duration::from_secs(5), || app_of(
            &w, MSINFO
        )
        .is_some_and(|s| s.front)));
        click_at(&w, middle_of(&w, MSINFO), 0);
        assert!(turn_until(&app, Duration::from_secs(5), || iconic(info)));
        click_at(&w, middle_of(&w, MSINFO), 0);
        assert!(turn_until(&app, Duration::from_secs(5), || !iconic(info)));
        if turn_until(&app, Duration::from_secs(3), || foreground() == info) {
            click_at(&w, middle_of(&w, MSINFO), 0);
            assert!(turn_until(&app, Duration::from_millis(500), || iconic(
                info
            )));
            click_at(&w, middle_of(&w, MSINFO), 0);
            assert!(turn_until(&app, Duration::from_secs(5), || !iconic(info)));
            if turn_until(&app, Duration::from_secs(3), || foreground() == info) {
                // Minimised without losing the front and clicked at once,
                // before the bar has heard of it: what Windows says now
                // decides, and it comes back.
                minimise(info);
                click_at(&w, middle_of(&w, MSINFO), 0);
                assert!(
                    turn_until(&app, Duration::from_secs(5), || !iconic(info)),
                    "a window minimised a moment before the click stayed down"
                );
            } else {
                kept.push(20);
            }
        } else {
            kept.push(20);
        }
    } else {
        kept.extend([19, 20]);
    }

    // 24, 25: Ctrl+click and each notch of the wheel bring the app's
    // windows forward in turn: the one after the window in front, or the
    // first. It is minimised first, to see it come.
    let (x, y) = on_screen(&w, middle_of(&w, CHARMAP));
    let wheel = |delta: i16| {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
        let l = ((y & 0xFFFF) << 16) | (x & 0xFFFF);
        // SAFETY: a message to this thread's window.
        unsafe {
            SendMessageW(
                w.hwnd().unwrap(),
                WM_MOUSEWHEEL,
                Some(WPARAM((delta as u16 as usize) << 16)),
                Some(LPARAM(l as isize)),
            )
        };
    };
    let in_turn = |row: u32, act: &dyn Fn(), kept: &mut Vec<u32>| {
        let now = foreground();
        let next = if maps.contains(&now) {
            maps.iter().copied().find(|&m| m != now).unwrap()
        } else {
            maps[0]
        };
        minimise(next);
        assert!(turn_until(&app, Duration::from_secs(5), || iconic(next)));
        act();
        assert!(
            turn_until(&app, Duration::from_secs(5), || !iconic(next)),
            "row {row}: the next window did not come"
        );
        if !turn_until(&app, Duration::from_secs(3), || foreground() == next) {
            kept.push(row);
        }
    };
    let at = middle_of(&w, CHARMAP);
    in_turn(24, &|| click_at(&w, at, MK_CONTROL), &mut kept);
    in_turn(24, &|| click_at(&w, at, MK_CONTROL), &mut kept);
    in_turn(25, &|| wheel(-120), &mut kept);
    in_turn(25, &|| wheel(120), &mut kept);
    kept.dedup();
    if !kept.is_empty() {
        eprintln!("rows {kept:?}: the bar did its part; Windows kept the foreground");
    }

    // 15: a file held over a running app's button brings its window
    // forward; let go there, nothing opens.
    for &m in &maps {
        minimise(m);
    }
    assert!(turn_until(&app, Duration::from_secs(5), || maps
        .iter()
        .all(|&m| iconic(m))));
    let note = scratch.join("note.txt");
    std::fs::write(&note, "VANTA").unwrap();
    let (entered, dropped) = hold_and_drop(&app, &w, &note, middle_of(&w, CHARMAP), 900);
    assert_eq!((entered, dropped), (DROPEFFECT_NONE.0, DROPEFFECT_NONE.0));
    assert!(
        maps.iter().any(|&m| !iconic(m)),
        "held, no window came forward"
    );
    assert_eq!(windows_of(CHARMAP).len(), 2, "something opened");

    // 16: over a pinned app that is not running, or the bar's empty part:
    // nothing.
    let empty = (4.0, w.size().1 / 2.0);
    assert_eq!(
        hold_and_drop(&app, &w, &note, empty, 900),
        (DROPEFFECT_NONE.0, DROPEFFECT_NONE.0)
    );

    // 14: a shortcut to a program dropped on the bar is pinned where it
    // fell; one already pinned is not pinned again.
    let link = scratch.join("DirectX Diagnostic Tool.lnk");
    shortcut(&link, DXDIAG);
    let first = app_of(&w, MSINFO).unwrap().frame;
    let before_first = (first.x + 2.0, first.y + first.h / 2.0);
    let (entered, dropped) = hold_and_drop(&app, &w, &link, before_first, 100);
    assert_eq!((entered, dropped), (DROPEFFECT_LINK.0, DROPEFFECT_LINK.0));
    assert!(turn_until(&app, Duration::from_secs(5), || app_of(
        &w, DXDIAG
    )
    .is_some()));
    assert_eq!(ids_of(&w)[..2], [DXDIAG.to_owned(), MSINFO.to_owned()]);
    assert_eq!(order::load(&pins_file).unwrap(), [DXDIAG, MSINFO]);
    hold_and_drop(&app, &w, &link, middle_of(&w, CHARMAP), 100);
    assert_eq!(order::load(&pins_file).unwrap(), [DXDIAG, MSINFO]);
    assert_eq!(ids_of(&w).iter().filter(|i| *i == DXDIAG).count(), 1);

    // 10: a button dragged along the bar: the others slide aside; let go,
    // the order stays, and is kept.
    let (from, past) = (middle_of(&w, DXDIAG), middle_of(&w, MSINFO));
    drag_to(&app, &w, from, (past.0 + 30.0, past.1));
    assert_eq!(ids_of(&w)[..2], [MSINFO.to_owned(), DXDIAG.to_owned()]);
    assert_eq!(order::load(&pins_file).unwrap(), [MSINFO, DXDIAG]);

    // 13: dragged up off the bar and let go: nothing changes.
    let from = middle_of(&w, DXDIAG);
    drag_to(&app, &w, from, (from.0 - 50.0, -80.0));
    assert_eq!(ids_of(&w)[..2], [MSINFO.to_owned(), DXDIAG.to_owned()]);
    assert_eq!(order::load(&pins_file).unwrap(), [MSINFO, DXDIAG]);

    // 12: a running app that is not pinned dragged among the pins goes
    // there and stays unpinned.
    let (from, to) = (middle_of(&w, CHARMAP), middle_of(&w, MSINFO));
    drag_to(&app, &w, from, (to.0 - 10.0, to.1));
    assert_eq!(ids_of(&w)[0], CHARMAP);
    assert!(bar_apps::order().contains(&(CHARMAP.to_owned(), false)));
    assert_eq!(order::load(&pins_file).unwrap(), [MSINFO, DXDIAG]);

    // 11, 12: started again, the pins keep their order and the app that is
    // not pinned comes after them.
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    w = on(&app);
    assert!(turn_until(&app, Duration::from_secs(5), || app_of(
        &w, CHARMAP
    )
    .is_some()));
    let ids = ids_of(&w);
    assert_eq!(ids[..2], [MSINFO.to_owned(), DXDIAG.to_owned()], "{ids:?}");
    assert!(ids.iter().position(|i| i == CHARMAP) > Some(1));

    // 5: the last window of a pinned app closes: its button stays.
    Opened::close(MSINFO);
    assert!(turn_until(&app, Duration::from_secs(10), || app_of(
        &w, MSINFO
    )
    .is_some_and(|s| s.windows == 0)));
    // 4: the last window of an app that is not pinned closes: it goes.
    Opened::close(CHARMAP);
    assert!(turn_until(&app, Duration::from_secs(10), || app_of(
        &w, CHARMAP
    )
    .is_none()));
    let _ = started.wait();

    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(opened);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
}

/// A shortcut to `program` at `link` showing the icon in `icon`: a look
/// Apps gives an app (`04` S1.4).
fn shortcut_with_look(link: &Path, program: &str, icon: &Path) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM is on this thread; the strings outlive the calls.
    unsafe {
        let made: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        made.SetPath(&HSTRING::from(program)).unwrap();
        made.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)
            .unwrap();
        made.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(link.as_os_str()), true)
            .unwrap();
    }
}

/// Every app on `w`'s bar shows an icon of its own, never Windows' blank
/// page, drawn pixel for pixel: the icon's square in the bar's window is
/// its pixels over what is under them (the bar, or the plate of the app in
/// front), within two levels a channel on average and twelve at most.
/// Returns each app's pixels.
fn icons_drawn(app: &App, w: &vanta_ui::Window, state: &str) -> Vec<(String, Vec<u8>)> {
    use vanta_shell::icons::{self, IconImage};
    assert!(
        turn_until(app, Duration::from_secs(10), || apps_of(w)
            .iter()
            .all(|s| s.icon)),
        "{state}: an icon did not come"
    );
    // Plates and marks settle.
    rest(app, 600);
    let shot = common::capture(w.hwnd().unwrap(), true).unwrap();
    let s = w.scale();
    let mut seen = Vec::new();
    for shown in apps_of(w) {
        let id = &shown.id;
        let (pixels, at) = vanta::home::bar_apps::icon_of(w, id)
            .unwrap_or_else(|| panic!("{state}: {id} shows no icon"));
        let image = IconImage {
            width: pixels.width,
            height: pixels.height,
            bgra: pixels.bgra.clone(),
        };
        assert!(
            !icons::is_blank_page(&image),
            "{state}: {id} shows Windows' blank page"
        );
        let (x, y) = ((at.x * s).round() as i32, (at.y * s).round() as i32);
        let side = pixels.width as i32;
        assert_eq!(
            ((at.w * s).round() as i32, (at.h * s).round() as i32),
            (side, pixels.height as i32),
            "{state}: {id}'s icon is not drawn at its pixel size"
        );
        // What is under it: beside it, on its end side, inside its plate.
        let ground = shot.at(x + side + 2, y + side / 2);
        let (mut total, mut most) = (0u64, 0u8);
        for j in 0..side {
            for i in 0..side {
                let p = &pixels.bgra[((j * side + i) * 4) as usize..][..4];
                let got = shot.at(x + i, y + j);
                for c in 0..3 {
                    let over = u16::from(p[c])
                        + (u16::from(ground[c]) * (255 - u16::from(p[3])) + 127) / 255;
                    let d = (over.min(255) as u8).abs_diff(got[c]);
                    total += u64::from(d);
                    most = most.max(d);
                }
            }
        }
        let mean = total as f64 / f64::from((side * side * 3) as u32);
        eprintln!("{state}: {id} at ({x}, {y}), {side} px: mean {mean:.2}, most {most}");
        assert!(
            mean <= 2.0 && most <= 12,
            "{state}: {id}'s icon is not drawn pixel for pixel: mean {mean:.2}, most {most}"
        );
        seen.push((id.clone(), pixels.bgra.clone()));
    }
    seen
}

/// `04` S1.4's done-when on the bar: in every state of its apps (pinned
/// and closed, open in front, open behind, several windows, minimised) each
/// shows an icon of its own, drawn pixel for pixel, never Windows' blank
/// page; and an app given a look (a shortcut whose icon is in VANTA's
/// `icons` folder) shows the look while it is open, where Windows' taskbar
/// shows the window's own icon.
#[test]
fn every_icon_on_the_bar_is_its_app_s_own_and_a_look_stays_while_it_is_open() {
    use vanta_shell::{icons, order};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    for id in [CHARMAP, MSINFO, DXDIAG] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    // Character Map's look: VANTA's own icon, in `<local>\icons`.
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let _ = std::fs::remove_dir_all(dir.join("local"));
    let made = dir.join("local").join("icons");
    std::fs::create_dir_all(&made).unwrap();
    std::fs::create_dir_all(dir.join("pins")).unwrap();
    let look = made.join("charmap-look.ico");
    std::fs::write(&look, include_bytes!("../../../assets/icon.ico")).unwrap();
    // The thread's apartment, which the app's UI keeps.
    // SAFETY: set-up of this test's own thread.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    };
    shortcut_with_look(&dir.join("pins").join("Character Map.lnk"), CHARMAP, &look);
    let pins_file = dir.join("bar-pins.json");
    order::save(&pins_file, &[MSINFO.to_owned()]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    let w = primary_bar();
    assert!(turn_until(&app, Duration::from_secs(5), || app_of(
        &w, MSINFO
    )
    .is_some()));
    let px = (24.0 * w.scale()).round() as u32;
    let look_pixels = icons::load_icon_at(&look.to_string_lossy(), 0, px)
        .unwrap()
        .bgra;
    let own = icons::load_icon(CHARMAP, px, false).unwrap().bgra;
    assert_ne!(
        look_pixels, own,
        "the look must differ from Character Map's own icon"
    );

    // Pinned and closed.
    icons_drawn(&app, &w, "pinned and closed");
    // Open in front, with its look.
    let mut started = Command::new(CHARMAP).spawn().unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(10), || app_of(&w, CHARMAP)
            .is_some_and(|s| s.windows == 1 && s.front)),
        "Character Map did not come in front"
    );
    let seen = icons_drawn(&app, &w, "open in front");
    let charmap = |seen: &[(String, Vec<u8>)]| {
        seen.iter()
            .find(|(id, _)| id == CHARMAP)
            .map(|(_, p)| p.clone())
    };
    assert_eq!(
        charmap(&seen).as_ref(),
        Some(&look_pixels),
        "open: its look"
    );
    // A pinned app open behind it, then several windows of it.
    let mut info = Command::new(MSINFO).spawn().unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(30), || app_of(&w, MSINFO)
            .is_some_and(|s| s.windows == 1)),
        "System Information did not start"
    );
    let mut more = Command::new(CHARMAP).spawn().unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(10), || app_of(&w, CHARMAP)
            .is_some_and(|s| s.windows == 2)),
        "a second Character Map did not come"
    );
    let seen = icons_drawn(&app, &w, "several windows");
    assert_eq!(
        charmap(&seen).as_ref(),
        Some(&look_pixels),
        "several: its look"
    );
    // Minimised: none in front.
    for hwnd in windows_of(CHARMAP) {
        minimise(hwnd);
    }
    assert!(
        turn_until(&app, Duration::from_secs(10), || windows_of(CHARMAP)
            .iter()
            .all(|h| iconic(*h))),
        "Character Map did not minimise"
    );
    let seen = icons_drawn(&app, &w, "minimised");
    assert_eq!(
        charmap(&seen).as_ref(),
        Some(&look_pixels),
        "minimised: its look"
    );
    // The look taken back, then put on again, while the bar is on: the bar
    // reads the icons again.
    let link = dir.join("pins").join("Character Map.lnk");
    std::fs::remove_file(&link).unwrap();
    vanta::home::bar_apps::read_again();
    let shows = |want: &[u8]| {
        turn_until(&app, Duration::from_secs(10), || {
            vanta::home::bar_apps::icon_of(&w, CHARMAP).is_some_and(|(p, _)| p.bgra == want)
        })
    };
    assert!(shows(&own), "taken back: its own icon");
    shortcut_with_look(&link, CHARMAP, &look);
    vanta::home::bar_apps::read_again();
    assert!(shows(&look_pixels), "put on again: its look");

    Opened::close(CHARMAP);
    Opened::close(MSINFO);
    assert!(turn_until(&app, Duration::from_secs(10), || app_of(
        &w, CHARMAP
    )
    .is_none()));
    let _ = started.wait();
    let _ = more.wait();
    let _ = info.wait();
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(opened);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let _ = std::fs::remove_dir_all(dir.join("local"));
}

/// Pictures of the bar's apps for S1.3's quality gate (02 §12): Windows'
/// taskbar with the same apps open, then the bar in English and Arabic,
/// and in English a button hovered, pressed and dragged. Run with
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_apps_shots --
/// --ignored`.
#[test]
#[ignore = "takes the taskbar, opens apps and writes pictures; run by hand"]
fn bar_apps_shots() {
    use vanta_shell::order;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, SetCursorPos, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let states = std::env::var_os("VANTA_ATTEMPT").is_none();
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let shell = shell().expect("a Windows taskbar");
    for id in [CHARMAP, MSINFO, DXDIAG] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let pins_file = dir.join("bar-pins.json");
    order::save(&pins_file, &[DXDIAG.to_owned(), MSINFO.to_owned()]).unwrap();
    let bottom = rect_of(shell);
    let strip = RECT {
        top: bottom.top - 2 * (bottom.bottom - bottom.top),
        ..bottom
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    // The apps open first, so Windows' taskbar shows them too.
    let mut started = vec![Command::new(MSINFO).spawn().unwrap()];
    for _ in 0..2 {
        started.push(Command::new(CHARMAP).spawn().unwrap());
    }
    assert!(
        wait_for(Duration::from_secs(30), || listed(MSINFO).len() == 1
            && listed(CHARMAP).len() == 2)
        .is_some(),
        "the apps did not open"
    );
    std::thread::sleep(Duration::from_millis(1500));
    write_screen(strip, &out, &format!("windows-{mode}"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for lang in ["en", "ar"] {
        speak(lang);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            !vanta::home::bar_apps::loading()
                && app_of(&w, CHARMAP).is_some_and(|s| s.windows == 2)
                && app_of(&w, MSINFO).is_some_and(|s| s.windows == 1)
        }));
        // Every app has its icon.
        assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
            .iter()
            .all(|s| s.icon)));
        // Its two windows would show over it after a plain click.
        if !app_of(&w, CHARMAP).is_some_and(|s| s.front) {
            click_at(&w, middle_of(&w, CHARMAP), MK_CONTROL);
        }
        assert!(turn_until(&app, Duration::from_secs(5), || app_of(
            &w, CHARMAP
        )
        .is_some_and(|s| s.front)));
        rest(&app, 600);
        write_screen(strip, &out, &format!("bar-{mode}-{lang}"));
        if lang == "en" && states {
            // Hover ends when Windows says the pointer left: the pointer
            // itself goes over the button for it, and back after.
            let at = middle_of(&w, MSINFO);
            let mut was = windows::Win32::Foundation::POINT::default();
            let (x, y) = on_screen(&w, at);
            // SAFETY: plain calls on the pointer, put back below.
            unsafe {
                GetCursorPos(&mut was).unwrap();
                SetCursorPos(x, y).unwrap();
            }
            mouse(&w, WM_MOUSEMOVE, 0, at);
            rest(&app, 500);
            write_screen(strip, &out, &format!("hover-{mode}-en"));
            mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, at);
            rest(&app, 300);
            write_screen(strip, &out, &format!("press-{mode}-en"));
            mouse(&w, WM_LBUTTONUP, 0, at);
            // SAFETY: as above.
            unsafe { SetCursorPos(was.x, was.y).unwrap() };
            rest(&app, 500);
            let from = middle_of(&w, DXDIAG);
            mouse(&w, WM_MOUSEMOVE, 0, from);
            mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, from);
            let along = |t: f32| (from.0 + 52.0 * t, from.1 - 6.0 * t);
            for step in 1..=10 {
                mouse(&w, WM_MOUSEMOVE, MK_LBUTTON, along(step as f32 / 10.0));
                app.turn(Duration::from_millis(16)).unwrap();
            }
            rest(&app, 500);
            write_screen(strip, &out, &format!("drag-{mode}-en"));
            for step in (0..10).rev() {
                mouse(&w, WM_MOUSEMOVE, MK_LBUTTON, along(step as f32 / 10.0));
                app.turn(Duration::from_millis(16)).unwrap();
            }
            mouse(&w, WM_LBUTTONUP, 0, from);
            rest(&app, 500);
            assert_eq!(order::load(&pins_file).unwrap(), [DXDIAG, MSINFO]);
        }
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    for id in [CHARMAP, MSINFO] {
        Opened::close(id);
    }
    assert!(
        wait_for(Duration::from_secs(10), || listed(CHARMAP).is_empty()
            && listed(MSINFO).is_empty())
        .is_some()
    );
    for mut child in started {
        let _ = child.wait();
    }
    drop(opened);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
}

/// Pictures of the bar's icons for S1.4's quality gate (02 §12): the apps
/// of Windows 11's own taskbar in the reference picture (File Explorer,
/// Microsoft Edge and Microsoft Store pinned; System Information and
/// Character Map open, the latter in front), as Windows' taskbar here and
/// as the bar shows them, in English and Arabic. Run with
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_icon_shots --
/// --ignored`.
#[test]
#[ignore = "takes the taskbar, opens apps and writes pictures; run by hand"]
fn bar_icon_shots() {
    use vanta_shell::order;
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let shell = shell().expect("a Windows taskbar");
    for id in [CHARMAP, MSINFO] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let pins_file = dir.join("bar-pins.json");
    // The thread's apartment, which the app's UI keeps: the shell is asked
    // which apps there are.
    // SAFETY: set-up of this test's own thread.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    };
    let explorer = format!(r"{}\explorer.exe", std::env::var("WINDIR").unwrap()).to_lowercase();
    let pins: Vec<String> = [
        explorer,
        r"shell:AppsFolder\Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App".to_owned(),
        r"shell:AppsFolder\Microsoft.WindowsStore_8wekyb3d8bbwe!App".to_owned(),
    ]
    .into_iter()
    .filter(|id| !id.starts_with("shell:") || vanta_shell::pins::app_exists(id))
    .collect();
    order::save(&pins_file, &pins).unwrap();
    let bottom = rect_of(shell);
    let strip = RECT {
        top: bottom.top - 2 * (bottom.bottom - bottom.top),
        ..bottom
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    let mut started = vec![Command::new(MSINFO).spawn().unwrap()];
    started.push(Command::new(CHARMAP).spawn().unwrap());
    assert!(
        wait_for(Duration::from_secs(30), || listed(MSINFO).len() == 1
            && listed(CHARMAP).len() == 1)
        .is_some(),
        "the apps did not open"
    );
    std::thread::sleep(Duration::from_millis(1500));
    write_screen(strip, &out, &format!("windows-{mode}"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for lang in ["en", "ar"] {
        speak(lang);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            !vanta::home::bar_apps::loading()
                && app_of(&w, CHARMAP).is_some_and(|s| s.windows == 1)
                && app_of(&w, MSINFO).is_some_and(|s| s.windows == 1)
                && pins.iter().all(|p| app_of(&w, p).is_some())
        }));
        if !app_of(&w, CHARMAP).is_some_and(|s| s.front) {
            click_at(&w, middle_of(&w, CHARMAP), 0);
        }
        assert!(turn_until(&app, Duration::from_secs(5), || app_of(
            &w, CHARMAP
        )
        .is_some_and(|s| s.front)));
        icons_drawn(&app, &w, &format!("{mode} {lang}"));
        write_screen(strip, &out, &format!("bar-{mode}-{lang}"));
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    for id in [CHARMAP, MSINFO] {
        Opened::close(id);
    }
    assert!(
        wait_for(Duration::from_secs(10), || listed(CHARMAP).is_empty()
            && listed(MSINFO).is_empty())
        .is_some()
    );
    for mut child in started {
        let _ = child.wait();
    }
    drop(opened);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
}

// ------------------------------------------- an app's windows over it (S1.5)

/// The test's window program (`examples/window.rs`), as the workspace
/// builds it.
fn window_program() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let built = exe
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("examples")
        .join("window.exe");
    assert!(
        built.exists(),
        "{} is not built: cargo build -p vanta --example window",
        built.display()
    );
    built
}

/// Fills for the test's windows, so their pictures tell them apart.
const FILLS: [&str; 5] = ["2F6FDE", "D8452B", "2E9D5B", "C99A1C", "7A4FC9"];

/// Apps of the test's own: copies of the window program, each under its
/// name, with their windows; ended when dropped.
struct Windowed {
    children: Vec<Child>,
    ids: Vec<String>,
}

impl Windowed {
    /// `apps`: each one's name and the fill of its one window, which is as
    /// `how` says (the window program's third argument).
    fn open_as(apps: &[(&str, &str)], how: &str) -> Self {
        let mut all = Self {
            children: Vec::new(),
            ids: Vec::new(),
        };
        for &(name, fill) in apps {
            let (exe, id) = Self::program(name);
            let child = Command::new(&exe).args([name, fill, how]).spawn().unwrap();
            all.children.push(child);
            all.ids.push(id);
        }
        all
    }

    /// The window program as `<name>.exe`, and its app's id.
    fn program(name: &str) -> (PathBuf, String) {
        let program = window_program();
        let dir = scratch("bar-previews");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(format!("{name}.exe"));
        assert!(
            listed_program(&exe).is_empty(),
            "{} runs: end it first",
            exe.display()
        );
        // An antivirus may still have the last test's in its hands.
        let at = Instant::now();
        while let Err(e) = std::fs::copy(&program, &exe) {
            assert!(at.elapsed() < Duration::from_secs(10), "{e}");
            std::thread::sleep(Duration::from_millis(100));
        }
        let id = vanta_shell::tracker::normalize_id(&exe.to_string_lossy());
        (exe, id)
    }

    /// `apps`: each one's name and how many windows it opens.
    fn open(apps: &[(&str, usize)]) -> Self {
        let mut children = Vec::new();
        let mut ids = Vec::new();
        for (i, &(name, windows)) in apps.iter().enumerate() {
            let (exe, id) = Self::program(name);
            ids.push(id);
            for n in 0..windows {
                let fill = FILLS[(i + n) % FILLS.len()];
                let child = Command::new(&exe)
                    .arg(format!("{name} {}", n + 1))
                    .arg(fill)
                    .spawn()
                    .unwrap();
                children.push(child);
            }
        }
        Self { children, ids }
    }
}

impl Drop for Windowed {
    fn drop(&mut self) {
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// The windows of the program at `exe` as Windows lists them now.
fn listed_program(exe: &Path) -> Vec<isize> {
    listed(&vanta_shell::tracker::normalize_id(&exe.to_string_lossy()))
}

/// The pointer, put back where it was when dropped.
struct Pointer(windows::Win32::Foundation::POINT);

impl Pointer {
    fn keep() -> Self {
        let mut p = windows::Win32::Foundation::POINT::default();
        // SAFETY: a plain query.
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.unwrap();
        Self(p)
    }

    /// To `at`, DIPs in `w`.
    fn to(&self, w: &vanta_ui::Window, at: (f32, f32)) {
        let (x, y) = on_screen(w, at);
        Self::screen(x, y);
    }

    /// To the work area's middle, away from the bar.
    fn away(&self) {
        let r = work_area();
        Self::screen((r.left + r.right) / 2, (r.top + r.bottom) / 3);
    }

    fn screen(x: i32, y: i32) {
        // SAFETY: a plain call.
        unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y) }.unwrap();
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        Self::screen(self.0.x, self.0.y);
    }
}

/// Turns the app until `done`, for `limit` at most: how long it took.
fn turn_for(app: &App, limit: Duration, mut done: impl FnMut() -> bool) -> Option<Duration> {
    let at = Instant::now();
    while at.elapsed() < limit {
        if done() {
            return Some(at.elapsed());
        }
        app.turn(Duration::from_millis(2)).unwrap();
    }
    done().then(|| at.elapsed())
}

/// Whether a window of an app shows where it is (a card rested on).
fn peeking() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    // SAFETY: plain queries.
    unsafe { FindWindowW(w!("VantaWindowPeek"), None) }
        .is_ok_and(|h| unsafe { IsWindowVisible(h) }.as_bool())
}

/// A click at `at` (DIPs in the bar's window) on the previews' plate, as
/// Windows sends it to the window that takes its pointer.
fn click_plate(w: &vanta_ui::Window, popup: &vanta_ui::popup::PopupWindow, at: (f32, f32)) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let hwnd = popup.hwnd().unwrap();
    let r = rect_of(hwnd);
    let (x, y) = on_screen(w, at);
    let (x, y) = (x - r.left, y - r.top);
    let l = ((y & 0xFFFF) << 16) | (x & 0xFFFF);
    for (msg, keys) in [
        (WM_MOUSEMOVE, 0),
        (WM_LBUTTONDOWN, MK_LBUTTON),
        (WM_LBUTTONUP, 0),
    ] {
        // SAFETY: a message to this thread's window.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(LPARAM(l as isize))) };
    }
}

fn middle(r: vanta_ui::layout::Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// The bar on, with no pins, the test's apps on it with their windows.
fn bar_with(app: &std::rc::Rc<App>, apps: &Windowed, windows: &[usize]) -> vanta_ui::Window {
    app.set_bar(true).unwrap();
    assert!(turn_until(app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    let w = primary_bar();
    for (id, &n) in apps.ids.iter().zip(windows) {
        assert!(
            turn_until(app, Duration::from_secs(20), || app_of(&w, id)
                .is_some_and(|s| s.windows == n && s.icon)),
            "{id} did not come with {n} windows"
        );
    }
    w
}

/// `04` S1.5 and `_dev/research/taskbar-parity.md` rows 21 and 28: an
/// app's windows show over its button 350 ms after the pointer rests
/// there, centred, their foot 13 DIP over the bar; the plate goes to the
/// next app at once and keeps its cards' count; it stays on the way up to
/// it, shows a window resting on its card, and goes 400 ms after the
/// pointer left. A click on an app with several windows shows them and
/// changes none; a card's close button closes its window, a card brings
/// its window forward; more windows than fit are paged.
#[test]
fn an_app_s_windows_show_over_its_button_and_follow_the_pointer() {
    use vanta::home::bar_menu::ABOVE_BAR;
    use vanta::home::bar_previews::{DELAY, LEAVE};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let counts = [1, 2, 3, 7];
    let apps = Windowed::open(&[
        ("Preview A", 1),
        ("Preview B", 2),
        ("Preview C", 3),
        ("Preview D", 7),
    ]);
    let (b, c, d) = (&apps.ids[1], &apps.ids[2], &apps.ids[3]);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let w = bar_with(&app, &apps, &counts);
    let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
    rest(&app, 300);
    assert!(previews.showing().is_none());
    let showing = |id: &str| previews.showing().is_some_and(|(i, _)| i == id);
    let centred = |id: &str| {
        let (plate, _) = previews.frames().unwrap();
        let button = app_of(&w, id).unwrap().frame;
        let off = plate.x + plate.w / 2.0 - (button.x + button.w / 2.0);
        assert!(off.abs() <= 1.0, "{off} DIP off its button's middle");
        let foot = plate.y + plate.h;
        assert!((foot + ABOVE_BAR).abs() <= 0.5, "its foot at {foot}");
    };

    // 28: resting on an app shows its windows after 350 ms.
    pointer.to(&w, middle_of(&w, b));
    let took = turn_for(&app, Duration::from_secs(2), || showing(b)).expect("B did not show");
    assert!(
        took + Duration::from_millis(20) >= DELAY && took < DELAY + Duration::from_millis(150),
        "shown after {took:?}"
    );
    assert_eq!(previews.showing().unwrap().1, windows_of(b));
    rest(&app, 700);
    centred(b);
    assert_eq!(previews.frames().unwrap().1.len(), 2);
    let pictures = previews.pictures();
    assert_eq!(pictures.len(), 2, "{pictures:?}");
    assert!(pictures.iter().all(|&(_, a)| a == 255), "{pictures:?}");

    // To another app: the one plate goes there at once.
    pointer.to(&w, middle_of(&w, c));
    let took = turn_for(&app, Duration::from_secs(1), || showing(c)).expect("C did not show");
    assert!(took < Duration::from_millis(100), "went after {took:?}");
    rest(&app, 700);
    centred(c);
    let (_, cards) = previews.frames().unwrap();
    assert_eq!(cards.len(), 3);
    assert_eq!(previews.pictures().len(), 3);

    // Up to a card: it stays on the way, and resting there shows its
    // window where it is.
    let (from, to) = (middle_of(&w, c), middle(cards[1]));
    for step in 1..=10 {
        let t = step as f32 / 10.0;
        pointer.to(
            &w,
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
        );
        rest(&app, 30);
    }
    rest(&app, 700);
    assert!(showing(c), "it went on the way up");
    assert!(peeking(), "resting on a card showed no window");

    // Left: it goes after 400 ms.
    pointer.away();
    let took = turn_for(&app, Duration::from_secs(3), || {
        previews.showing().is_none()
    })
    .expect("stayed");
    assert!(
        took + Duration::from_millis(20) >= LEAVE && took < LEAVE + Duration::from_millis(300),
        "went after {took:?}"
    );
    rest(&app, 500);
    assert!(!peeking());
    assert!(previews.pictures().is_empty());

    // 21: a click on an app with several windows shows them at once and
    // changes none.
    let before: Vec<bool> = windows_of(c).iter().map(|&h| iconic(h)).collect();
    let front = foreground();
    pointer.to(&w, middle_of(&w, c));
    click_at(&w, middle_of(&w, c), 0);
    let took = turn_for(&app, Duration::from_secs(1), || showing(c)).expect("no click showed C");
    assert!(took < Duration::from_millis(100), "shown after {took:?}");
    let after: Vec<bool> = windows_of(c).iter().map(|&h| iconic(h)).collect();
    assert_eq!(after, before);
    assert_eq!(foreground(), front);

    // A card's close button closes its window; the plate keeps the rest.
    rest(&app, 700);
    let popup = previews.popup().expect("its window");
    let (_, cards) = previews.frames().unwrap();
    let first = previews.showing().unwrap().1[0];
    let card = cards[0];
    // The close button: 32 DIP, 2 DIP in from the card's top end.
    let close = (card.x + card.w - 2.0 - 16.0, card.y + 2.0 + 16.0);
    pointer.to(&w, close);
    rest(&app, 200);
    click_plate(&w, &popup, close);
    assert!(
        turn_until(&app, Duration::from_secs(10), || !windows_of(c)
            .contains(&first)),
        "the close button closed no window"
    );
    rest(&app, 700);
    assert!(
        showing(c),
        "the plate went with a card: {first:x} closed, in front was {front:x} and is {:x}",
        foreground()
    );
    assert_eq!(previews.frames().unwrap().1.len(), 2);

    // Paged: seven windows show five at a time; the next page the rest.
    pointer.to(&w, middle_of(&w, d));
    assert!(turn_for(&app, Duration::from_secs(1), || showing(d)).is_some());
    rest(&app, 700);
    centred(d);
    assert_eq!(previews.showing().unwrap().1.len(), 5);
    let (_, next) = previews.page_buttons().expect("page buttons");
    pointer.to(&w, middle(next));
    rest(&app, 200);
    click_plate(&w, &popup, middle(next));
    assert!(turn_until(&app, Duration::from_secs(2), || previews
        .showing()
        .is_some_and(|(_, s)| s.len() == 2)));
    rest(&app, 700);
    assert_eq!(previews.pictures().len(), 2);

    // A card brings its window forward, and the plate goes.
    let (_, cards) = previews.frames().unwrap();
    let chosen = previews.showing().unwrap().1[0];
    minimise(chosen);
    assert!(turn_until(&app, Duration::from_secs(5), || iconic(chosen)));
    pointer.to(&w, middle(cards[0]));
    rest(&app, 100);
    click_plate(&w, &popup, middle(cards[0]));
    assert!(
        turn_until(&app, Duration::from_secs(5), || !iconic(chosen)),
        "the card did not bring its window"
    );
    assert!(turn_until(&app, Duration::from_secs(2), || previews
        .showing()
        .is_none()));

    // The menu, asked for before the previews came (0.2.0 showed them over
    // it): they stay away, from the next app too, while it is open.
    let menu = || vanta::home::bar_menu::current().filter(|m| m.is_open());
    pointer.away();
    rest(&app, 500);
    pointer.to(&w, middle_of(&w, b));
    rest(&app, 60);
    assert!(previews.showing().is_none());
    context_at(&w, middle_of(&w, b));
    assert!(turn_until(&app, Duration::from_secs(2), || menu().is_some()));
    for next in [b, c] {
        pointer.to(&w, middle_of(&w, next));
        rest(&app, 800);
        assert!(menu().is_some(), "the menu went");
        assert!(previews.showing().is_none(), "over the menu");
    }
    menu().unwrap().close().unwrap();
    assert!(turn_until(&app, Duration::from_secs(2), || menu().is_none()));
    pointer.to(&w, middle_of(&w, b));
    assert!(turn_for(&app, Duration::from_secs(2), || showing(b)).is_some());

    pointer.away();
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(apps);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// A right-click at `at` (DIPs in `w`), as Windows sends it after the
/// button comes up.
fn context_at(w: &vanta_ui::Window, at: (f32, f32)) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CONTEXTMENU};
    let (x, y) = on_screen(w, at);
    let l = ((y & 0xFFFF) << 16) | (x & 0xFFFF);
    let hwnd = w.hwnd().unwrap();
    // SAFETY: a message to this thread's window.
    unsafe {
        SendMessageW(
            hwnd,
            WM_CONTEXTMENU,
            Some(WPARAM(hwnd.0 as usize)),
            Some(LPARAM(l as isize)),
        )
    };
}

/// A key pressed and let go in the bars' menu.
fn menu_key(menu: &vanta::home::bar_menu::AppMenu, vk: u16) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let hwnd = menu.window().hwnd().unwrap();
    for msg in [WM_KEYDOWN, WM_KEYUP] {
        // SAFETY: a message to this thread's window.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(usize::from(vk))), Some(LPARAM(0))) };
    }
}

/// `04` S1.5 and `_dev/research/taskbar-parity.md` rows 7–9, 26 and 27: a
/// right-click on an app opens its menu over its button, in its middle,
/// its foot 13 DIP over the bar, the keys on its first item: the app's
/// name, Pin to taskbar or Unpin from taskbar, Properties, End task, and
/// Close window or Close all windows. Escape closes it; its items pin and
/// unpin the app and close its windows.
#[test]
fn an_app_s_menu_opens_over_its_button() {
    use vanta::home::bar_menu::{self, ABOVE_BAR};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_ESCAPE, VK_RETURN};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let apps = Windowed::open(&[("Menu A", 2), ("Menu B", 1)]);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let w = bar_with(&app, &apps, &[2, 1]);
    let (a, b) = (apps.ids[0].clone(), apps.ids[1].clone());
    let open = |id: &str| {
        context_at(&w, middle_of(&w, id));
        assert!(
            turn_until(&app, Duration::from_secs(2), || bar_menu::current()
                .is_some_and(|m| m.is_open())),
            "no menu for {id}"
        );
        rest(&app, 400);
        bar_menu::current().unwrap()
    };
    let labels = |m: &bar_menu::AppMenu| {
        let menu = m.menu().unwrap();
        (0..menu.len())
            .map(|i| menu.label(i).to_owned())
            .collect::<Vec<_>>()
    };
    let closed = |m: &bar_menu::AppMenu| turn_until(&app, Duration::from_secs(2), || !m.is_open());

    // 26: over the button, in its middle, its foot 13 DIP over the bar.
    let m = open(&a);
    let items = labels(&m);
    assert!(items.len() >= 5, "{items:?}");
    assert_eq!(
        items[items.len() - 4..],
        [
            "Pin to taskbar",
            "Properties",
            "End task",
            "Close all windows"
        ],
        "{items:?}"
    );
    let menu = m.menu().unwrap();
    assert_eq!(
        menu.current(),
        Some(0),
        "the keys are not on its first item"
    );
    let popup = menu.popup().window().expect("its window");
    let r = rect_of(popup.hwnd().unwrap());
    let bar = rect_of(w.hwnd().unwrap());
    let (x, _) = on_screen(&w, middle_of(&w, &a));
    let middle = (r.left + r.right) / 2;
    assert!(
        (middle - x).abs() <= 1,
        "its middle at {middle}, the button's {x}"
    );
    let foot = bar.top - (ABOVE_BAR * w.scale()).round() as i32;
    assert!(
        (r.bottom - foot).abs() <= 1,
        "its foot at {}, not {foot}",
        r.bottom
    );
    // Escape closes it.
    menu_key(&m, VK_ESCAPE.0);
    assert!(closed(&m), "Escape left it open");

    // 7, 8: Pin to taskbar pins the app; its menu then unpins it.
    let m = open(&a);
    menu_key(&m, VK_END.0);
    for _ in 0..3 {
        menu_key(&m, 0x26); // up: Pin to taskbar
    }
    menu_key(&m, VK_RETURN.0);
    assert!(closed(&m));
    assert!(
        turn_until(&app, Duration::from_secs(2), || {
            vanta::home::bar_apps::order().contains(&(a.clone(), true))
        }),
        "Pin to taskbar did not pin it"
    );
    let m = open(&a);
    let items = labels(&m);
    assert_eq!(items[items.len() - 4], "Unpin from taskbar", "{items:?}");
    menu_key(&m, VK_END.0);
    for _ in 0..3 {
        menu_key(&m, 0x26);
    }
    menu_key(&m, VK_RETURN.0);
    assert!(closed(&m));
    assert!(
        turn_until(&app, Duration::from_secs(2), || {
            vanta::home::bar_apps::order().contains(&(a.clone(), false))
        }),
        "Unpin from taskbar did not unpin it"
    );
    // Still running: its button stays.
    rest(&app, 300);
    assert!(app_of(&w, &a).is_some());

    // 27: one window: Close window closes it.
    let m = open(&b);
    let items = labels(&m);
    assert_eq!(
        items.last().map(String::as_str),
        Some("Close window"),
        "{items:?}"
    );
    menu_key(&m, VK_END.0);
    menu_key(&m, VK_RETURN.0);
    assert!(closed(&m));
    assert!(
        turn_until(&app, Duration::from_secs(10), || windows_of(&b).is_empty()),
        "Close window closed nothing"
    );

    // 27: several: Close all windows closes them all.
    let m = open(&a);
    menu_key(&m, VK_DOWN.0);
    menu_key(&m, VK_END.0);
    menu_key(&m, VK_RETURN.0);
    assert!(closed(&m));
    assert!(
        turn_until(&app, Duration::from_secs(10), || windows_of(&a).is_empty()),
        "Close all windows left some"
    );

    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(apps);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// End task in an app's menu ends the app at once: one that answers, and one
/// that does not, for which Windows shows a window of its own in its place.
/// The app beside it goes on. File Explorer's menu has no End task: its
/// program is the desktop.
#[test]
fn end_task_ends_an_app_that_does_not_answer() {
    use vanta::home::bar_menu;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_END, VK_RETURN, VK_UP};
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, PostMessageW, WM_APP};
    speak("en");
    let apps = [
        ("Ends answering", "2F6FDE"),
        ("Ends hanging", "D8452B"),
        ("Ends beside", "3FA34D"),
    ];
    with_the_bar(&apps, |app, apps| {
        let bar = primary_bar();
        let hung = windows_of(&apps.ids[1])[0];
        // SAFETY: the test window's own message.
        unsafe { PostMessageW(Some(HWND(hung as *mut _)), WM_APP + 2, WPARAM(0), LPARAM(0)) }
            .unwrap();
        // Windows puts its own window in its place after five seconds, once
        // it is asked for something.
        rest(app, 7000);
        for id in &apps.ids[..2] {
            context_at(&bar, middle_of(&bar, id));
            assert!(
                turn_until(app, Duration::from_secs(2), || bar_menu::current()
                    .is_some_and(|m| m.is_open())),
                "no menu for {id}"
            );
            rest(app, 400);
            let m = bar_menu::current().unwrap();
            let menu = m.menu().unwrap();
            assert_eq!(menu.label(menu.len() - 2), "End task");
            for key in [VK_END, VK_UP, VK_RETURN] {
                menu_key(&m, key.0);
            }
            assert!(
                turn_until(app, Duration::from_secs(5), || listed(id).is_empty()
                    && !vanta_shell::tracker::is_running(id)),
                "{id} still runs"
            );
            rest(app, 300);
        }
        let beside = &apps.ids[2];
        assert!(vanta_shell::tracker::is_running(beside));
        assert_eq!(windows_of(beside).len(), 1);
        // SAFETY: a plain query.
        let desktop = unsafe { GetShellWindow() }.0 as isize;
        assert!(!vanta_shell::ending::can_end(&[desktop]));
        Vec::new()
    });
}

/// While a screen reader listens, a window that goes lets Windows tell VANTA
/// of other apps' windows before it is gone: the bar holds nothing of its own
/// then. Turned off, given back and at VANTA's end, each with an app's menu
/// open over it.
#[test]
fn windows_may_tell_of_other_windows_while_the_bar_goes() {
    use std::cell::Cell;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::rc::Rc;
    use vanta::home::{bar_hide, bar_menu};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let apps = Windowed::open(&[("Leave A", 1)]);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    // What the bar does when Windows tells it that another window came in
    // front, or that a screen changed.
    let (told, held) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    vanta_ui::access::meanwhile(Some({
        let (told, held) = (Rc::clone(&told), Rc::clone(&held));
        Rc::new(move || {
            told.set(told.get() + 1);
            let read = catch_unwind(AssertUnwindSafe(|| {
                let _ = bar::windows();
                bar_hide::check_front();
                bar::forget_screens();
            }));
            held.set(held.get() + usize::from(read.is_err()));
        })
    }));
    let with_a_menu = || {
        let w = bar_with(&app, &apps, &[1]);
        context_at(&w, middle_of(&w, &apps.ids[0]));
        assert!(
            turn_until(&app, Duration::from_secs(2), || bar_menu::current()
                .is_some_and(|m| m.is_open())),
            "no menu"
        );
        rest(&app, 300);
        told.set(0);
    };
    let gone = |how: &str| {
        assert!(told.get() > 0, "{how}: no window went");
        assert_eq!(held.get(), 0, "{how}: the bar's state was held");
    };

    with_a_menu();
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || {
        !bar::holds_ui()
    }));
    gone("turned off");

    with_a_menu();
    bar::given_back();
    assert!(turn_until(&app, Duration::from_secs(10), || {
        !bar::holds_ui()
    }));
    gone("given back");

    with_a_menu();
    app.quit();
    app.end();
    gone("ended");
    vanta_ui::access::meanwhile(None);
    drop(apps);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// Pins of programs that are nowhere, to fill the bar with.
fn crowd(count: usize) -> Vec<String> {
    (0..count)
        .map(|n| format!(r"c:\nowhere\crowd {n:02}.exe"))
        .collect()
}

/// `_dev/research/taskbar-parity.md` rows 55 to 58: more apps than the bar
/// has room for go behind a button at the row's end, over nothing else on
/// the bar; it lists them, a click there brings one forward, which from
/// then on has the row's last place, a right-click opens its menu, a second
/// click on the button closes the list; and with room for all again the
/// button goes.
#[test]
fn apps_without_room_go_behind_a_button() {
    use vanta::home::{bar_apps, bar_menu, bar_system};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_RIGHT};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CONTEXTMENU};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    let on = |app: &std::rc::Rc<App>, pins: usize| {
        vanta_shell::order::save(&pins_file, &crowd(pins)).unwrap();
        app.set_bar(true).unwrap();
        assert!(turn_until(app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        turn_until(app, Duration::from_secs(3), tray_known);
        rest(app, 700);
        primary_bar()
    };
    let off = |app: &std::rc::Rc<App>| {
        app.set_bar(false).unwrap();
        assert!(turn_until(app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    };
    // What the bar shows is the apps in order but the one last used, side
    // by side, and touches nothing beside them.
    let whole = |w: &vanta_ui::Window, state: &str| {
        let mut order: Vec<String> = bar_apps::order().into_iter().map(|e| e.0).collect();
        let (hidden, more) = bar_apps::behind(w).unzip();
        let mut ids = ids_of(w);
        if let Some(used) = bar_apps::last_used(w) {
            assert_eq!(ids.pop(), Some(used.clone()), "{state}");
            order.retain(|id| *id != used);
        }
        ids.extend(hidden.unwrap_or_default());
        assert_eq!(ids, order, "{state}");
        let mut frames: Vec<vanta_ui::layout::Rect> = apps_of(w).iter().map(|s| s.frame).collect();
        frames.extend(more);
        frames.extend(bar_system::shown(w).iter().map(|s| s.frame));
        frames.retain(|r| r.w > 0.0);
        frames.sort_by(|a, b| a.x.total_cmp(&b.x));
        for two in frames.windows(2) {
            assert!(
                two[0].x + two[0].w <= two[1].x + 0.01,
                "{state}: {two:?} lie over each other"
            );
        }
        let last = frames.last().unwrap();
        assert!(frames[0].x >= -0.01 && last.x + last.w <= w.size().0 + 0.01);
    };
    for lang in ["en", "ar"] {
        speak(lang);
        App::start(no_options(), Duration::from_millis(200)).unwrap();
        let app = App::running().unwrap();
        // Far too many: as many as there is room for, and the others
        // behind the button.
        let w = on(&app, 80);
        whole(&w, "eighty");
        // The apps open on this computer are among them.
        let others = bar_apps::order().len() - 80;
        let shown = apps_of(&w).len();
        let (hidden, _) = bar_apps::behind(&w).expect("a button for the others");
        assert_eq!(shown + hidden.len(), 80 + others);
        assert!(shown > 5 + others, "{shown}");
        // Made again (another language, other colours), it starts with the
        // room there is, and does not lie over the clock for a moment.
        let before = ids_of(&w);
        bar::restyle();
        assert_eq!(ids_of(&w), before, "made again");
        settle(&app);
        assert_eq!(ids_of(&w), before, "and laid out");
        whole(&w, "made again");
        off(&app);

        // With one app more there is room for them all, without the button;
        // with two there is not. The one in front has the last place.
        let w = on(&app, shown - others);
        let apps = Windowed::open(&[("Crowd A", 1), ("Crowd B", 2)]);
        let (a, b) = (apps.ids[0].clone(), apps.ids[1].clone());
        assert!(turn_until(&app, Duration::from_secs(20), || {
            windows_of(&a).len() == 1 && windows_of(&b).len() == 2 && !bar_apps::loading()
        }));
        // `one` shown last, and the other of the two behind the button,
        // after the app that made way for it.
        let last = |one: &String, other: &String| {
            turn_until(&app, Duration::from_secs(5), || {
                bar_apps::last_used(&w).as_ref() == Some(one)
                    && bar_apps::behind(&w)
                        .is_some_and(|(ids, _)| ids.len() == 2 && ids[1] == *other)
            })
        };
        vanta_shell::launcher::activate(&[windows_of(&b)[0]]);
        assert!(
            last(&b, &a),
            "{:?} of {:?}",
            bar_apps::behind(&w),
            bar_apps::order()
        );
        settle(&app);
        whole(&w, "two over");
        let (_, frame) = bar_apps::behind(&w).unwrap();
        // The windows of the apps behind it are where it is.
        let here = rect_of(w.hwnd().unwrap());
        let slot = bar_apps::slot_of(windows_of(&a)[0], here).expect("a place");
        let over = on_screen(&w, middle(frame)).0;
        assert!(((slot.icon.left + slot.icon.right) / 2 - over).abs() <= 1);

        let open = || {
            click_at(&w, middle(frame), 0);
            assert!(
                turn_until(&app, Duration::from_secs(2), || bar_menu::current()
                    .is_some_and(|m| m.is_open())),
                "no list"
            );
            rest(&app, 400);
            bar_menu::current().unwrap()
        };
        let closed =
            |m: &bar_menu::AppMenu| turn_until(&app, Duration::from_secs(2), || !m.is_open());
        let m = open();
        let list = m.menu().unwrap();
        // Its programs are copies of one, so both have that one's name.
        assert_eq!(list.len(), 2);
        assert!(list.submenu(1).is_none());
        // The button again closes it.
        click_at(&w, middle(frame), 0);
        assert!(closed(&m), "a second click left the list open");
        rest(&app, 400);

        // An app of one window comes forward; of several, the one chosen.
        for hwnd in listed(&a).into_iter().chain(listed(&b)) {
            minimise(hwnd);
        }
        let (one, two) = (windows_of(&a)[0], windows_of(&b));
        assert!(turn_until(&app, Duration::from_secs(5), || iconic(one)
            && two.iter().all(|h| iconic(*h))));
        let m = open();
        menu_key(&m, VK_DOWN.0);
        menu_key(&m, VK_RETURN.0);
        assert!(closed(&m));
        assert!(
            turn_until(&app, Duration::from_secs(5), || !iconic(one)),
            "the app behind the button did not come forward"
        );
        assert!(two.iter().all(|h| iconic(*h)));
        assert!(last(&a, &b), "{:?}", bar_apps::behind(&w));
        settle(&app);
        whole(&w, "another last");
        let m = open();
        let list = m.menu().unwrap();
        assert_eq!(list.submenu(1).expect("its windows").len(), 2);
        let (to_end, back_out) = if lang == "ar" {
            (0x25, VK_RIGHT.0)
        } else {
            (VK_RIGHT.0, 0x25)
        };
        menu_key(&m, VK_DOWN.0);
        menu_key(&m, to_end);
        rest(&app, 400);
        menu_key(&m, back_out);
        rest(&app, 200);
        menu_key(&m, to_end);
        rest(&app, 400);
        menu_key(&m, VK_DOWN.0);
        menu_key(&m, VK_RETURN.0);
        assert!(closed(&m));
        assert!(
            turn_until(&app, Duration::from_secs(5), || !iconic(two[1])),
            "the window chosen did not come forward"
        );
        assert!(iconic(two[0]));
        assert!(last(&b, &a), "{:?}", bar_apps::behind(&w));
        rest(&app, 700);

        // The right button on one opens its own menu there.
        let m = open();
        let popup = m.menu().unwrap().popup().window().expect("its window");
        let hwnd = popup.hwnd().unwrap();
        let r = rect_of(hwnd);
        // The second of two rows.
        let at = ((r.left + r.right) / 2, r.top + (r.bottom - r.top) * 7 / 10);
        let l = ((at.1 & 0xFFFF) << 16) | (at.0 & 0xFFFF);
        // SAFETY: a message to this thread's window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_CONTEXTMENU,
                Some(WPARAM(hwnd.0 as usize)),
                Some(LPARAM(l as isize)),
            )
        };
        assert!(
            turn_until(&app, Duration::from_secs(3), || m.is_open()
                && m.menu().is_some_and(|menu| {
                    let last = menu.len() - 1;
                    menu.label(last) == vanta::i18n::tr("Close window")
                })),
            "not its own menu: {:?}",
            m.menu().map(|menu| (0..menu.len())
                .map(|i| menu.label(i).to_owned())
                .collect::<Vec<_>>())
        );
        m.close().unwrap();
        assert!(closed(&m));

        // One of the two gone: all have a place again.
        drop(apps);
        let apps = Windowed::open(&[("Crowd A", 1)]);
        assert!(
            turn_until(&app, Duration::from_secs(20), || bar_apps::behind(&w)
                .is_none()
                && app_of(&w, &a).is_some_and(|s| s.windows == 1)),
            "{:?}",
            bar_apps::behind(&w)
        );
        rest(&app, 700);
        whole(&w, "one more");
        drop(apps);
        assert_eq!(app.ui().unwrap().errors(), 0);
        off(&app);
        app.quit();
        app.end();
    }
    speak("en");
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// Pictures for S1.5's quality gate (02 §12), in Windows' mode as it is:
/// in English and Arabic, Character Map's two windows over its button (the
/// reference picture's case) and its menu; in English also a card hovered,
/// the window shown where it is after resting there, the card's close
/// button hovered and an app of seven windows, paged. Run with
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_previews_shots
/// -- --ignored`.
#[test]
#[ignore = "takes the taskbar, opens apps and writes pictures; run by hand"]
fn bar_previews_shots() {
    use vanta::home::bar_menu;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let states = std::env::var_os("VANTA_ATTEMPT").is_none();
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    shell().expect("a Windows taskbar");
    assert!(
        listed(CHARMAP).is_empty(),
        "Character Map is open: close it first"
    );
    let opened = Opened;
    let paged = Windowed::open(&[("Seven windows", 7)]);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    let mut started = Vec::new();
    for _ in 0..2 {
        started.push(Command::new(CHARMAP).spawn().unwrap());
        std::thread::sleep(Duration::from_millis(800));
    }
    assert!(
        wait_for(Duration::from_secs(30), || listed(CHARMAP).len() == 2).is_some(),
        "Character Map did not open"
    );
    std::thread::sleep(Duration::from_millis(1500));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for lang in ["en", "ar"] {
        speak(lang);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(20), || {
            app_of(&w, CHARMAP).is_some_and(|s| s.windows == 2 && s.icon)
                && app_of(&w, &paged.ids[0]).is_some_and(|s| s.windows == 7 && s.icon)
        }));
        // Asked each time: the bar may be built again meanwhile.
        let previews = || vanta::home::bar_apps::previews(&w).expect("the bar's previews");
        let showing = |id: &str| previews().showing().is_some_and(|(i, _)| i == id);
        let bar_rect = rect_of(w.hwnd().unwrap());
        // From over `top` (DIPs in the bar) to the bar's foot, `left` to
        // `right`, with a margin.
        let around = |left: f32, top: f32, right: f32| {
            let margin = 24.0;
            let (l, t) = on_screen(&w, (left - margin, top - margin));
            let (r, _) = on_screen(&w, (right + margin, 0.0));
            RECT {
                left: l,
                top: t,
                right: r,
                bottom: bar_rect.bottom,
            }
        };
        let plate_shot = |name: &str| {
            let (p, _) = previews().frames().expect("the previews show");
            write_screen(around(p.x, p.y, p.x + p.w), &out, name);
        };
        let gone = || {
            pointer.away();
            assert!(turn_until(&app, Duration::from_secs(3), || previews()
                .showing()
                .is_none()));
            rest(&app, 600);
        };
        pointer.to(&w, middle_of(&w, CHARMAP));
        assert!(turn_until(&app, Duration::from_secs(2), || showing(
            CHARMAP
        )));
        rest(&app, 900);
        plate_shot(&format!("previews-{mode}-{lang}"));
        if lang == "en" && states {
            // Up onto the first card, the way a hand goes.
            let (_, cards) = previews().frames().unwrap();
            let (from, to) = (middle_of(&w, CHARMAP), middle(cards[0]));
            for step in 1..=10 {
                let t = step as f32 / 10.0;
                pointer.to(
                    &w,
                    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
                );
                rest(&app, 20);
            }
            rest(&app, 150);
            plate_shot(&format!("card-hover-{mode}-en"));
            rest(&app, 800);
            write_screen(work_area(), &out, &format!("peek-{mode}-en"));
            let card = cards[0];
            pointer.to(&w, (card.x + card.w - 2.0 - 16.0, card.y + 2.0 + 16.0));
            rest(&app, 400);
            plate_shot(&format!("close-hover-{mode}-en"));
            gone();
            pointer.to(&w, middle_of(&w, &paged.ids[0]));
            assert!(turn_until(&app, Duration::from_secs(2), || showing(
                &paged.ids[0]
            )));
            rest(&app, 900);
            plate_shot(&format!("paged-{mode}-en"));
        }
        gone();
        // Its menu.
        context_at(&w, middle_of(&w, CHARMAP));
        assert!(turn_until(&app, Duration::from_secs(2), || {
            bar_menu::current().is_some_and(|m| m.is_open())
        }));
        rest(&app, 600);
        let m = bar_menu::current().unwrap();
        let popup = m.menu().unwrap().popup().window().expect("its window");
        let r = rect_of(popup.hwnd().unwrap());
        let margin = (24.0 * w.scale()).round() as i32;
        write_screen(
            RECT {
                left: r.left - margin,
                top: r.top - margin,
                right: r.right + margin,
                bottom: bar_rect.bottom,
            },
            &out,
            &format!("menu-{mode}-{lang}"),
        );
        menu_key(&m, VK_ESCAPE.0);
        assert!(turn_until(&app, Duration::from_secs(2), || !m.is_open()));
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    Opened::close(CHARMAP);
    assert!(wait_for(Duration::from_secs(10), || listed(CHARMAP).is_empty()).is_some());
    for mut child in started {
        let _ = child.wait();
    }
    drop(paged);
    drop(opened);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// `04` S1.5's done-when: the pointer goes back and forth across ten apps'
/// buttons for six seconds, the previews following it. Prints the lines
/// `cargo xtask measure --frames` judges (the band the plate travels in,
/// the span), and how long the UI thread took to follow each step (from
/// the pointer's message to the plate laid out over the new button; the
/// time Windows takes to send the message is not the bar's), which must
/// stay under one refresh interval:
/// `cargo xtask measure --frames --no-guard --label previews --run
/// <bar test> hovering_across_ten_apps_keeps_the_frames --exact --ignored
/// --nocapture`.
#[test]
#[ignore = "opens ten apps and moves the pointer; run under cargo xtask measure --frames"]
fn hovering_across_ten_apps_keeps_the_frames() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let names: Vec<String> = (1..=10).map(|n| format!("Sweep {n:02}")).collect();
    let list: Vec<(&str, usize)> = names.iter().map(|n| (n.as_str(), 1)).collect();
    let apps = Windowed::open(&list);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    speak("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let w = bar_with(&app, &apps, &[1; 10]);
    let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
    rest(&app, 500);
    let showing = |id: &str| previews.showing().is_some_and(|(i, _)| i == id);
    let buttons: Vec<(f32, f32)> = apps.ids.iter().map(|id| middle_of(&w, id)).collect();
    pointer.to(&w, buttons[0]);
    assert!(turn_for(&app, Duration::from_secs(2), || showing(&apps.ids[0])).is_some());
    rest(&app, 700);
    // The band the plate travels in, on the screen.
    let (plate, _) = previews.frames().unwrap();
    let span = buttons[9].0 - buttons[0].0;
    let (left, top) = on_screen(&w, (plate.x.min(plate.x + span), plate.y));
    let (right, bottom) = on_screen(
        &w,
        (plate.x.max(plate.x + span) + plate.w, plate.y + plate.h),
    );
    println!(
        "frames: area {left} {top} {} {}",
        right - left,
        bottom - top
    );
    // Refresh: the primary screen's.
    let refresh = {
        use windows::Win32::Graphics::Gdi::{
            EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS,
        };
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: a valid structure with its size set.
        unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool();
        Duration::from_secs_f64(1.0 / f64::from(mode.dmDisplayFrequency.max(1)))
    };
    let mut steps = Vec::new();
    let began = Instant::now();
    println!("frames: start");
    let mut at = 0usize;
    let mut forward = true;
    while began.elapsed() < Duration::from_secs(6) {
        at = if forward { at + 1 } else { at - 1 };
        if at == 9 || at == 0 {
            forward = !forward;
        }
        let (x, y) = buttons[at];
        // The pointer is there for what looks at it; its message, as
        // Windows sends it, is handled now.
        pointer.to(&w, (x, y));
        let id = &apps.ids[at];
        let over = || {
            showing(id)
                && previews
                    .frames()
                    .is_some_and(|(p, _)| (p.x + p.w / 2.0 - x).abs() <= 1.0)
        };
        let started = Instant::now();
        mouse(
            &w,
            windows::Win32::UI::WindowsAndMessaging::WM_MOUSEMOVE,
            0,
            (x, y),
        );
        let sent = started.elapsed();
        let took = turn_for(&app, Duration::from_secs(1), over)
            .unwrap_or_else(|| panic!("{id} did not follow"));
        steps.push(sent + took);
        // About as fast as a hand sweeps: a button every 120 ms.
        rest(&app, 120);
    }
    println!("frames: stop");
    rest(&app, 700);
    steps.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "steps: {}; the UI thread followed in at most {:.1} ms, 99th percentile {:.1} ms, \
         median {:.1} ms; a refresh {:.1} ms",
        steps.len(),
        ms(steps[steps.len() - 1]),
        ms(steps[steps.len() * 99 / 100]),
        ms(steps[steps.len() / 2]),
        ms(refresh)
    );
    assert!(
        steps[steps.len() - 1] < refresh,
        "a step took {:.1} ms",
        ms(steps[steps.len() - 1])
    );
    pointer.away();
    app.set_bar(false).unwrap();
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(apps);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

// ------------------------------------------------- the system area (S1.6)

/// Pictures of the bar's system area for S1.6's quality gate (02 §12):
/// Windows' taskbar, then the bar in English and Arabic; in each, the
/// network, volume and battery group hovered (with its tooltip) and
/// pressed, and the arrow hovered. Windows' theme is as it is. A
/// notification database in the test environment gives the bell its count.
/// Run with `VANTA_SHOTS=<folder> cargo test -p vanta --test bar
/// bar_system_shots -- --ignored`; with `VANTA_ATTEMPT`, the bar only.
#[test]
#[ignore = "takes the taskbar and writes pictures; run by hand"]
fn bar_system_shots() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, SetCursorPos, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let states = std::env::var_os("VANTA_ATTEMPT").is_none();
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let shell = shell().expect("a Windows taskbar");
    let bottom = rect_of(shell);
    // The taskbar and four times its depth above it, where tooltips show.
    let strip = RECT {
        top: bottom.top - 4 * (bottom.bottom - bottom.top),
        ..bottom
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    write_screen(strip, &out, &format!("windows-{mode}"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let mut was = windows::Win32::Foundation::POINT::default();
    // SAFETY: a plain read of the pointer, put back below.
    unsafe { GetCursorPos(&mut was).unwrap() };
    for lang in ["en", "ar"] {
        speak(lang);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        let w = primary_bar();
        let find = |what: &str| {
            vanta::home::bar_system::shown(&w)
                .into_iter()
                .find(|s| s.what == what)
        };
        assert!(turn_until(&app, Duration::from_secs(10), || {
            !vanta::home::bar_apps::loading()
                && find("Status").is_some()
                && find("Bell").is_some_and(|s| s.name != vanta::i18n::tr("Notifications"))
        }));
        // The pointer away from the bar, so nothing on it is hovered.
        // SAFETY: a plain call on the pointer, put back below.
        unsafe { SetCursorPos((bottom.left + bottom.right) / 2, strip.top).unwrap() };
        mouse(&w, WM_MOUSEMOVE, 0, (0.0, -40.0));
        rest(&app, 800);
        for s in vanta::home::bar_system::shown(&w) {
            eprintln!("{lang}: {} {:?} {:?}", s.what, s.frame, s.name);
        }
        write_screen(strip, &out, &format!("bar-{mode}-{lang}"));
        if states {
            for what in ["Status", "Arrow"] {
                let r = find(what).unwrap().frame;
                let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                let (x, y) = on_screen(&w, at);
                // SAFETY: a plain call on the pointer, put back below.
                unsafe { SetCursorPos(x, y).unwrap() };
                mouse(&w, WM_MOUSEMOVE, 0, at);
                // The tooltip comes after its delay.
                rest(&app, 1500);
                let name = what.to_lowercase();
                write_screen(strip, &out, &format!("{name}-hover-{mode}-{lang}"));
                if what == "Status" {
                    mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, at);
                    rest(&app, 300);
                    write_screen(strip, &out, &format!("{name}-press-{mode}-{lang}"));
                    // Up away from it: a press let go elsewhere opens nothing.
                    mouse(&w, WM_LBUTTONUP, 0, (at.0, -40.0));
                }
                // SAFETY: as above.
                unsafe { SetCursorPos(was.x, was.y).unwrap() };
                mouse(&w, WM_MOUSEMOVE, 0, (at.0, -40.0));
                rest(&app, 600);
            }
        }
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    // SAFETY: the pointer back where it was.
    unsafe { SetCursorPos(was.x, was.y).unwrap() };
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(back);
    assert!(!ghosted());
}

/// S1.6's switches on the Aesthetics page (`02` §12): the page in each look
/// (`page-<look>`), its switch focused too.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_system_page_shots
/// -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn bar_system_page_shots() {
    const LOOKS: [(bool, &str); 4] = [
        (false, "en-dark"),
        (true, "ar-dark"),
        (false, "en-light"),
        (true, "ar-light"),
    ];
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let ui = vanta_ui::ui::Ui::new().unwrap();
    for look in LOOKS {
        write_page(&ui, look, &out, "page");
    }
    speak("en");
}

// ------------------------------------------------------ the layouts (S1.7)

/// The main screen's bar, wherever the layout puts it.
fn main_bar() -> Option<vanta_ui::Window> {
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    // SAFETY: plain queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    bar::windows().into_iter().find(|win| {
        win.hwnd().is_some_and(|hwnd| {
            let r = rect_of(hwnd);
            r.left < w / 2 && w / 2 < r.right && r.top >= 0 && r.bottom <= h
        })
    })
}

/// Saves the bar's layout in `dir`: the custom one cleared.
fn set_layout(dir: &Path, preset: &str, floating: bool, top: bool) {
    let mut s = vanta_core::settings::load_settings(dir);
    s.bar_layout = preset.to_owned();
    s.bar_floating = floating;
    s.bar_edge = if top { "top" } else { "bottom" }.to_owned();
    s.bar_zones = vanta_core::settings::BarZones::default();
    vanta_core::settings::persist_settings(dir, &s).unwrap();
}

/// What the bar in `w` shows: the system area's buttons by what they are,
/// the apps as "App", each with its frame, from the screen's left.
fn items_of(w: &vanta_ui::Window) -> Vec<(String, vanta_ui::layout::Rect)> {
    let mut out: Vec<(String, vanta_ui::layout::Rect)> = vanta::home::bar_system::shown(w)
        .into_iter()
        .map(|s| (s.what, s.frame))
        .chain(apps_of(w).into_iter().map(|a| ("App".to_owned(), a.frame)))
        .collect();
    out.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    out
}

fn frame_of(w: &vanta_ui::Window, what: &str) -> Option<vanta_ui::layout::Rect> {
    items_of(w)
        .into_iter()
        .find(|(s, _)| s == what)
        .map(|(_, r)| r)
}

/// Turns the app until the main bar shows the same for half a second (the
/// notification area read), five seconds at most.
fn settle(app: &App) {
    let at = Instant::now();
    let mut last = None;
    let mut since = Instant::now();
    while at.elapsed() < Duration::from_secs(5) {
        let now = main_bar().map(|w| items_of(&w));
        if now != last {
            last = now;
            since = Instant::now();
        } else if since.elapsed() > Duration::from_millis(500)
            && (tray_known() || at.elapsed() > Duration::from_secs(3))
        {
            return;
        }
        app.turn(Duration::from_millis(10)).unwrap();
    }
}

/// Windows' notification area is read a moment after its taskbar went: its
/// arrow and the input language come to the bar then, and take their room.
fn tray_known() -> bool {
    vanta::home::bar_system::tray_known()
}

/// `04` S1.7's done-when on this screen, in English and Arabic: each
/// layout puts the bar along its edge (inset when it floats) with the
/// work area beside it, and its elements where the layout says: Centred
/// one group in the middle, each element on its side of the apps; Split
/// an island of glass round each zone that shows something; Windows and a
/// fresh Custom as Windows 11's taskbar. Two and three screens: the unit
/// tests here, and the PC batch.
#[test]
fn each_layout_places_the_bar_and_its_elements() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    // SAFETY: plain queries.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let start_aligned = {
        let advanced = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
        advanced
            .and_then(|k| k.get_value::<u32, _>("TaskbarAl"))
            .is_ok_and(|v| v == 0)
    };
    let layouts = [
        ("windows", false, false),
        ("centred", false, false),
        ("split", false, false),
        ("custom", false, false),
        ("centred", true, false),
        ("split", true, true),
        ("windows", false, true),
    ];
    for lang in ["en", "ar"] {
        speak(lang);
        let rtl = lang == "ar";
        for (preset, floating, top) in layouts {
            let what = format!("{lang} {preset} floating {floating} top {top}");
            set_layout(&dir, preset, floating, top);
            if bar::on() {
                bar::relayout();
            } else {
                app.set_bar(true).unwrap();
            }
            let placed = |win: &vanta_ui::Window| {
                let r = rect_of(win.hwnd().unwrap());
                let inset = if floating {
                    (8.0 * win.scale()).round() as i32
                } else {
                    0
                };
                let along = if top {
                    r.top == inset
                } else {
                    r.bottom == sh - inset
                };
                along && r.left == inset && r.right == sw - inset
            };
            assert!(
                turn_until(&app, Duration::from_secs(10), || {
                    bar::taken()
                        && bar::screens() == screens()
                        && main_bar().is_some_and(|w| {
                            placed(&w)
                                && frame_of(&w, "Status").is_some()
                                && !vanta::home::bar_apps::loading()
                        })
                }),
                "{what}: the bar did not come where it goes"
            );
            settle(&app);
            let w = main_bar().unwrap();
            let r = rect_of(w.hwnd().unwrap());
            // Maximised windows end at the bar: the strip it keeps is
            // its depth and its inset from the edge.
            let work = work_area();
            if top {
                assert_eq!(work.top, r.bottom, "{what}");
            } else {
                assert_eq!(work.bottom, r.top, "{what}");
            }
            let width = w.size().0;
            let items = items_of(&w);
            let get = |name: &str| frame_of(&w, name).unwrap_or_else(|| panic!("{what}: {name}"));
            let (start, status) = (get("Start"), get("Status"));
            // The hidden icons' box, open, is closed by a click on its
            // arrow; by the focus going for one anywhere else.
            if let Some(arrow) = frame_of(&w, "Arrow") {
                let window = w.hwnd().unwrap().0 as isize;
                let middle = |r: vanta_ui::layout::Rect| {
                    let k = w.scale();
                    ((r.x + r.w / 2.0) * k, (r.y + r.h / 2.0) * k)
                };
                use vanta::home::bar_system::on_arrow;
                assert!(on_arrow(window, middle(arrow)), "{what}");
                assert!(!on_arrow(window, middle(status)), "{what}");
                assert!(!on_arrow(window + 1, middle(arrow)), "{what}");
            }
            // Each element on its side of the apps, in reading order.
            if rtl {
                assert!(start.x > status.x, "{what}");
            } else {
                assert!(start.x < status.x, "{what}");
            }
            let first = items.first().unwrap().1;
            let last = items.last().unwrap().1;
            let mut glass = bar::glass(&w);
            glass.sort_by(|a, b| a.x.total_cmp(&b.x));
            // The bar is where its glass is: between islands and beside
            // them the pointer reaches what is under it.
            let own = w.hwnd().unwrap();
            let there = |x: f32| {
                let at = windows::Win32::Foundation::POINT {
                    x: r.left + (x * w.scale()) as i32,
                    y: (r.top + r.bottom) / 2,
                };
                // SAFETY: a plain query.
                (unsafe { WindowFromPoint(at) }) == own
            };
            let mut open: Vec<f32> = glass
                .windows(2)
                .map(|two| (two[0].x + two[0].w + two[1].x) / 2.0)
                .collect();
            let (first_glass, last_glass) = (glass[0], glass[glass.len() - 1]);
            if first_glass.x > 4.0 {
                open.push(first_glass.x / 2.0);
            }
            if last_glass.x + last_glass.w < width - 4.0 {
                open.push((last_glass.x + last_glass.w + width) / 2.0);
            }
            assert_eq!(
                open.is_empty(),
                !matches!(preset, "centred" | "split"),
                "{what}"
            );
            assert!(
                turn_until(&app, Duration::from_secs(3), || {
                    open.iter().all(|&x| !there(x)) && glass.iter().all(|g| there(g.x + g.w / 2.0))
                }),
                "{what}: {glass:?}"
            );
            match preset {
                "centred" => {
                    // One group, in the middle, nothing apart.
                    let middle = (first.x + last.x + last.w) / 2.0;
                    assert!((middle - width / 2.0).abs() <= 1.0, "{what}: {middle}");
                    for pair in items.windows(2) {
                        let gap = pair[1].1.x - (pair[0].1.x + pair[0].1.w);
                        assert!(gap <= 12.5, "{what}: {} to {}: {gap}", pair[0].0, pair[1].0);
                    }
                    // One island round it, no wider than it needs.
                    assert_eq!(glass.len(), 1, "{what}");
                    let (left, right) = (first.x - glass[0].x, glass[0].x + glass[0].w);
                    let right = right - (last.x + last.w);
                    assert!((4.0..=24.0).contains(&left), "{what}: {left}");
                    assert!((left - right).abs() <= 1.0, "{what}: {left} {right}");
                }
                "split" => {
                    // An island round each zone that shows something; the
                    // notification area's reaches the bar's trailing end.
                    assert!((2..=3).contains(&glass.len()), "{what}: {glass:?}");
                    for (name, f) in &items {
                        assert!(
                            glass
                                .iter()
                                .any(|g| g.x <= f.x + 0.5 && f.x + f.w <= g.x + g.w + 0.5),
                            "{what}: {name} at {f:?} is not in an island: {glass:?}"
                        );
                    }
                    let trailing = if rtl {
                        glass.iter().any(|g| g.x <= 0.5)
                    } else {
                        glass.iter().any(|g| g.x + g.w >= width - 0.5)
                    };
                    assert!(trailing, "{what}: {glass:?}");
                    for pair in glass.windows(2) {
                        assert!(pair[0].x + pair[0].w < pair[1].x, "{what}: {glass:?}");
                    }
                }
                _ => {
                    assert_eq!(glass.len(), 1, "{what}");
                    // The notification area at the trailing end.
                    let end = if rtl { first } else { last };
                    let edge = if rtl { end.x } else { width - (end.x + end.w) };
                    let room = if floating { 14.0 } else { 0.0 };
                    assert!(edge <= room + 0.5, "{what}: {edge}");
                    if start_aligned {
                        let lead = if rtl {
                            width - (start.x + start.w)
                        } else {
                            start.x
                        };
                        assert!(lead <= 0.5, "{what}: {lead}");
                    } else {
                        // Start to the apps in the middle third.
                        assert!(
                            start.x > width / 4.0 && start.x < width * 3.0 / 4.0,
                            "{what}: {} of {width}, {items:?}",
                            start.x
                        );
                    }
                }
            }
        }
    }
    set_layout(&dir, "windows", false, false);
    bar::relayout();
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(back);
    assert!(!ghosted());
}

/// `04` S1.7's edit mode, in English and Arabic: on with the custom layout,
/// an element dragged from the trailing zone to the leading edge goes
/// there and is kept; dropped off the bar, it stays where it was; closing
/// the settings window ends it.
#[test]
fn in_the_edit_mode_an_element_is_dragged_to_another_zone() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "custom", false, false);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let saved = || vanta_core::settings::load_settings(&dir).bar_zones;
    for lang in ["en", "ar"] {
        speak(lang);
        let rtl = lang == "ar";
        set_layout(&dir, "custom", false, false);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            bar::taken()
                && main_bar().is_some_and(|w| frame_of(&w, "Status").is_some())
                && !vanta::home::bar_apps::loading()
        }));
        // Not the custom layout: no edit mode.
        assert!(!bar::editing());
        settle(&app);
        bar::edit(true);
        assert!(bar::editing(), "{lang}");
        settle(&app);
        let w = main_bar().unwrap();
        let width = w.size().0;
        // Off the bar: nothing moves, nothing is saved.
        let before = saved();
        let bell = frame_of(&w, "Bell").unwrap();
        let from = (bell.x + bell.w / 2.0, bell.y + bell.h / 2.0);
        drag_to(&app, &w, from, (from.0, -200.0));
        assert_eq!(saved(), before, "{lang}");
        assert_eq!(frame_of(&w, "Bell"), Some(bell), "{lang}");
        // To the leading edge.
        let status = frame_of(&w, "Status").unwrap();
        let from = (status.x + status.w / 2.0, status.y + status.h / 2.0);
        let to = (if rtl { width - 8.0 } else { 8.0 }, from.1);
        drag_to(&app, &w, from, to);
        assert!(
            turn_until(&app, Duration::from_secs(5), || saved()
                .leading
                .first()
                .is_some_and(|e| e == "status")),
            "{lang}: {:?}",
            saved()
        );
        assert!(
            bar::editing(),
            "{lang}: the edit mode stays on after a drop"
        );
        assert!(
            saved().leading.iter().any(|e| e == "weather"),
            "{lang}: the weather is off, and keeps its place"
        );
        let at_lead = |w: &vanta_ui::Window| {
            frame_of(w, "Status").is_some_and(|r| {
                if rtl {
                    r.x + r.w > width * 2.0 / 3.0
                } else {
                    r.x < width / 3.0
                }
            })
        };
        assert!(
            turn_until(&app, Duration::from_secs(5), || main_bar()
                .is_some_and(|w| at_lead(&w))),
            "{lang}: {:?}",
            main_bar().map(|w| items_of(&w))
        );
        // The apps to the trailing zone, after what shows there.
        let w = main_bar().unwrap();
        if let Some(app_frame) = apps_of(&w).first().map(|a| a.frame) {
            let from = (
                app_frame.x + app_frame.w / 2.0,
                app_frame.y + app_frame.h / 2.0,
            );
            let to = (if rtl { 4.0 } else { width - 4.0 }, from.1);
            drag_to(&app, &w, from, to);
            let after_bell = || {
                let t = saved().trailing;
                let at = |name: &str| t.iter().position(|e| e == name);
                matches!((at("bell"), at("apps")), (Some(b), Some(a)) if a > b)
            };
            assert!(
                turn_until(&app, Duration::from_secs(5), after_bell),
                "{lang}: {:?}",
                saved()
            );
        }
        // Closing the settings window, whose Done button it holds, ends it.
        app.hide_settings();
        assert!(!bar::editing());
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    set_layout(&dir, "windows", false, false);
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// `04` S1.7, the bar at the top: an app's windows and its menu open
/// under it, as they open over it at the bottom (S1.5): centred on the
/// button, 13 DIP from the bar.
#[test]
fn at_the_top_an_app_s_windows_and_menu_open_under_the_bar() {
    use vanta::home::bar_menu::{self, ABOVE_BAR};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let apps = Windowed::open(&[("Top A", 2)]);
    let pointer = Pointer::keep();
    pointer.away();
    let pins_file = dir.join("bar-pins.json");
    vanta_shell::order::save(&pins_file, &[]).unwrap();
    speak("en");
    set_layout(&dir, "windows", false, true);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    let id = apps.ids[0].clone();
    assert!(
        turn_until(&app, Duration::from_secs(20), || main_bar().is_some_and(
            |w| {
                rect_of(w.hwnd().unwrap()).top == 0
                    && app_of(&w, &id).is_some_and(|s| s.windows == 2 && s.icon)
            }
        )),
        "the bar did not come at the top with the app"
    );
    let w = main_bar().unwrap();
    let depth = w.size().1;

    // Its windows, under its button.
    let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
    pointer.to(&w, middle_of(&w, &id));
    assert!(
        turn_until(&app, Duration::from_secs(2), || previews
            .showing()
            .is_some_and(|(i, _)| i == id)),
        "its windows did not show"
    );
    rest(&app, 300);
    let (plate, _) = previews.frames().unwrap();
    let button = app_of(&w, &id).unwrap().frame;
    let off = plate.x + plate.w / 2.0 - (button.x + button.w / 2.0);
    assert!(off.abs() <= 1.0, "{off} DIP off its button's middle");
    assert!(
        (plate.y - (depth + ABOVE_BAR)).abs() <= 0.5,
        "its top at {}, not {}",
        plate.y,
        depth + ABOVE_BAR
    );
    pointer.away();
    assert!(turn_until(&app, Duration::from_secs(2), || previews
        .showing()
        .is_none()));

    // Its menu, under its button.
    context_at(&w, middle_of(&w, &id));
    assert!(
        turn_until(&app, Duration::from_secs(2), || bar_menu::current()
            .is_some_and(|m| m.is_open())),
        "no menu"
    );
    rest(&app, 400);
    let m = bar_menu::current().unwrap();
    let popup = m.menu().unwrap().popup().window().expect("its window");
    let r = rect_of(popup.hwnd().unwrap());
    let bar = rect_of(w.hwnd().unwrap());
    let (x, _) = on_screen(&w, middle_of(&w, &id));
    let middle = (r.left + r.right) / 2;
    assert!(
        (middle - x).abs() <= 1,
        "its middle at {middle}, the button's {x}"
    );
    let head = bar.bottom + (ABOVE_BAR * w.scale()).round() as i32;
    assert!(
        (r.top - head).abs() <= 1,
        "its top at {}, not {head}",
        r.top
    );
    menu_key(&m, VK_ESCAPE.0);
    assert!(turn_until(&app, Duration::from_secs(2), || !m.is_open()));

    set_layout(&dir, "windows", false, false);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(apps);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
}

/// Pictures of the bar's layouts for S1.7's quality gate (02 §12), in
/// English and Arabic, Windows' theme as it is: each preset full width,
/// floating, at the top; the edit mode at rest, with the network, volume
/// and battery under the pointer, carried to the middle, then to the
/// empty leading zone and let go there (while the elements slide and
/// after), and at rest on a floating bar at the top. The strip shown is the
/// bar's edge of the screen and four times its depth beside it.
/// Run with `VANTA_SHOTS=<folder> cargo test -p vanta --test bar
/// bar_layout_shots -- --ignored`.
#[test]
#[ignore = "takes the taskbar and writes pictures; run by hand"]
fn bar_layout_shots() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SM_CXSCREEN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let shell = shell().expect("a Windows taskbar");
    let taskbar = rect_of(shell);
    let deep = taskbar.bottom - taskbar.top;
    // SAFETY: plain queries.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let strip = |top: bool| {
        if top {
            RECT {
                left: 0,
                top: 0,
                right: sw,
                bottom: 5 * deep,
            }
        } else {
            RECT {
                left: 0,
                top: sh - 5 * deep,
                right: sw,
                bottom: sh,
            }
        }
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    let pointer = Pointer::keep();
    pointer.away();
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let layouts = [
        ("windows", false, false),
        ("centred", false, false),
        ("split", false, false),
        ("windows", true, false),
        ("centred", true, false),
        ("split", true, false),
        ("windows", false, true),
        ("split", true, true),
    ];
    // An attempt: the edit mode only.
    let attempt = std::env::var_os("VANTA_ATTEMPT").is_some();
    let layouts: &[(&str, bool, bool)] = if attempt { &[] } else { &layouts };
    for lang in ["en", "ar"] {
        speak(lang);
        for &(preset, floating, top) in layouts {
            set_layout(&dir, preset, floating, top);
            if bar::on() {
                bar::relayout();
            } else {
                app.set_bar(true).unwrap();
            }
            assert!(turn_until(&app, Duration::from_secs(10), || {
                bar::taken()
                    && main_bar().is_some_and(|w| {
                        let r = rect_of(w.hwnd().unwrap());
                        (if top {
                            r.top < sh / 2
                        } else {
                            r.bottom > sh / 2
                        }) && frame_of(&w, "Status").is_some()
                    })
            }));
            settle(&app);
            let shape = if floating { "floating" } else { "full" };
            let edge = if top { "top" } else { "bottom" };
            write_screen(
                strip(top),
                &out,
                &format!("{preset}-{shape}-{edge}-{mode}-{lang}"),
            );
        }
        // The edit mode.
        set_layout(&dir, "custom", false, false);
        if bar::on() {
            bar::relayout();
        } else {
            app.set_bar(true).unwrap();
        }
        assert!(turn_until(&app, Duration::from_secs(10), || main_bar()
            .is_some_and(|w| rect_of(w.hwnd().unwrap()).bottom == sh)));
        settle(&app);
        bar::edit(true);
        settle(&app);
        write_screen(strip(false), &out, &format!("edit-{mode}-{lang}"));
        let w = main_bar().unwrap();
        let status = frame_of(&w, "Status").unwrap();
        let from = (status.x + status.w / 2.0, status.y + status.h / 2.0);
        let to = (w.size().0 / 2.0 + 30.0, from.1);
        // The real pointer there: the window is told when it leaves.
        let (x, y) = on_screen(&w, from);
        // SAFETY: a plain call on the pointer, put back when `pointer` goes.
        unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y).unwrap() };
        mouse(&w, WM_MOUSEMOVE, 0, from);
        rest(&app, 400);
        write_screen(strip(false), &out, &format!("edit-hover-{mode}-{lang}"));
        mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, from);
        for step in 1..=12 {
            let t = step as f32 / 12.0;
            let at = (from.0 + (to.0 - from.0) * t, from.1);
            mouse(&w, WM_MOUSEMOVE, MK_LBUTTON, at);
            app.turn(Duration::from_millis(16)).unwrap();
        }
        rest(&app, 400);
        write_screen(strip(false), &out, &format!("edit-carry-{mode}-{lang}"));
        // On into the empty leading zone, let go there: the elements slide
        // to their new places.
        let width = w.size().0;
        let lead = (if lang == "ar" { width - 40.0 } else { 40.0 }, from.1);
        for step in 1..=12 {
            let t = step as f32 / 12.0;
            let at = (to.0 + (lead.0 - to.0) * t, from.1);
            mouse(&w, WM_MOUSEMOVE, MK_LBUTTON, at);
            app.turn(Duration::from_millis(16)).unwrap();
        }
        rest(&app, 300);
        write_screen(
            strip(false),
            &out,
            &format!("edit-carry-lead-{mode}-{lang}"),
        );
        mouse(&w, WM_LBUTTONUP, 0, lead);
        rest(&app, 90);
        write_screen(strip(false), &out, &format!("edit-drop-{mode}-{lang}"));
        rest(&app, 600);
        write_screen(strip(false), &out, &format!("edit-dropped-{mode}-{lang}"));
        pointer.away();
        // Floating, at the top.
        set_layout(&dir, "custom", true, true);
        bar::relayout();
        assert!(turn_until(&app, Duration::from_secs(10), || main_bar()
            .is_some_and(|w| rect_of(w.hwnd().unwrap()).top < sh / 2)));
        settle(&app);
        assert!(bar::editing());
        write_screen(
            strip(true),
            &out,
            &format!("edit-floating-top-{mode}-{lang}"),
        );
        bar::edit(false);
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    set_layout(&dir, "windows", false, false);
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

// ------------------------------------------------------- the look (S1.8)

/// Saves the bar's look in `dir`.
fn set_look(dir: &Path, look: &vanta_core::bar_look::BarLook) {
    let mut s = vanta_core::settings::load_settings(dir);
    s.bar_look = look.clone();
    vanta_core::settings::persist_settings(dir, &s).unwrap();
}

/// Whole looks, far apart from each other: each material, and plates and
/// marks of their own.
fn whole_looks() -> Vec<(&'static str, vanta_core::bar_look::BarLook)> {
    use vanta_core::bar_look::{Back, BarLook, Glass, Plate};
    let glass = |g: Glass| BarLook {
        back: Back::Glass(g),
        ..BarLook::default()
    };
    vec![
        ("windows", BarLook::default()),
        (
            "clear",
            BarLook {
                line: false,
                ..glass(Glass::Clear)
            },
        ),
        (
            "frosted",
            BarLook {
                plate: Plate::Square,
                plate_radius: 8,
                plate_border: 0,
                plate_opacity: 12,
                ..glass(Glass::Frosted)
            },
        ),
        ("liquid", glass(Glass::Liquid)),
        ("satin", glass(Glass::Satin)),
        ("smoked", glass(Glass::Smoked)),
        (
            "midnight",
            BarLook {
                back: Back::Colour,
                back_colour: [0, 0, 0],
                line: false,
                mark_colour: Some([255, 255, 255]),
                ..BarLook::default()
            },
        ),
        (
            "outline",
            BarLook {
                line: false,
                plate: Plate::Outline,
                plate_radius: 8,
                plate_border: 1,
                plate_opacity: 30,
                ..glass(Glass::Clear)
            },
        ),
        (
            "pills",
            BarLook {
                line: false,
                plate: Plate::Pill,
                plate_border: 0,
                plate_opacity: 15,
                mark_colour: Some([96, 205, 255]),
                ..glass(Glass::Clear)
            },
        ),
    ]
}

/// The looks S1.8's pictures show: whole ones, then parts by themselves.
fn looks_to_show() -> Vec<(String, vanta_core::bar_look::BarLook, bool)> {
    use vanta_core::bar_look::{Back, BarLook, Glass, Labels, Mark, MarkSide, Plate};
    let base = BarLook::default();
    let mut out: Vec<(String, BarLook, bool)> = whole_looks()
        .into_iter()
        .map(|(id, look)| (id.to_owned(), look, false))
        .collect();
    let part = |f: &dyn Fn(&mut BarLook)| {
        let mut l = base.clone();
        f(&mut l);
        l
    };
    out.extend([
        (
            "colour".to_owned(),
            part(&|l| {
                l.back = Back::Colour;
                l.back_colour = [44, 38, 84];
            }),
            false,
        ),
        (
            "gradient".to_owned(),
            part(&|l| l.back = Back::Gradient),
            false,
        ),
        (
            "tint-dim".to_owned(),
            part(&|l| {
                l.back = Back::Glass(Glass::Liquid);
                l.back_tint = Some([124, 108, 255]);
                l.back_dim = 30;
            }),
            false,
        ),
        (
            "square-glass".to_owned(),
            part(&|l| {
                l.plate = Plate::Square;
                l.plate_glass = Glass::Frosted;
                l.plate_opacity = 30;
            }),
            false,
        ),
        (
            "dot-inner".to_owned(),
            part(&|l| {
                l.mark = Mark::Dot;
                l.mark_side = MarkSide::Inner;
            }),
            false,
        ),
        (
            "pill-mark".to_owned(),
            part(&|l| {
                l.mark = Mark::Pill;
                l.mark_colour = Some([255, 178, 89]);
            }),
            false,
        ),
        ("glow".to_owned(), part(&|l| l.mark = Mark::Glow), false),
        (
            "plain-front".to_owned(),
            part(&|l| l.highlight = false),
            false,
        ),
        (
            "large".to_owned(),
            part(&|l| {
                l.icon = 40;
                l.height = 72;
                l.gap = 8;
            }),
            false,
        ),
        (
            "small".to_owned(),
            part(&|l| {
                l.icon = 20;
                l.height = 36;
                l.gap = 0;
            }),
            false,
        ),
        (
            "floating-round".to_owned(),
            part(&|l| {
                l.corner = Some(8);
                l.margin = Some(12);
            }),
            true,
        ),
        (
            "names".to_owned(),
            part(&|l| l.labels = Labels::Always),
            false,
        ),
        (
            "names-front".to_owned(),
            part(&|l| l.labels = Labels::Active),
            false,
        ),
        (
            "names-square".to_owned(),
            part(&|l| {
                l.labels = Labels::Always;
                l.plate = Plate::Square;
                l.plate_glass = Glass::Frosted;
                l.plate_opacity = 30;
                l.plate_border = 1;
            }),
            false,
        ),
    ]);
    out
}

/// What lies under a bar while the tests look at it.
#[derive(Clone, Copy, Debug)]
enum Under {
    /// Bright stripes, colours and fine lines.
    Bright,
    /// The same, dark.
    Dark,
    /// One grey.
    Plain(u8),
}

impl Under {
    /// The colour a bar over it takes its words' colour from.
    fn middle(self) -> [u8; 3] {
        match self {
            Under::Bright => [235; 3],
            Under::Dark => [36; 3],
            Under::Plain(v) => [v; 3],
        }
    }
}

/// A picture of `Under` in a window under the bar while it lives: what shows
/// through a bar is told by it.
struct Ground(windows::Win32::Foundation::HWND);

impl Ground {
    fn lay(dir: &Path, strip: RECT, under: Under) -> Self {
        use windows::core::HSTRING;
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, LoadImageW, SendMessageW, SetWindowPos, HWND_TOP, IMAGE_BITMAP,
            LR_LOADFROMFILE, STM_SETIMAGE, SWP_NOACTIVATE, SWP_SHOWWINDOW, WINDOW_STYLE,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        };
        let (w, h) = (strip.right - strip.left, strip.bottom - strip.top);
        let file = dir.join("under.bmp");
        image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
            let (low, high) = match under {
                Under::Bright => (205, 250),
                Under::Dark => (12, 60),
                Under::Plain(v) => (v, v),
            };
            let line = (x / 3 + y / 3) % 8 == 0;
            let band = (x / 60) % 4;
            let v = |on: bool| if on != line { high } else { low };
            image::Rgb([v(band != 1), v(band != 2), v(band != 3)])
        })
        .save(&file)
        .unwrap();
        // SAFETY: Windows' own picture control with a picture of ours,
        // never active; destroyed when dropped.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP | WINDOW_STYLE(0x0E),
                strip.left,
                strip.top,
                w,
                h,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let picture = LoadImageW(
                None,
                &HSTRING::from(file.as_path()),
                IMAGE_BITMAP,
                0,
                0,
                LR_LOADFROMFILE,
            )
            .unwrap();
            SendMessageW(
                hwnd,
                STM_SETIMAGE,
                Some(WPARAM(IMAGE_BITMAP.0 as usize)),
                Some(LPARAM(picture.0 as isize)),
            );
            let top = Some(HWND_TOP);
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(hwnd, top, strip.left, strip.top, w, h, flags).unwrap();
            Self(hwnd)
        }
    }
}

impl Drop for Ground {
    fn drop(&mut self) {
        // SAFETY: our own window.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0);
        }
    }
}

/// A Clear bar paints nothing of its own, in one piece or in groups: over a
/// black, a white and a busy picture it shows as one of no material does. A
/// colour chosen for it is there. The same for the apps' plates.
#[test]
fn a_clear_bar_paints_nothing_of_its_own() {
    use vanta_core::bar_look::{Back as On, BarLook, Glass, Plate};
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let taskbar = rect_of(shell().expect("a Windows taskbar"));
    let pointer = Pointer::keep();
    pointer.away();
    // SAFETY: a plain query.
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let strip = RECT {
        left: 0,
        right: sw,
        ..taskbar
    };
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let shown = |look: &BarLook| {
        set_look(&dir, look);
        if bar::on() {
            bar::relayout();
            bar::relook();
        } else {
            app.set_bar(true).unwrap();
        }
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && main_bar().is_some_and(|w| frame_of(&w, "Status").is_some())
            && !vanta::home::bar_apps::loading()));
        settle(&app);
        rest(&app, 300);
        grab(strip)
    };
    let (w, h) = (strip.right - strip.left, strip.bottom - strip.top);
    let apart = |a: &common::Image, b: &common::Image| {
        (0..w * h)
            .filter(|i| {
                let (a, b) = (a.rgb(i % w, i / w), b.rgb(i % w, i / w));
                a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 2)
            })
            .count()
    };
    let none = BarLook {
        back: On::None,
        ..BarLook::default()
    };
    let clear = BarLook {
        back: On::Glass(Glass::Clear),
        ..BarLook::default()
    };
    let plates = |glass: Option<Glass>| BarLook {
        plate: if glass.is_some() {
            Plate::Square
        } else {
            Plate::None
        },
        plate_glass: glass.unwrap_or_default(),
        plate_border: 0,
        plate_opacity: if glass == Some(Glass::Clear) { 0 } else { 30 },
        highlight: false,
        ..none.clone()
    };
    let tinted = BarLook {
        back_tint: Some([255, 122, 168]),
        ..clear.clone()
    };
    for ground in [Under::Plain(0), Under::Plain(255), Under::Bright] {
        vanta::home::bar_ground::use_fake(Some(ground.middle()));
        let laid = Ground::lay(&dir, strip, ground);
        for layout in ["windows", "split"] {
            set_layout(&dir, layout, false, false);
            let same = |a: &BarLook, b: &BarLook| {
                // The clock's figures may stand a part of a pixel off (some
                // 700 of their edges'); once more when it went on.
                (0..2).any(|_| {
                    let (a, b) = (shown(a), shown(b));
                    let apart = apart(&a, &b);
                    if let Ok(out) = std::env::var("VANTA_SHOTS") {
                        std::fs::write(format!("{out}/{layout}-a.bmp"), a.bmp()).unwrap();
                        std::fs::write(format!("{out}/{layout}-b.bmp"), b.bmp()).unwrap();
                    }
                    eprintln!("{layout} over {ground:?}: {apart} pixels apart");
                    apart < 1500
                })
            };
            assert!(same(&none, &clear), "the bar, {layout} over {ground:?}");
            assert!(
                same(&plates(None), &plates(Some(Glass::Clear))),
                "its plates, {layout} over {ground:?}"
            );
            let pink = apart(&shown(&clear), &shown(&tinted));
            assert!(pink > 2000, "{pink} pixels of the tint, {layout}");
        }
        drop(laid);
    }
    vanta::home::bar_ground::use_fake(None);
    set_look(&dir, &BarLook::default());
    set_layout(&dir, "windows", false, false);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    app.quit();
    app.end();
    drop(back);
}

/// What each material lets through, on a bright, a dark, a black and a white
/// picture, at the bar's whole width, in the middle and in groups
/// (`<ground>-<layout>-<material>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_material_shots
/// -- --ignored`.
#[test]
#[ignore = "takes the taskbar and writes pictures; run by hand"]
fn bar_material_shots() {
    use vanta_core::bar_look::{Back as On, Glass};
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let taskbar = rect_of(shell().expect("a Windows taskbar"));
    let pointer = Pointer::keep();
    pointer.away();
    // SAFETY: a plain query.
    let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let deep = taskbar.bottom - taskbar.top;
    let strip = RECT {
        left: 0,
        top: taskbar.bottom - deep * 3 / 2,
        right: sw,
        bottom: taskbar.bottom,
    };
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    speak("ar");
    let backs = [
        ("none", On::None, false),
        ("none-outline", On::None, true),
        ("clear", On::Glass(Glass::Clear), false),
        ("clear-outline", On::Glass(Glass::Clear), true),
        ("frosted", On::Glass(Glass::Frosted), false),
        ("liquid", On::Glass(Glass::Liquid), false),
        ("smoked", On::Glass(Glass::Smoked), false),
    ];
    let grounds = [
        ("bright", Under::Bright),
        ("dark", Under::Dark),
        ("black", Under::Plain(0)),
        ("white", Under::Plain(255)),
    ];
    for (on, ground) in grounds {
        vanta::home::bar_ground::use_fake(Some(ground.middle()));
        let laid = Ground::lay(&dir, strip, ground);
        for layout in ["windows", "centred", "split"] {
            set_layout(&dir, layout, layout == "centred", false);
            for (name, back, outline) in backs {
                let mut s = vanta_core::settings::load_settings(&dir);
                s.bar_look.lay_on(back);
                s.bar_look.outline = outline;
                vanta_core::settings::persist_settings(&dir, &s).unwrap();
                if bar::on() {
                    bar::relayout();
                    bar::relook();
                } else {
                    app.set_bar(true).unwrap();
                }
                assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
                    && main_bar().is_some_and(|w| frame_of(&w, "Status").is_some())));
                settle(&app);
                write_screen(strip, &out, &format!("{on}-{layout}-{name}"));
            }
        }
        drop(laid);
    }
    vanta::home::bar_ground::use_fake(None);
    let mut s = vanta_core::settings::load_settings(&dir);
    s.bar_look = Default::default();
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    set_layout(&dir, "windows", false, false);
    speak("en");
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    app.quit();
    app.end();
    drop(back);
}

/// S1.8's pictures (`02` §12): the bar in each look of
/// [`looks_to_show`], the apps of `bar_apps_shots` on it (System
/// Information and Character Map open, the latter in front with two
/// windows; DirectX Diagnostic Tool pinned), in Windows' own mode, in
/// English and Arabic (`<look>-<mode>-<lang>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_look_shots --
/// --ignored`.
#[test]
#[ignore = "takes the taskbar, opens apps and writes pictures; run by hand"]
fn bar_look_shots() {
    use vanta_shell::order;
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    assert!(shell().is_some(), "a Windows taskbar");
    for id in [CHARMAP, MSINFO, DXDIAG] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let pins_file = dir.join("bar-pins.json");
    order::save(&pins_file, &[DXDIAG.to_owned(), MSINFO.to_owned()]).unwrap();
    // SAFETY: plain queries.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // Two of the tallest bars' depth, at this screen's scale.
    // SAFETY: a plain query.
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as i32;
    let deep = 2 * 88 * dpi / 96;
    let strip = RECT {
        left: 0,
        top: sh - deep,
        right: sw,
        bottom: sh,
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    let mut started = vec![Command::new(MSINFO).spawn().unwrap()];
    for _ in 0..2 {
        started.push(Command::new(CHARMAP).spawn().unwrap());
    }
    assert!(
        wait_for(Duration::from_secs(30), || listed(MSINFO).len() == 1
            && listed(CHARMAP).len() == 2)
        .is_some(),
        "the apps did not open"
    );
    let pointer = Pointer::keep();
    pointer.away();
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let looks = looks_to_show();
    // An attempt: the themes only, in English.
    let attempt = std::env::var_os("VANTA_ATTEMPT").is_some();
    let langs: &[&str] = if attempt { &["en"] } else { &["en", "ar"] };
    for &lang in langs {
        speak(lang);
        set_look(&dir, &vanta_core::bar_look::BarLook::default());
        set_layout(&dir, "windows", false, false);
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()));
        // The window only for this: a bar built again for a new depth
        // leaves when its window is let go.
        {
            let w = primary_bar();
            assert!(turn_until(&app, Duration::from_secs(10), || {
                !vanta::home::bar_apps::loading()
                    && app_of(&w, CHARMAP).is_some_and(|s| s.windows == 2)
                    && app_of(&w, MSINFO).is_some_and(|s| s.windows == 1)
                    && apps_of(&w).iter().all(|s| s.icon)
            }));
            if !app_of(&w, CHARMAP).is_some_and(|s| s.front) {
                click_at(&w, middle_of(&w, CHARMAP), 0);
            }
        }
        pointer.away();
        let mut floating = false;
        for (name, look, floats) in &looks {
            if attempt && !whole_looks().iter().any(|(id, _)| id == name) {
                continue;
            }
            // Some looks only: `VANTA_ONLY=names,glow`.
            if std::env::var("VANTA_ONLY").is_ok_and(|only| !only.split(',').any(|o| o == name)) {
                continue;
            }
            if *floats != floating {
                floating = *floats;
                set_layout(&dir, "windows", floating, false);
                bar::relayout();
            }
            set_look(&dir, look);
            bar::relook();
            settle(&app);
            rest(&app, 500);
            write_screen(strip, &out, &format!("{name}-{mode}-{lang}"));
        }
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    set_look(&dir, &vanta_core::bar_look::BarLook::default());
    set_layout(&dir, "windows", false, false);
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    for id in [CHARMAP, MSINFO] {
        Opened::close(id);
    }
    assert!(
        wait_for(Duration::from_secs(10), || listed(CHARMAP).is_empty()
            && listed(MSINFO).is_empty())
        .is_some()
    );
    for mut child in started {
        let _ = child.wait();
    }
    drop(opened);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
}

/// S1.8's rows on the Aesthetics page (`02` §12): the page in each look,
/// scrolled down a window's height at a time, the preview kept in view
/// (`look-page-<look>-<n>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_look_page_shots
/// -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn bar_look_page_shots() {
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    const LOOKS: [(bool, &str); 4] = [
        (false, "en-dark"),
        (true, "ar-dark"),
        (false, "en-light"),
        (true, "ar-light"),
    ];
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // The apps' names shown too: `VANTA_NAMES=1`.
    let dir = data();
    let names = std::env::var_os("VANTA_NAMES").is_some();
    if names {
        set_look(
            &dir,
            &vanta_core::bar_look::BarLook {
                labels: vanta_core::bar_look::Labels::Always,
                ..vanta_core::bar_look::BarLook::default()
            },
        );
    }
    let ui = vanta_ui::ui::Ui::new().unwrap();
    for (arabic, name) in LOOKS {
        speak(if arabic { "ar" } else { "en" });
        let theme = if name.ends_with("light") {
            Theme::Light
        } else {
            Theme::Dark
        };
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let page = vanta::home::pages::aesthetics();
        let s = SettingsWindow::new(
            &ui,
            theme,
            direction,
            Some(common::offscreen()),
            Place {
                page,
                collapsed: false,
            },
            vanta::home::aesthetics::content(),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        let rest = || {
            let motion = std::rc::Rc::clone(ui.motion());
            ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
                .unwrap();
            ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        };
        rest();
        let frame = s.frame(page).unwrap();
        for n in 0..5 {
            frame.scroll().scroll_to((0.0, n as f32 * 420.0), false);
            rest();
            let image = common::capture(window.hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{out}/look-page-{name}-{n}.bmp"), image.bmp()).unwrap();
        }
        drop(s);
        window.close();
    }
    if names {
        set_look(&dir, &vanta_core::bar_look::BarLook::default());
    }
    speak("en");
}

/// S1.8's magnifying (`02` §12): the bar with the apps of
/// `bar_apps_shots`, magnifying on, the pointer resting over each app in
/// turn and between two (`magnify-<n>-<mode>-<lang>`), then gone
/// (`magnify-left-<mode>-<lang>`); a bar 64 deep with icons of 32 too
/// (`magnify-deep-<n>-...`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test bar bar_magnify_shots --
/// -- --ignored`.
#[test]
#[ignore = "takes the taskbar, opens apps, moves the pointer and writes pictures; run by hand"]
fn bar_magnify_shots() {
    use vanta_shell::order;
    use windows::Win32::UI::WindowsAndMessaging::{SetCursorPos, SM_CXSCREEN, WM_MOUSEMOVE};
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    assert!(shell().is_some(), "a Windows taskbar");
    for id in [CHARMAP, MSINFO, DXDIAG] {
        assert!(listed(id).is_empty(), "{id} is open: close it first");
    }
    let opened = Opened;
    let _ = std::fs::remove_dir_all(dir.join("pins"));
    let pins_file = dir.join("bar-pins.json");
    order::save(&pins_file, &[DXDIAG.to_owned(), MSINFO.to_owned()]).unwrap();
    // SAFETY: plain queries.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // SAFETY: a plain query.
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as i32;
    let strip = RECT {
        left: sw / 4,
        top: sh - 100 * dpi / 96,
        right: 3 * sw / 4,
        bottom: sh,
    };
    let mode = if bar::system_theme() == vanta_ui::tokens::Theme::Light {
        "light"
    } else {
        "dark"
    };
    let mut started = vec![Command::new(MSINFO).spawn().unwrap()];
    for _ in 0..2 {
        started.push(Command::new(CHARMAP).spawn().unwrap());
    }
    assert!(
        wait_for(Duration::from_secs(30), || listed(MSINFO).len() == 1
            && listed(CHARMAP).len() == 2)
        .is_some(),
        "the apps did not open"
    );
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let looks = [
        ("", vanta_core::bar_look::BarLook::default()),
        (
            "most-",
            vanta_core::bar_look::BarLook {
                magnify_by: 200,
                magnify_reach: 3,
                ..vanta_core::bar_look::BarLook::default()
            },
        ),
        (
            "alone-",
            vanta_core::bar_look::BarLook {
                magnify_by: 200,
                magnify_reach: 0,
                ..vanta_core::bar_look::BarLook::default()
            },
        ),
        (
            "deep-",
            vanta_core::bar_look::BarLook {
                height: 64,
                icon: 32,
                ..vanta_core::bar_look::BarLook::default()
            },
        ),
    ];
    let attempt = std::env::var_os("VANTA_ATTEMPT").is_some();
    let langs: &[&str] = if attempt { &["en"] } else { &["en", "ar"] };
    for &lang in langs {
        speak(lang);
        for (name, look) in &looks {
            set_look(
                &dir,
                &vanta_core::bar_look::BarLook {
                    magnify: true,
                    ..look.clone()
                },
            );
            app.set_bar(true).unwrap();
            assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
                && bar::screens() == screens()));
            {
                let w = primary_bar();
                assert!(turn_until(&app, Duration::from_secs(10), || {
                    !vanta::home::bar_apps::loading()
                        && app_of(&w, CHARMAP).is_some_and(|s| s.windows == 2)
                        && app_of(&w, MSINFO).is_some_and(|s| s.windows == 1)
                        && apps_of(&w).iter().all(|s| s.icon)
                }));
                if !app_of(&w, CHARMAP).is_some_and(|s| s.front) {
                    click_at(&w, middle_of(&w, CHARMAP), 0);
                }
                pointer.away();
                rest(&app, 600);
                write_screen(strip, &out, &format!("magnify-{name}rest-{mode}-{lang}"));
                let mut apps = apps_of(&w);
                apps.sort_by(|a, b| a.frame.x.total_cmp(&b.frame.x));
                let mut spots: Vec<(f32, f32)> = apps.iter().map(|a| middle(a.frame)).collect();
                // Between the first two.
                if apps.len() > 1 {
                    let (a, b) = (middle(apps[0].frame), middle(apps[1].frame));
                    spots.insert(1, ((a.0 + b.0) / 2.0, a.1));
                }
                for (n, at) in spots.into_iter().enumerate() {
                    let (x, y) = on_screen(&w, at);
                    // SAFETY: a plain call on the pointer, put back when
                    // `pointer` goes.
                    unsafe { SetCursorPos(x, y).unwrap() };
                    mouse(&w, WM_MOUSEMOVE, 0, at);
                    rest(&app, 500);
                    write_screen(strip, &out, &format!("magnify-{name}{n}-{mode}-{lang}"));
                }
                pointer.away();
                rest(&app, 600);
                write_screen(strip, &out, &format!("magnify-{name}left-{mode}-{lang}"));
            }
            app.set_bar(false).unwrap();
            assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
                && bar::screens() == 0));
        }
    }
    set_look(&dir, &vanta_core::bar_look::BarLook::default());
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    for id in [CHARMAP, MSINFO] {
        Opened::close(id);
    }
    assert!(
        wait_for(Duration::from_secs(10), || listed(CHARMAP).is_empty()
            && listed(MSINFO).is_empty())
        .is_some()
    );
    for mut child in started {
        let _ = child.wait();
    }
    drop(opened);
    drop(pointer);
    drop(back);
    assert!(!ghosted());
    let _ = std::fs::remove_file(&pins_file);
    let _ = std::fs::remove_dir_all(dir.join("pins"));
}

// -------------------------------------------------- hiding (S1.8)

/// The main screen's bar's window's place, physical pixels.
fn main_rect() -> Option<RECT> {
    main_bar_anywhere().and_then(|w| w.hwnd()).map(rect_of)
}

/// What is left of the main screen's bar's window: all of it, or the
/// pixels a hidden one keeps along the edge.
fn main_left() -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, RGN_ERROR};
    let hwnd = main_bar_anywhere()?.hwnd()?;
    let (all, mut left) = (rect_of(hwnd), RECT::default());
    // SAFETY: a window of this thread; `left` is ours.
    if unsafe { GetWindowRgnBox(hwnd, &mut left) } == RGN_ERROR {
        return Some(all);
    }
    Some(RECT {
        left: all.left + left.left,
        top: all.top + left.top,
        right: all.left + left.right,
        bottom: all.top + left.bottom,
    })
}

/// Whether the main screen's bar is hidden: another screen's comes out by
/// its own edge.
fn main_hidden() -> bool {
    let main = main_bar_anywhere().and_then(|w| w.hwnd());
    let at = bar::windows().iter().position(|w| w.hwnd() == main);
    at.and_then(|i| bar::hidden().get(i).copied())
        .expect("a bar on the main screen that hides")
}

/// Every bar's window is on one screen, all of it: past its edge it would
/// lie over the screen beside it.
fn on_their_screens() -> bool {
    let screens = monitors();
    bar::windows().iter().filter_map(|w| w.hwnd()).all(|hwnd| {
        let r = rect_of(hwnd);
        screens.iter().any(|(_, s)| {
            r.left >= s.left && r.top >= s.top && r.right <= s.right && r.bottom <= s.bottom
        })
    })
}

/// `04` S1.8's hiding on this screen: always, the bar keeps no strip of
/// the screen, slides off its edge but for two pixels, comes back when the
/// pointer touches them and hides again after it leaves; smart, it hides
/// only while the window in front reaches under it, and comes back when
/// that window moves away.
#[test]
fn the_bar_hides_as_the_look_says() {
    use vanta_core::bar_look::{BarLook, Hide};
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WM_MOUSEMOVE,
    };
    // Windows' "the pointer left", as the bar takes it.
    const WM_MOUSELEAVE: u32 = 0x02A3;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    // SAFETY: a plain query.
    let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    set_look(
        &dir,
        &BarLook {
            hide: Hide::Always,
            ..BarLook::default()
        },
    );
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    // Always: no strip kept; hidden after a moment, two pixels left.
    assert_eq!(work_area().bottom, sh, "a hiding bar keeps no strip");
    let resting = main_rect().unwrap();
    assert_eq!(resting.bottom, sh);
    assert!(turn_until(&app, Duration::from_secs(3), || bar::hidden()
        .iter()
        .all(|&h| h)
        && main_left()
            .is_some_and(|r| (r.top, r.bottom) == (sh - 2, sh))));
    assert!(on_their_screens(), "a hidden bar's window past its edge");
    // The pointer on those pixels: back at once.
    let w = main_bar_anywhere().unwrap();
    let edge = (w.size().0 / 2.0, w.size().1 - 1.0);
    // The real pointer there too: Windows says when it leaves.
    let (x, y) = on_screen(&w, edge);
    Pointer::screen(x, y);
    mouse(&w, WM_MOUSEMOVE, 0, edge);
    assert!(turn_until(&app, Duration::from_secs(1), || {
        !main_hidden() && main_rect() == Some(resting) && main_left() == Some(resting)
    }));
    // Still over it a while later: it stays.
    mouse(&w, WM_MOUSEMOVE, 0, edge);
    rest(&app, 600);
    assert!(!main_hidden());
    // Gone: hidden again.
    pointer.away();
    // SAFETY: a message to this thread's window.
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::SendMessageW(
            w.hwnd().unwrap(),
            WM_MOUSELEAVE,
            None,
            None,
        );
    }
    let left = Instant::now();
    assert!(turn_until(&app, Duration::from_secs(3), || bar::hidden()
        .iter()
        .all(|&h| h)));
    assert!(
        left.elapsed() >= Duration::from_millis(250),
        "it waits first"
    );
    // A file carried to it: Windows tells of no pointer meanwhile.
    let hwnd = w.hwnd().unwrap().0 as isize;
    bar::carried_over(hwnd, true);
    assert!(turn_until(&app, Duration::from_secs(1), || !main_hidden()));
    bar::carried_over(hwnd, false);
    assert!(turn_until(&app, Duration::from_secs(3), || bar::hidden()
        .iter()
        .all(|&h| h)));
    drop(w);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));

    // Smart: a window of an app the bar shows, in front.
    set_look(
        &dir,
        &BarLook {
            hide: Hide::Smart,
            ..BarLook::default()
        },
    );
    let apps = Windowed::open(&[("smart", 1)]);
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && windows_of(&apps.ids[0]).len() == 1));
    let hwnd = windows_of(&apps.ids[0])[0];
    let place = |y: i32| {
        // SAFETY: a window of the test's own program.
        unsafe {
            SetWindowPos(
                HWND(hwnd as *mut _),
                None,
                200,
                y,
                600,
                400,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
    };
    place(100);
    // In front (as it opened, or from its button: a click on the button
    // of the window in front would minimise it).
    if !turn_until(&app, Duration::from_secs(2), || foreground() == hwnd) {
        let w = main_bar().unwrap();
        click_at(&w, middle_of(&w, &apps.ids[0]), 0);
    }
    assert!(turn_until(&app, Duration::from_secs(5), || foreground() == hwnd));
    assert!(
        turn_until(&app, Duration::from_secs(3), || bar::hidden()
            .iter()
            .all(|&h| !h)
            && main_rect() == Some(resting)),
        "clear of the bar: shown"
    );
    // Moved down into the bar's place: hidden.
    place(sh - 400 + 10);
    assert!(turn_until(&app, Duration::from_secs(3), main_hidden));
    // And away again: back.
    place(100);
    assert!(turn_until(&app, Duration::from_secs(3), || bar::hidden()
        .iter()
        .all(|&h| !h)
        && main_rect() == Some(resting)));
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    drop(apps);
    set_look(&dir, &BarLook::default());
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

// ---------------------------------------------- full screen (S1.10)

/// A copy of the window program, `name`, whose one window fills the main
/// screen as `how` says (`full`, `exclusive`); ended when dropped.
fn filling(name: &str, how: &str) -> Windowed {
    let dir = scratch("bar-previews");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(format!("{name}.exe"));
    assert!(
        listed_program(&exe).is_empty(),
        "{} runs: end it first",
        exe.display()
    );
    std::fs::copy(window_program(), &exe).unwrap();
    let child = Command::new(&exe)
        .arg(name)
        .arg(FILLS[0])
        .arg(how)
        .spawn()
        .unwrap();
    Windowed {
        children: vec![child],
        ids: vec![vanta_shell::tracker::normalize_id(&exe.to_string_lossy())],
    }
}

/// The main screen's bar, where it is now (hidden off its edge too).
fn main_bar_anywhere() -> Option<vanta_ui::Window> {
    use windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
    // SAFETY: plain queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    bar::windows().into_iter().find(|win| {
        win.hwnd().is_some_and(|hwnd| {
            let r = rect_of(hwnd);
            r.left < w / 2 && w / 2 < r.right && r.top < h && r.bottom > 0
        })
    })
}

/// A move of the pointer by nothing: the test had the last input, so
/// Windows lets it bring a window forward as it lets the user's click.
fn nudge() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    };
    // SAFETY: one input event that lives through the call.
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

fn title(hwnd: isize) -> String {
    let mut text = [0u16; 256];
    // SAFETY: a window of an app the test opened; the buffer lives through
    // the call.
    let n = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(HWND(hwnd as *mut _), &mut text)
    };
    String::from_utf16_lossy(&text[..n.max(0) as usize])
}

/// `04` S1.10 on this screen: the bar hides while the window in front fills
/// its screen (a borderless window as a game's or a video's, one that goes
/// full screen in place as a browser's, DXGI's exclusive full screen) and
/// comes back when another comes to the front, it is minimised, it leaves
/// full screen or it closes; never taking the focus, never shown over it
/// (an app asking for attention, a bar made then), its strip kept as
/// Windows' taskbar keeps its own, and a bar that hides told by Windows
/// too. An app's windows showing over it go with it at once, a press on it
/// is let go of, and a maximised window does not hide it.
#[test]
fn the_bar_hides_for_a_window_that_fills_its_screen() {
    use vanta_core::bar_look::{BarLook, Hide};
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowLongPtrW, SetWindowPos, GWL_STYLE, SM_CXSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOZORDER, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WS_OVERLAPPEDWINDOW, WS_POPUP,
        WS_VISIBLE,
    };
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    // SAFETY: plain queries.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &BarLook::default());
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let on = |on: bool| {
        app.set_bar(on).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            if on {
                bar::taken() && bar::screens() == screens()
            } else {
                !bar::taken() && bar::screens() == 0
            }
        }));
    };
    on(true);
    let main = || main_bar_anywhere().and_then(|w| w.hwnd());
    let shown = || main_bar_anywhere().is_some_and(|w| w.visible());
    let others_shown = || {
        bar::windows()
            .iter()
            .filter(|w| w.hwnd() != main())
            .all(vanta_ui::Window::visible)
    };
    let bar_in_front = || {
        bar::windows()
            .iter()
            .any(|w| w.hwnd().is_some_and(|h| h.0 as isize == foreground()))
    };
    // What the bar would find if it looked now.
    let filled = || {
        let now = (vanta::home::bar_full::filled(), foreground());
        format!("{now:?} {:?}", rect_of(HWND(now.1 as *mut _)))
    };
    let front = |hwnd: isize| {
        (0..5).any(|_| {
            nudge();
            vanta_shell::launcher::activate(&[hwnd]);
            turn_until(&app, Duration::from_secs(1), || foreground() == hwnd)
        })
    };
    let listed_one = |apps: &Windowed| {
        assert!(turn_until(&app, Duration::from_secs(10), || windows_of(
            &apps.ids[0]
        )
        .len()
            == 1));
        windows_of(&apps.ids[0])[0]
    };
    // Its strip, once Windows has given it.
    assert!(turn_until(&app, Duration::from_secs(5), || work_area()
        .bottom
        < sh));
    let strip = work_area();
    assert!(shown());

    // A borderless window filling the screen in front, as a game's or a
    // video's: hidden at once, the other screens' bars not, its strip
    // kept, the focus left where it is.
    let game = filling("full-game", "full");
    let g = listed_one(&game);
    assert!(front(g));
    let hid = turn_for(&app, Duration::from_secs(2), || !shown());
    assert!(
        hid.is_some(),
        "hidden behind a window filling its screen: {}",
        filled()
    );
    assert!(others_shown());
    assert_eq!(foreground(), g, "it took no focus");
    assert!(!bar_in_front());
    assert_eq!(work_area(), strip, "its strip kept");
    rest(&app, 300);
    assert!(!shown());

    // Another window in front: back; the full one again: hidden.
    let other = Windowed::open(&[("full-other", 1)]);
    let o = listed_one(&other);
    assert!(front(o));
    assert!(
        turn_until(&app, Duration::from_secs(2), shown),
        "back when another window is in front"
    );
    assert_eq!(foreground(), o, "it took no focus");
    // An app's windows showing over the bar go with it (the pointer
    // resting on its button as the full one comes forward).
    let w = main_bar_anywhere().unwrap();
    let previews = vanta::home::bar_apps::previews(&w).expect("the bar's previews");
    assert!(turn_until(&app, Duration::from_secs(10), || app_of(
        &w,
        &other.ids[0]
    )
    .is_some()));
    pointer.to(&w, middle_of(&w, &other.ids[0]));
    assert!(
        turn_until(&app, Duration::from_secs(3), || previews
            .showing()
            .is_some()),
        "its windows show"
    );
    assert!(front(g));
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    assert!(
        previews.showing().is_none(),
        "they go with the bar, not after the pointer leaves"
    );
    pointer.away();
    drop((w, previews));
    // Minimised: back; restored in front: hidden; closed: back.
    vanta_shell::launcher::minimize(&[g]);
    assert!(
        turn_until(&app, Duration::from_secs(2), shown),
        "back when it is minimised"
    );
    assert!(front(g));
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    // Closed within a tenth of a second of coming back, Windows tells of it
    // after it is gone, and then no more of the next one.
    rest(&app, 500);
    drop(game);
    assert!(
        turn_until(&app, Duration::from_secs(2), shown),
        "back when it closes"
    );
    assert!(!bar_in_front());

    // The window in front going full screen in place, as a browser's
    // (F11) or a video player's: no other comes forward.
    let video = Windowed::open(&[("full-video", 1)]);
    let v = listed_one(&video);
    let full = |on: bool| {
        let (style, x, y, w, h) = if on {
            (WS_POPUP | WS_VISIBLE, 0, 0, sw, sh)
        } else {
            (WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 100, 640, 400)
        };
        // SAFETY: a window of an app the test opened.
        unsafe {
            SetWindowLongPtrW(HWND(v as *mut _), GWL_STYLE, style.0 as isize);
            SetWindowPos(
                HWND(v as *mut _),
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .unwrap();
        }
    };
    let maximise = |on: bool| {
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MAXIMIZE, SW_RESTORE};
        // SAFETY: a window of an app the test opened.
        unsafe {
            let _ = ShowWindow(HWND(v as *mut _), if on { SW_MAXIMIZE } else { SW_RESTORE });
        }
    };
    assert!(front(v));
    assert!(turn_until(&app, Duration::from_secs(2), shown));
    // Maximised is not full screen: it stays.
    maximise(true);
    rest(&app, 500);
    assert!(shown(), "a maximised window does not hide it");
    maximise(false);
    full(true);
    assert!(
        turn_until(&app, Duration::from_secs(2), || !shown()),
        "hidden when the window in front goes full screen: {}",
        filled()
    );
    full(false);
    assert!(
        turn_until(&app, Duration::from_secs(2), shown),
        "back when it leaves full screen"
    );
    // A press on the bar as the window in front goes full screen: let go
    // of, so the button coming up later clicks nothing over it.
    let w = main_bar_anywhere().unwrap();
    let at = middle_of(&w, &other.ids[0]);
    let capture = || {
        // SAFETY: a plain query on this thread.
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }
    };
    mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, at);
    rest(&app, 50);
    assert_eq!(Some(capture()), w.hwnd(), "pressed, it holds the pointer");
    full(true);
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    assert_ne!(Some(capture()), w.hwnd(), "let go of when it hides");
    mouse(&w, WM_LBUTTONUP, 0, at);
    rest(&app, 500);
    assert_eq!(foreground(), v, "the press let go of clicked nothing");
    full(false);
    assert!(turn_until(&app, Duration::from_secs(2), shown));
    drop(w);

    // A bar that hides keeps no strip, and Windows tells it too.
    on(false);
    set_look(
        &dir,
        &BarLook {
            hide: Hide::Always,
            ..BarLook::default()
        },
    );
    on(true);
    assert_eq!(work_area().bottom, sh, "a hiding bar keeps no strip");
    assert!(front(v));
    // Maximised over the whole screen (no strip), still not full screen.
    maximise(true);
    rest(&app, 500);
    assert!(shown(), "a maximised window does not hide it");
    maximise(false);
    // Brought out by the pointer, hidden as the window in front goes full
    // screen, the pointer gone meanwhile: back, it slides off again.
    assert!(turn_until(&app, Duration::from_secs(3), || bar::hidden()
        .iter()
        .all(|&h| h)));
    let w = main_bar_anywhere().unwrap();
    let edge = (w.size().0 / 2.0, w.size().1 - 1.0);
    let (x, y) = on_screen(&w, edge);
    Pointer::screen(x, y);
    mouse(&w, WM_MOUSEMOVE, 0, edge);
    assert!(turn_until(&app, Duration::from_secs(1), || !main_hidden()));
    full(true);
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    pointer.away();
    rest(&app, 300);
    full(false);
    assert!(turn_until(&app, Duration::from_secs(2), shown));
    assert!(
        turn_until(&app, Duration::from_secs(3), || bar::hidden()
            .iter()
            .all(|&h| h)),
        "the pointer gone, it slides off again"
    );
    drop(w);
    // An app asking for attention brings it out, but not over a full
    // screen.
    full(true);
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    flash(o, 3);
    rest(&app, 800);
    assert!(!shown(), "not over a window filling its screen");
    full(false);
    assert!(turn_until(&app, Duration::from_secs(2), shown));

    // Made while a window fills the screen: never shown.
    full(true);
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    on(false);
    set_look(&dir, &BarLook::default());
    app.set_bar(true).unwrap();
    let mut ever = false;
    assert!(turn_until(&app, Duration::from_secs(10), || {
        ever |= shown();
        bar::taken() && bar::screens() == screens()
    }));
    let at = Instant::now();
    while at.elapsed() < Duration::from_millis(500) {
        app.turn(Duration::from_millis(10)).unwrap();
        ever |= shown();
    }
    assert!(!ever, "a bar made over a full screen never shows");
    // Windows tells it nothing of a full screen that began before it, and
    // the news of its first second is over: only the window's own move can
    // bring it back.
    rest(&app, 2000);
    full(false);
    assert!(
        turn_until(&app, Duration::from_secs(2), shown),
        "back when that window leaves full screen"
    );

    // DXGI's exclusive full screen, as a game's: hidden while it is in
    // front, back when it closes.
    let excl = filling("full-exclusive", "exclusive");
    let e = listed_one(&excl);
    assert!(front(e));
    assert!(
        turn_until(&app, Duration::from_secs(5), || title(e)
            .ends_with(" exclusive")),
        "DXGI's exclusive full screen: {}",
        title(e)
    );
    assert!(turn_until(&app, Duration::from_secs(2), || !shown()));
    rest(&app, 500);
    assert!(!shown());
    assert!(!bar_in_front());
    drop(excl);
    assert!(turn_until(&app, Duration::from_secs(3), shown));

    on(false);
    drop(video);
    drop(other);
    set_look(&dir, &BarLook::default());
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// The top-level windows that show and whose title holds `part` (Chrome
/// wraps its own in direction marks).
fn shown_windows_titled(part: &str) -> Vec<isize> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
    struct Found(String, Vec<isize>);
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Found` below, alive through the walk.
        let found = unsafe { &mut *(data.0 as *mut Found) };
        // SAFETY: a plain query.
        if unsafe { IsWindowVisible(hwnd) }.as_bool()
            && title(hwnd.0 as isize).contains(found.0.as_str())
        {
            found.1.push(hwnd.0 as isize);
        }
        true.into()
    }
    let mut found = Found(part.to_owned(), Vec::new());
    // SAFETY: `found` outlives the walk.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(std::ptr::addr_of_mut!(found) as isize));
    }
    found.1
}

/// `04` S1.10's matrix with a real browser: Chrome on a profile of its own
/// in the lab (`VANTA_BROWSER_PROFILE`, never the user's), maximised (the
/// bar stays), full screen by F11 in place (hidden) and back (shown):
/// `VANTA_BROWSER_PROFILE=<dir> cargo test -p vanta --test bar
/// bar_full_browser -- --ignored`.
#[test]
#[ignore = "opens Chrome on a lab profile; run by hand"]
fn bar_full_browser() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F11,
    };
    const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
    let profile = PathBuf::from(std::env::var_os("VANTA_BROWSER_PROFILE").expect("a lab profile"));
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &vanta_core::bar_look::BarLook::default());
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    let shown = || main_bar_anywhere().is_some_and(|w| w.visible());
    let mut chrome = Command::new(CHROME)
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--start-maximized",
            "data:text/html,<title>VANTA S1.10 probe</title><body style='background:%232F6FDE'>",
        ])
        .spawn()
        .unwrap();
    // Ended however the test ends.
    struct Closes;
    impl Drop for Closes {
        fn drop(&mut self) {
            for hwnd in shown_windows_titled("VANTA S1.10 probe") {
                let mut pid = 0;
                // SAFETY: a plain query.
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                        HWND(hwnd as *mut _),
                        Some(&mut pid),
                    )
                };
                let _ = Command::new("taskkill")
                    .args(["/T", "/F", "/PID", &pid.to_string()])
                    .stdout(Stdio::null())
                    .status();
            }
        }
    }
    let closes = Closes;
    // Chrome hands over to a browser process of its own: its window is
    // known by its page's title.
    assert!(turn_until(&app, Duration::from_secs(20), || {
        !shown_windows_titled("VANTA S1.10 probe").is_empty()
    }));
    let c = shown_windows_titled("VANTA S1.10 probe")[0];
    nudge();
    vanta_shell::launcher::activate(&[c]);
    assert!(turn_until(&app, Duration::from_secs(5), || foreground() == c));
    rest(&app, 1000);
    assert!(shown(), "Chrome maximised: the bar stays");
    let f11 = || {
        assert_eq!(foreground(), c, "F11 goes to Chrome only");
        let key = |up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F11,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        };
        // SAFETY: two key events for the window in front, Chrome's.
        unsafe {
            SendInput(
                &[key(false), key(true)],
                std::mem::size_of::<INPUT>() as i32,
            )
        };
    };
    f11();
    let hid = turn_for(&app, Duration::from_secs(3), || !shown());
    assert!(hid.is_some(), "Chrome full screen: hidden");
    eprintln!("hidden {hid:?} after F11");
    rest(&app, 1000);
    assert!(!shown());
    f11();
    let back_in = turn_for(&app, Duration::from_secs(3), shown);
    assert!(back_in.is_some(), "Chrome out of full screen: back");
    eprintln!("back {back_in:?} after F11");
    drop(closes);
    let _ = chrome.wait();
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

// ------------------------------------------- the look's page (S1.8)

/// `04` S1.8's done-when: a part changed on the Aesthetics page reaches the
/// real bar and the page's preview in the key's own callback, before
/// anything else runs: a theme and the mark (restyled where they are), the
/// gap (built again) and the names (wider buttons once laid out).
#[test]
fn the_page_s_look_reaches_the_bar_and_its_preview_at_once() {
    use vanta::home::bar_parts;
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_core::bar_look::{BarLook, Labels};
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::widgets::Role;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    const VK_RIGHT: u16 = 0x27;
    const VK_DOWN: u16 = 0x28;
    const VK_END: u16 = 0x23;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &BarLook::default());
    speak("en");
    let apps = Windowed::open(&[("look", 1)]);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()
        && windows_of(&apps.ids[0]).len() == 1));
    let ui = app.ui().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: vanta::home::pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    let window = s.window().clone();
    window.show(false);
    rest(&app, 500);
    let saved = || vanta_core::settings::load_settings(&dir).bar_look.clamped();
    // The control named `name` with `role` (or the one after it), focused,
    // takes `vk`: what is saved then, before the loop turns again.
    let press = |role: Role, name: &str, next: bool, vk: u16| -> BarLook {
        let elements = s.view().snapshot().unwrap().elements;
        let at = elements
            .iter()
            .position(|e| e.access.role == role && e.access.name == vanta::i18n::tr(name))
            .unwrap_or_else(|| panic!("no {name}"));
        let node = elements[at + usize::from(next)].access.node;
        window.focus(Some(node), Some(true));
        let hwnd = window.hwnd().unwrap();
        for (msg, l) in [(WM_KEYDOWN, 1), (WM_KEYUP, 1 | (3 << 30))] {
            // SAFETY: a message to this thread's window, handled before
            // the call returns.
            unsafe { SendMessageW(hwnd, msg, Some(WPARAM(usize::from(vk))), Some(LPARAM(l))) };
        }
        saved()
    };
    let at_once = |what: &str, before: &BarLook, now: &BarLook| {
        assert_ne!(before, now, "{what}: nothing saved");
        assert_eq!(&bar_parts::current(), now, "{what}: the bar");
        assert_eq!(
            vanta::home::aesthetics::preview_look().as_ref(),
            Some(now),
            "{what}: the preview"
        );
    };
    let before = saved();
    let now = press(Role::ComboBox, "Material", false, VK_DOWN);
    at_once("material", &before, &now);
    let before = now;
    let now = press(Role::ComboBox, "Mark", false, VK_DOWN);
    at_once("mark", &before, &now);
    let before = now;
    let now = press(Role::Slider, "Gap", false, VK_RIGHT);
    assert_eq!(now.gap, before.gap + 1);
    at_once("gap", &before, &now);
    assert!(turn_until(&app, Duration::from_secs(5), || bar::screens() == screens()));
    let before = now;
    let now = press(Role::RadioGroup, "Names", true, VK_END);
    assert_eq!(now.labels, Labels::Always);
    at_once("names", &before, &now);
    // Laid out: the app's button holds its name.
    let slot = bar_parts::Metrics::of(&now).slot;
    assert!(turn_until(&app, Duration::from_secs(2), || {
        bar::windows()
            .iter()
            .any(|w| app_of(w, &apps.ids[0]).is_some_and(|a| a.frame.w > slot + NAME_ROOM))
    }));
    drop(s);
    window.close();
    drop(ui);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    drop(apps);
    set_look(&dir, &BarLook::default());
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// "Also on the VANTA bar" (`04` S6): the theme lies behind the bar while
/// it is on, and the bar has its own look again once it is off.
#[test]
fn a_theme_lies_behind_the_bar_only_when_asked() {
    use vanta::home::theme::{self, Place};
    use vanta_core::theme::Themes;
    let _only = common::exclusive();
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    let pointer = Pointer::keep();
    pointer.away();
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &vanta_core::bar_look::BarLook::default());
    samples::theme(&dir, "cobalt");
    let choose = |on_bar| {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.themes = Themes {
            current: Some("cobalt".into()),
            on_bar,
        };
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        s.themes
    };
    let first = choose(false);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()));
    let ui = app.ui().unwrap();
    let behind = || {
        let on = |s: &&(Place, _)| s.0 == Place::Bar;
        theme::probe().scrims.iter().filter(on).count()
    };
    theme::follow(&ui, &first).unwrap();
    rest(&app, 500);
    assert_eq!(behind(), 0, "{:?}", theme::probe());
    theme::follow(&ui, &choose(true)).unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(5), || behind() == screens()),
        "{:?}",
        theme::probe()
    );
    theme::follow(&ui, &choose(false)).unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(5), || behind() == 0),
        "{:?}",
        theme::probe()
    );
    drop(ui);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    app.quit();
    app.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// At least this much of a name beside an icon, DIPs.
const NAME_ROOM: f32 = 20.0;

/// A select on a page that scrolls takes Down, Up, Home and End while it
/// has the focus, before the page's scroll view (which once took them and
/// scrolled the page instead); the page scrolls with them from elsewhere.
#[test]
fn a_page_s_select_takes_the_arrows_before_its_scroll() {
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_core::bar_look::BarLook;
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::widgets::Role;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    const VK_END: u16 = 0x23;
    const VK_HOME: u16 = 0x24;
    const VK_DOWN: u16 = 0x28;
    let _only = common::exclusive();
    let dir = data();
    set_look(&dir, &BarLook::default());
    speak("en");
    let ui = vanta_ui::ui::Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: vanta::home::pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    let window = s.window().clone();
    window.show(false);
    ui.run_until(|| false, Duration::from_millis(500)).unwrap();
    let find = |role: Role, name: &str| {
        s.view()
            .snapshot()
            .unwrap()
            .elements
            .into_iter()
            .find(|e| e.access.role == role && e.access.name == name)
            .map(|e| e.access)
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let press = |vk: u16| {
        let hwnd = window.hwnd().unwrap();
        for (msg, l) in [(WM_KEYDOWN, 1), (WM_KEYUP, 1 | (3 << 30))] {
            // SAFETY: a message to this thread's window, handled before
            // the call returns.
            unsafe { SendMessageW(hwnd, msg, Some(WPARAM(usize::from(vk))), Some(LPARAM(l))) };
        }
    };
    let scrolled = || {
        s.view()
            .snapshot()
            .unwrap()
            .elements
            .into_iter()
            .find(|e| e.access.role == Role::Pane && e.access.name == "Aesthetics")
            .and_then(|e| e.access.range)
            .expect("the page scrolls")
    };
    let page = scrolled();
    assert!(page.max > 0.0, "the page has room to scroll");
    let chosen = || find(Role::ComboBox, "Mark").value;
    let first = chosen();
    window.focus(Some(find(Role::ComboBox, "Mark").node), Some(true));
    press(VK_END);
    let last = chosen();
    assert_ne!(last, first);
    press(VK_HOME);
    press(VK_DOWN);
    assert_ne!(chosen(), last);
    press(VK_HOME);
    assert_eq!(chosen(), first, "Home is the first again");
    assert_eq!(scrolled().value, page.value, "the page stayed");
    // From a switch, which takes no arrows, End scrolls the page down.
    let switch = find(Role::Switch, vanta::i18n::tr("VANTA bar"));
    window.focus(Some(switch.node), Some(true));
    press(VK_END);
    ui.run_until(|| false, Duration::from_millis(600)).unwrap();
    assert!(scrolled().value > page.value, "the page scrolled");
    drop(s);
    window.close();
    set_look(&dir, &BarLook::default());
}

/// S1.8's done-when for hiding and magnifying: the page's preview hides
/// its bar as the look says, brings it back while the pointer is where it
/// rests and lets it go after the bars' delay, and magnifies the apps
/// round the pointer, as the bars do.
#[test]
fn the_page_s_preview_hides_and_magnifies_as_the_bars_do() {
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_core::bar_look::{BarLook, Hide};
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::widgets::Role;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        PeekMessageW, SendMessageW, MSG, PM_REMOVE, WM_MOUSEMOVE,
    };
    let _only = common::exclusive();
    let dir = data();
    set_look(
        &dir,
        &BarLook {
            hide: Hide::Always,
            magnify: true,
            ..BarLook::default()
        },
    );
    speak("en");
    let ui = vanta_ui::ui::Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: vanta::home::pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    let window = s.window().clone();
    window.show(false);
    ui.run_until(|| false, Duration::from_millis(500)).unwrap();
    let preview = vanta::home::aesthetics::preview().expect("the page's preview");
    assert!(preview.hidden(), "a hidden bar is hidden at once");
    let stage = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .into_iter()
        .find(|e| e.access.role == Role::Group && e.access.name == "Desktop preview")
        .map(|e| e.access.node)
        .expect("the stage");
    let origin = s.view().with_tree(|t| t.absolute(stage)).unwrap();
    let hwnd = window.hwnd().unwrap();
    let scale = window.scale();
    let point = |(x, y): (f32, f32)| {
        let x = ((origin.x + x) * scale).round() as i32;
        let y = ((origin.y + y) * scale).round() as i32;
        let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
        // SAFETY: a message to this thread's window, handled before the
        // call returns; then the WM_MOUSELEAVE Windows posts at once (the
        // real pointer is elsewhere) taken off the queue.
        unsafe {
            SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(LPARAM(at)));
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd), 0x02A3, 0x02A3, PM_REMOVE).as_bool() {}
        }
    };
    // The pointer where the bar rests, over the app in front.
    let front = preview.app_at(2).expect("five apps");
    point(front);
    assert!(!preview.hidden(), "back with the pointer where it rests");
    let scales = preview.scales();
    assert!(
        scales[2] > 1.5 && scales[1] > scales[0] && scales[2] > scales[1] && scales[0] > 1.0,
        "{scales:?}"
    );
    assert!(
        (scales[1] - scales[3]).abs() < 1e-3,
        "both sides alike: {scales:?}"
    );
    // Up onto the desktop: it stays, then leaves after the delay, its
    // icons at rest.
    point((front.0, 20.0));
    assert!(!preview.hidden(), "not before the delay");
    assert!(preview.scales().iter().all(|s| *s == 1.0));
    ui.run_until(|| preview.hidden(), Duration::from_secs(2))
        .unwrap();
    assert!(preview.hidden(), "hidden after the delay");
    drop(s);
    window.close();
    set_look(&dir, &BarLook::default());
}

/// Windows' "Animate windows when minimizing and maximizing" for this
/// session only (not written to the profile), put back when dropped.
struct MinAnimate(bool);

impl MinAnimate {
    fn set(on: bool) -> Self {
        let before = vanta_shell::tracker::min_animate();
        Self::write(on);
        Self(before)
    }

    fn write(on: bool) {
        use windows::Win32::UI::WindowsAndMessaging::{
            ANIMATIONINFO, SPIF_SENDCHANGE, SPI_SETANIMATION,
        };
        let mut info = ANIMATIONINFO {
            cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32,
            iMinAnimate: i32::from(on),
        };
        // SAFETY: `info` has its size set and lives for the call.
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_SETANIMATION,
                info.cbSize,
                Some((&raw mut info).cast()),
                SPIF_SENDCHANGE,
            );
        }
    }
}

impl Drop for MinAnimate {
    fn drop(&mut self) {
        Self::write(self.0);
    }
}

/// `hwnd` flashes its button `count` times, then stays lit until it comes
/// to the front, as an app asking for attention does.
fn flash(hwnd: isize, count: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY,
    };
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: HWND(hwnd as *mut _),
        dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        uCount: count,
        dwTimeout: 0,
    };
    // SAFETY: a window of an app the test opened; `info` lives for the call.
    let _ = unsafe { FlashWindowEx(&info) };
}

/// S1.9's done-when on this screen: the marks grow and shrink, an app
/// asking for attention lights and lengthens its mark until it comes
/// forward, and a window minimised goes into its button and comes back out
/// of it, Windows' way and the genie's; Windows' transitions are off for
/// the bar's windows only while the effect is on, and given back.
#[test]
fn the_bar_s_apps_move_as_windows_11_s_taskbar_does() {
    use vanta::home::{bar_flight, bar_motion, bar_parts};
    use vanta_core::bar_look::{BarLook, Minimise};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &BarLook::default());
    let animate = MinAnimate::set(true);
    let apps = Windowed::open(&[("move-a", 1), ("move-b", 1)]);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    let (ida, idb) = (apps.ids[0].clone(), apps.ids[1].clone());
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()
        && windows_of(&ida).len() == 1
        && windows_of(&idb).len() == 1));
    let w = primary_bar();
    let (a, b) = (windows_of(&ida)[0], windows_of(&idb)[0]);
    let look = bar_parts::current();
    let plate = bar_parts::Metrics::of(&look).plate;

    // The app in front has the long mark, the other the short one.
    vanta_shell::launcher::activate(&[b]);
    assert!(
        turn_until(&app, Duration::from_secs(5), || {
            app_of(&w, &idb)
                .is_some_and(|s| s.front && s.mark == Some(bar_parts::mark_size(&look, true)))
                && app_of(&w, &ida)
                    .is_some_and(|s| s.mark == Some(bar_parts::mark_size(&look, false)))
        }),
        "{:?}",
        apps_of(&w)
    );

    // An app asks for attention: its plate lights and its mark is long
    // until it comes forward.
    flash(a, 3);
    let asking = bar_motion::asking_mark(bar_parts::mark_size(&look, true), plate);
    assert!(
        turn_until(&app, Duration::from_secs(3), || app_of(&w, &ida)
            .is_some_and(|s| s.asking && s.mark == Some(asking))),
        "{:?}",
        app_of(&w, &ida)
    );
    vanta_shell::launcher::activate(&[a]);
    assert!(turn_until(&app, Duration::from_secs(3), || app_of(
        &w, &ida
    )
    .is_some_and(|s| !s.asking && s.front)));

    // An app opens: the others make room sliding, Start with them (the
    // icons stay centred), not in one step.
    let reduced = vanta_ui::Ui::current().is_some_and(|ui| ui.motion().reduced());
    let start_frame = || {
        vanta::home::bar_system::shown(&w)
            .into_iter()
            .find(|s| s.what == "Start")
            .expect("Start on the bar")
            .frame
    };
    let was = start_frame();
    let bar_rect = rect_of(w.hwnd().unwrap());
    let mut opened = None;
    let frames = record(&app, bar_rect, 1500, || {
        opened = Some(Windowed::open(&[("move-c", 1)]))
    });
    let mut third = opened.unwrap();
    let idc = third.ids[0].clone();
    assert!(turn_until(&app, Duration::from_secs(10), || app_of(
        &w, &idc
    )
    .is_some_and(|s| s.windows == 1)));
    let now = start_frame();
    // Where Start's logo is in each frame: its first blue column between
    // where it was and where it is, bar pixels.
    let (from, to) = (
        on_screen(&w, (was.x.min(now.x), 0.0)).0,
        on_screen(&w, (was.x.max(now.x) + was.w, 0.0)).0,
    );
    let start_at = |image: &common::Image| {
        (from - bar_rect.left..to - bar_rect.left).find(|&x| {
            (0..image.height).any(|y| {
                let [b, g, r, _] = image.at(x, y);
                b > 200 && r < 90 && (90..210).contains(&g)
            })
        })
    };
    let mut places: Vec<i32> = frames.iter().filter_map(|(_, f)| start_at(f)).collect();
    places.dedup();
    assert!(
        was.x != now.x && places.len() >= 2,
        "Start stays: {places:?}"
    );
    if !reduced {
        assert!(places.len() >= 3, "Start jumps: {places:?}");
    }

    // An app closes: it sinks out where it is, and only then do the others
    // close up (as on Windows 11).
    rest(&app, 600);
    let before: Vec<(String, f32)> = apps_of(&w)
        .iter()
        .map(|s| (s.id.clone(), s.frame.x))
        .collect();
    for c in &mut third.children {
        let _ = c.kill();
        let _ = c.wait();
    }
    assert!(
        turn_until(&app, Duration::from_secs(5), || app_of(&w, &idc)
            .is_some_and(|s| s.sinking)),
        "{:?}",
        apps_of(&w)
    );
    let sinking: Vec<(String, f32)> = apps_of(&w)
        .iter()
        .map(|s| (s.id.clone(), s.frame.x))
        .collect();
    assert_eq!(sinking, before, "the others wait while it sinks");
    // ...and close up once it has gone (a tenth of a second after it, on
    // Windows 11), not long after.
    let sank = Instant::now();
    assert!(turn_until(&app, Duration::from_secs(2), || app_of(
        &w, &idc
    )
    .is_none()));
    assert!(
        sank.elapsed() < Duration::from_millis(400),
        "{:?}",
        sank.elapsed()
    );
    drop(third);

    if reduced {
        eprintln!("animation effects are off here: no minimise effect to see");
    } else {
        // Windows' way: its transitions are off while the effect is on,
        // and the guard knows.
        assert!(turn_until(&app, Duration::from_secs(3), || {
            let calmed = bar_flight::calmed();
            calmed.contains(&a) && calmed.contains(&b)
        }));
        assert!(guard::held(&dir, std::process::id()).contains(&Held::Transitions));
        for minimise_with in [Minimise::Windows, Minimise::Genie] {
            bar_parts::set_current(BarLook {
                minimise: minimise_with,
                ..BarLook::default()
            });
            bar::restyle();
            // Minimised: its copy goes into its button and is kept.
            minimise(a);
            assert!(
                turn_until(&app, Duration::from_secs(3), || iconic(a)
                    && bar_flight::running() == (false, 1)),
                "{minimise_with:?}: {:?}",
                bar_flight::running()
            );
            // Its button brings it back out, then restores it.
            click_at(&w, middle_of(&w, &ida), 0);
            assert!(
                turn_until(&app, Duration::from_secs(3), || !iconic(a)
                    && bar_flight::running() == (false, 0)),
                "{minimise_with:?}: {:?}",
                bar_flight::running()
            );
        }
        // With Windows' animations off, Windows' way does not run, and the
        // windows have their transitions back.
        bar_parts::set_current(BarLook::default());
        MinAnimate::write(false);
        bar::restyle();
        assert!(bar_flight::calmed().is_empty());
        assert!(!guard::held(&dir, std::process::id()).contains(&Held::Transitions));
        minimise(a);
        assert!(turn_until(&app, Duration::from_secs(3), || iconic(a)));
        rest(&app, 300);
        assert_eq!(bar_flight::running(), (false, 0));
        MinAnimate::write(true);
        bar::restyle();
        assert!(turn_until(&app, Duration::from_secs(3), || {
            bar_flight::calmed().contains(&b)
        }));
    }

    // The bar goes: every window has its transitions back.
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
        && bar::screens() == 0));
    assert!(bar_flight::calmed().is_empty());
    assert!(!guard::held(&dir, std::process::id()).contains(&Held::Transitions));
    drop(apps);
    drop(animate);
    drop(back);
}

/// The screen of `w` without its bars, screen pixels.
fn room_of(w: &vanta_ui::Window) -> RECT {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has its size set and lives for the call.
    unsafe {
        let screen = MonitorFromWindow(w.hwnd().unwrap(), MONITOR_DEFAULTTONEAREST);
        assert!(GetMonitorInfoW(screen, &mut info).as_bool());
    }
    info.rcWork
}

/// A window of the test's in the way of a minimise.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    /// Its own button: pressed, and let go of a moment later.
    ItsButton,
    /// Its button on the bar, the same.
    TheBar,
    /// A real click there, screen pixels (in a VM only).
    AHand(i32, i32),
}

/// A picture the screen showed: when, ms from what was done, and how much of
/// it is the window, 0 to 1.
struct Seen {
    at: f64,
    share: f64,
    frame: frames::Frame,
}

/// Minimises windows on the screen of a bar and brings them back, and looks
/// at every picture that screen shows meanwhile.
struct Pictures<'a> {
    app: &'a App,
    /// A processor draws this PC's screen: fewer pictures, later.
    slow: bool,
    bar: vanta_ui::Window,
    hwnd: isize,
    id: &'a str,
    /// Black behind the window: what is not black is the window.
    ground: isize,
    /// The part of the window looked at.
    part: RECT,
}

impl Pictures<'_> {
    /// Between the button going down and coming up, ms: a real click's.
    fn press_time(&self) -> u64 {
        if self.slow {
            400
        } else {
            90
        }
    }

    /// What is not black in `part` and its colour, in each picture shown
    /// from `before` on, until `ms` after `act`; the times are from `act`.
    fn of(&self, before: impl FnOnce(), ms: u64, act: impl FnOnce()) -> Vec<Seen> {
        let watch = frames::Frames::of(self.part);
        before();
        let start = frames::now_ms();
        act();
        rest(self.app, ms);
        let seen = |p: [u8; 4]| p[..3].iter().map(|c| u32::from(*c)).sum::<u32>() > 40;
        watch
            .end()
            .into_iter()
            .map(|frame| Seen {
                at: frame.at - start,
                share: frame.share(seen),
                frame,
            })
            .collect()
    }

    /// The first picture with more of the window than the one before it, or
    /// less when it only `grows`; both are kept to look at.
    fn first_bad(what: &str, seen: &[Seen], grows: bool) -> Option<String> {
        let bad = |a: &Seen, b: &Seen| {
            let by = if grows {
                a.share - b.share
            } else {
                b.share - a.share
            };
            // Now and then Windows puts a picture together twice within one
            // refresh of the screen, the second time for a moment earlier.
            by > if b.at - a.at < 16.0 { 0.15 } else { 0.01 }
        };
        let pair = seen.windows(2).find(|s| bad(&s[0], &s[1]))?;
        let (a, b) = (&pair[0], &pair[1]);
        let dir = scratch("minimise-pictures");
        std::fs::create_dir_all(&dir).unwrap();
        let name = what.replace([',', ' '], "-");
        for s in [a, b] {
            s.frame.write(&dir.join(format!("{name}-{:.0}.png", s.at)));
        }
        Some(format!(
            "{what}: {:.1} % at {:.0} ms, then {:.1} % at {:.0} ms ({})",
            a.share * 100.0,
            a.at,
            b.share * 100.0,
            b.at,
            dir.display()
        ))
    }

    /// The button goes down on its minimise button, or on the bar's.
    fn press(&self, by: By) {
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_MOUSEMOVE};
        match by {
            By::TheBar => {
                let at = middle_of(&self.bar, self.id);
                mouse(&self.bar, WM_MOUSEMOVE, 0, at);
                mouse(&self.bar, WM_LBUTTONDOWN, MK_LBUTTON, at);
            }
            By::ItsButton => self.press_its_button(),
            By::AHand(x, y) => {
                // It comes there as a hand does: some buttons hear of a
                // press only once the pointer has moved over them.
                for d in [60, 30, 12, 4, 1, 0] {
                    Pointer::screen(x, y + d);
                    rest(self.app, 40);
                }
                real_button(true);
            }
        }
        rest(self.app, self.press_time());
    }

    fn let_go(&self, by: By) {
        use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP;
        match by {
            By::TheBar => mouse(&self.bar, WM_LBUTTONUP, 0, middle_of(&self.bar, self.id)),
            // What Windows does then: it reads the mouse itself to see the
            // button come up, which nothing but a hand can do. Until the
            // mouse moves the window hears of nothing else.
            By::ItsButton => {
                use windows::Win32::UI::WindowsAndMessaging::{
                    GetCursorPos, ShowWindowAsync, SW_MINIMIZE,
                };
                let mut at = windows::Win32::Foundation::POINT::default();
                // SAFETY: a window of the test's own app; a plain query.
                unsafe {
                    let _ = ShowWindowAsync(HWND(self.hwnd as *mut _), SW_MINIMIZE);
                    GetCursorPos(&mut at).unwrap();
                }
                Pointer::screen(at.x + 1, at.y);
            }
            By::AHand(..) => real_button(false),
        }
    }

    /// The mouse goes down on its own minimise button, the pointer there.
    fn press_its_button(&self) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            PostMessageW, SendMessageW, HTMINBUTTON, WM_NCHITTEST, WM_NCLBUTTONDOWN,
        };
        let window = HWND(self.hwnd as *mut _);
        let r = vanta_shell::tracker::visible_rect(self.hwnd).unwrap();
        let pack = |x: i32, y: i32| LPARAM((((y & 0xFFFF) << 16) | (x & 0xFFFF)) as isize);
        let y = r.top + 12;
        // SAFETY: messages to a window of the test's own app.
        unsafe {
            let hit = |x: i32| SendMessageW(window, WM_NCHITTEST, None, Some(pack(x, y))).0 as u32;
            let of: Vec<i32> = (r.right - 300..r.right)
                .filter(|x| hit(*x) == HTMINBUTTON)
                .collect();
            let x = of[of.len() / 2];
            Pointer::screen(x, y);
            let hit = WPARAM(HTMINBUTTON as usize);
            PostMessageW(Some(window), WM_NCLBUTTONDOWN, hit, pack(x, y)).unwrap();
        }
    }

    fn fill(&self, bgr: usize) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
        let window = Some(HWND(self.hwnd as *mut _));
        // SAFETY: the test window's own message.
        unsafe { PostMessageW(window, WM_APP + 1, WPARAM(bgr), LPARAM(0)) }.unwrap();
    }

    /// Down into its button: what is wrong with any picture.
    fn look_down(&self, what: &str, by: By) -> Vec<String> {
        use vanta::home::bar_flight;
        let app = self.app;
        let mut wrong = Vec::new();
        // The ground is next behind it: it comes forward when this goes.
        for hwnd in [self.ground, self.hwnd] {
            // Windows may say no while another has just come forward.
            let comes = (0..6).any(|_| {
                vanta_shell::launcher::activate(&[hwnd]);
                turn_until(app, Duration::from_millis(700), || foreground() == hwnd)
            });
            assert!(comes, "{what}: {hwnd:x} does not come forward");
        }
        rest(app, 400);
        if !bar_flight::calmed().contains(&self.hwnd) {
            return vec![format!("{what}: the bar does not have it")];
        }

        let mut ready = false;
        let press = || {
            self.press(by);
            ready = bar_flight::readied() == Some(self.hwnd);
        };
        let mut gone = f64::MAX;
        let down = self.of(press, 700, || {
            self.let_go(by);
            let at = frames::now_ms();
            if turn_until(app, Duration::from_secs(1), || iconic(self.hwnd)) {
                gone = frames::now_ms() - at;
            }
        });
        if !iconic(self.hwnd) {
            return vec![format!("{what}: not minimised, ready {ready}")];
        }
        if !ready {
            wrong.push(format!("{what}: not ready at the release"));
        }
        // (The stand-in may be a pixel narrower at the window's border.)
        let held = down.iter().rfind(|f| f.at <= 0.0).map_or(1.0, |f| f.share);
        let most = down.first().map_or(1.0, |f| f.share);
        if held < most - 0.01 {
            wrong.push(format!("{what}: {:.1} % of it pressed", held * 100.0));
        }
        let moves = down
            .iter()
            .find(|f| f.at > 0.0 && f.share < held - 0.002)
            .map_or(f64::MAX, |f| f.at);
        println!(
            "{what}: gone after {gone:.0} ms, moves after {moves:.0} ms: {}",
            told(&down)
        );
        // Its picture moves as soon as it is gone.
        if moves > gone + if self.slow { 400.0 } else { 75.0 } {
            wrong.push(format!("{what}: stands still for {:.0} ms", moves - gone));
        }
        // ...and every picture has as much of it as the one before, or less.
        wrong.extend(Self::first_bad(&format!("{what}, down"), &down, false));
        if down.last().is_none_or(|f| f.share > 0.0) {
            wrong.push(format!("{what}: some of it stays"));
        }
        wrong
    }

    /// Down and back once: what is wrong with any picture.
    fn look(&self, what: &str, by: By) -> Vec<String> {
        const BLUE: usize = 0xDE6F2F;
        const RED: usize = 0x2B45D8;
        use vanta::home::bar_flight;
        let app = self.app;
        self.fill(BLUE);
        let mut wrong = self.look_down(what, by);

        // It changes meanwhile, as an app that goes on working does.
        self.fill(RED);
        if !turn_until(app, Duration::from_secs(1), || {
            bar_flight::running() == (false, 1)
        }) {
            wrong.push(format!("{what}: then {:?}", bar_flight::running()));
        }
        let back = self.of(
            || {},
            1300,
            || click_at(&self.bar, middle_of(&self.bar, self.id), 0),
        );
        println!("{what}: back: {}", told(&back));
        wrong.extend(Self::first_bad(&format!("{what}, back"), &back, true));
        // All there, its old picture turns into what it is now by degrees,
        // told for a sixtieth of a second: a slow computer leaves pictures
        // out.
        let whole: Vec<(f64, f64)> = back
            .iter()
            .filter(|f| f.share > 0.99)
            .map(|f| (f.at * 0.06, f.frame.warmth()))
            .collect();
        let (first, last) = (whole[0].1, whole[whole.len() - 1].1);
        let step = whole
            .windows(2)
            .map(|f| (f[1].1 - f[0].1).abs() / (f[1].0 - f[0].0).max(1.0))
            .fold(0.0, f64::max);
        println!("{what}: turns from {first:.0} to {last:.0}, by {step:.0} at most");
        let most = if self.slow { 0.7 } else { 0.4 };
        if last - first < 100.0 || step > (last - first) * most {
            wrong.push(format!(
                "{what}: jumps from {first:.0} to {last:.0} by {step:.0}"
            ));
        }
        wrong
    }
}

/// The left button of the mouse goes down or comes up where the pointer is.
fn real_button(down: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT,
    };
    assert_eq!(std::env::var("VANTA_VM").as_deref(), Ok("1"), "VM only");
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: if down {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                },
                ..Default::default()
            },
        },
    };
    // SAFETY: one input event that lives through the call.
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

/// The middle of `hwnd`'s minimise button, screen pixels: the third from
/// the window's end, each 46 DIPs wide, on the left in a mirrored window.
fn minimise_button(hwnd: isize) -> (i32, i32) {
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SendMessageTimeoutW, GWL_EXSTYLE, HTCLIENT, HTMINBUTTON,
        SMTO_ABORTIFHUNG, WM_NCHITTEST, WS_EX_LAYOUTRTL,
    };
    /// What `window` says is at a point of the screen.
    fn says(window: HWND, x: i32, y: i32) -> u32 {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        let at = LPARAM((((y & 0xFFFF) << 16) | (x & 0xFFFF)) as isize);
        let (mut hit, wait) = (0usize, 200);
        // SAFETY: a question every window answers.
        unsafe {
            SendMessageTimeoutW(
                window,
                WM_NCHITTEST,
                WPARAM(0),
                at,
                SMTO_ABORTIFHUNG,
                wait,
                Some(&mut hit),
            );
        }
        hit as u32
    }
    let window = HWND(hwnd as *mut _);
    let r = vanta_shell::tracker::visible_rect(hwnd).unwrap();
    // SAFETY: plain queries.
    let (mirrored, scale) = unsafe {
        (
            GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_LAYOUTRTL.0 != 0,
            GetDpiForWindow(window) as f32 / 96.0,
        )
    };
    let far = (115.0 * scale) as i32;
    let x = if mirrored {
        r.left + far
    } else {
        r.right - far
    };
    let y = r.top + (16.0 * scale) as i32;
    // A browser draws its title itself, and at the left without being
    // mirrored: it says where it is.
    if says(window, x, y) != HTCLIENT {
        return (x, y);
    }
    let is = |x: &i32| says(window, *x, y) == HTMINBUTTON;
    let said: Vec<i32> = (r.left..r.right).step_by(3).filter(is).collect();
    (said.get(said.len() / 2).copied().unwrap_or(x), y)
}

/// `seen` in a line: when, how much of the window, %.
fn told(seen: &[Seen]) -> String {
    let all: Vec<String> = seen
        .iter()
        .map(|f| format!("{:.0}:{:.0}", f.at, f.share * 100.0))
        .collect();
    all.join(" ")
}

/// Looks at every picture while windows are minimised and brought back on
/// each of `on` (bars), in both effects, and says what is wrong with any.
fn every_picture(app: &App, apps: &Windowed, on: Vec<vanta_ui::Window>, slow: bool) -> Vec<String> {
    use vanta::home::bar_parts;
    use vanta_core::bar_look::{BarLook, Minimise};
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWMAXIMIZED, SW_SHOWNOACTIVATE,
    };
    let (id, ground_id) = (&apps.ids[0], &apps.ids[1]);
    let (hwnd, ground) = (windows_of(id)[0], windows_of(ground_id)[0]);
    let place = |hwnd: isize, r: RECT| {
        // SAFETY: windows of the test's own apps.
        unsafe {
            SetWindowPos(
                HWND(hwnd as *mut _),
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .unwrap();
    };
    let mut wrong = Vec::new();
    for (n, bar) in on.into_iter().enumerate() {
        let room = room_of(&bar);
        let (w, h) = (room.right - room.left, room.bottom - room.top);
        for (maximised, how, by) in [
            (false, Minimise::Windows, By::ItsButton),
            (false, Minimise::Windows, By::TheBar),
            (false, Minimise::Genie, By::ItsButton),
            (false, Minimise::Genie, By::TheBar),
            (true, Minimise::Windows, By::TheBar),
            (true, Minimise::Genie, By::ItsButton),
        ] {
            bar_parts::set_current(BarLook {
                minimise: how,
                ..BarLook::default()
            });
            bar::restyle();
            // Less than half the screen. What is looked at has the window's
            // edges in it, which move first: of a maximised one, the corner
            // away from its button, which shows a preview in time.
            let button = on_screen(&bar, middle_of(&bar, id)).0;
            let left = if button < room.left + w / 2 {
                room.left + w / 2
            } else {
                room.left
            };
            let at = if maximised {
                RECT {
                    left,
                    top: room.top + h / 3,
                    right: left + w / 2,
                    // A Windows that is not activated says so below, over
                    // everything.
                    bottom: room.top + h * 5 / 6,
                }
            } else {
                RECT {
                    left: room.left + w / 4 + 40,
                    top: room.top + h / 6,
                    right: room.left + w * 3 / 4 - 40,
                    bottom: room.top + h * 3 / 4,
                }
            };
            place(
                ground,
                RECT {
                    left: at.left - 20,
                    // Its title is above it.
                    top: at.top - h / 10,
                    right: at.right + 20,
                    bottom: at.bottom,
                },
            );
            place(hwnd, at);
            let shown = if maximised {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNOACTIVATE
            };
            // SAFETY: a window of the test's own app.
            unsafe {
                let _ = ShowWindow(HWND(hwnd as *mut _), shown);
            }
            rest(app, 200);
            let pictures = Pictures {
                app,
                slow,
                bar: bar.clone(),
                hwnd,
                id,
                ground,
                part: RECT {
                    left: at.left + 12,
                    top: at.top + 4,
                    right: at.right - 12,
                    bottom: at.bottom - 12,
                },
            };
            let size = if maximised { "maximised" } else { "a window" };
            wrong.extend(pictures.look(&format!("screen {n}, {how:?}, {size}, {by:?}"), by));
            // SAFETY: as above.
            unsafe {
                let _ = ShowWindow(HWND(hwnd as *mut _), SW_SHOWNOACTIVATE);
            }
        }
    }
    bar_parts::set_current(BarLook::default());
    wrong
}

/// The bar, a window and black behind it, for [`every_picture`] on the
/// primary screen or, `everywhere`, on each. A PC without a graphics card
/// may take its time; GitHub's names its virtual one as if it were any.
fn minimise_in_every_picture(everywhere: bool) {
    let slow = everywhere
        || std::env::var_os("CI").is_some()
        || vanta::gpu_process::adapter_luid_map_ordered().is_empty();
    with_effects(
        &[("fly", "2F6FDE"), ("fly-ground", "000000")],
        |app, apps| {
            let on = if everywhere {
                bar::windows()
            } else {
                vec![primary_bar()]
            };
            every_picture(app, apps, on, slow)
        },
    );
}

/// [`with_the_bar`], where the bar's effects are on.
fn with_effects(apps: &[(&str, &str)], looks: impl FnOnce(&App, &Windowed) -> Vec<String>) {
    with_the_bar(apps, |app, apps| {
        if vanta_ui::Ui::current().is_some_and(|ui| ui.motion().reduced()) {
            eprintln!("animation effects are off here: no minimise effect to see");
            return Vec::new();
        }
        looks(app, apps)
    });
}

/// The bar with its effects on and `apps` open; what `looks` finds wrong
/// is none.
fn with_the_bar(apps: &[(&str, &str)], looks: impl FnOnce(&App, &Windowed) -> Vec<String>) {
    use vanta_core::bar_look::BarLook;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &BarLook::default());
    let animate = MinAnimate::set(true);
    let pointer = Pointer::keep();
    let apps = Windowed::open_as(apps, "own");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.set_bar(true).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || bar::taken()
        && bar::screens() == screens()
        && apps.ids.iter().all(|id| windows_of(id).len() == 1)));
    let wrong = looks(&app, &apps);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    drop(pointer);
    app.set_bar(false).unwrap();
    assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()));
    drop(apps);
    drop(animate);
    drop(back);
}

/// A window minimised is never gone from the screen before it is in its
/// button, and goes as soon as it is asked to; brought back, it only grows,
/// and what changed in it meanwhile comes by degrees. In every picture the
/// screen shows, in both effects, a window of any size, by its own button
/// and the bar's.
#[test]
fn a_minimised_window_is_in_every_picture_until_it_is_in_its_button() {
    minimise_in_every_picture(false);
}

/// Windows' own programs, their minimise button pressed by a real click: an
/// old one, File Explorer, Notepad and a browser. (Settings takes no click
/// from a test in this way; from a hand it does, beside the running bar.)
/// In the lab VM (`VANTA_VM=1`): `cargo test -p vanta --test bar
/// vm_a_real_click_minimises -- --ignored`.
#[test]
#[ignore = "opens Windows' programs and clicks for real; run by hand in a VM"]
fn vm_a_real_click_minimises_without_a_picture_missing() {
    use vanta::home::bar_parts;
    use vanta_core::bar_look::{BarLook, Minimise};
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE,
    };
    assert_eq!(std::env::var("VANTA_VM").as_deref(), Ok("1"), "VM only");
    let programs: &[(&str, &[&str])] = &[
        ("old", &["charmap.exe"]),
        ("files", &["explorer.exe", r"C:\Windows\Web"]),
        ("notes", &["notepad.exe"]),
        (
            "browser",
            &["cmd.exe", "/c", "start", "msedge.exe", "about:blank"],
        ),
    ];
    with_effects(&[("fly-ground", "000000")], |app, apps| {
        let bar = primary_bar();
        let room = room_of(&bar);
        let (w, h) = (room.right - room.left, room.bottom - room.top);
        let ground = windows_of(&apps.ids[0])[0];
        let at = RECT {
            left: room.left + w / 5,
            top: room.top + h / 8,
            right: room.left + w * 4 / 5,
            bottom: room.top + h * 3 / 4,
        };
        let place = |hwnd: isize, r: RECT| {
            // SAFETY: a window on the lab's screen.
            unsafe {
                let window = HWND(hwnd as *mut _);
                let _ = ShowWindow(window, SW_RESTORE);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let how = SWP_NOACTIVATE | SWP_NOZORDER;
                let _ = SetWindowPos(window, None, r.left, r.top, w, h, how);
            }
        };
        let (mut wrong, mut started) = (Vec::new(), Vec::new());
        for how in [Minimise::Windows, Minimise::Genie] {
            bar_parts::set_current(BarLook {
                minimise: how,
                ..BarLook::default()
            });
            bar::restyle();
            for (name, line) in programs {
                let was = foreground();
                started.push(Command::new(line[0]).args(&line[1..]).spawn().unwrap());
                let came = turn_until(app, Duration::from_secs(20), || {
                    let now = foreground();
                    now != was && now != 0 && rect_of(HWND(now as *mut _)).right > 300
                });
                let hwnd = foreground();
                if !came {
                    wrong.push(format!("{name}: no window of it came"));
                    continue;
                }
                rest(app, 2500);
                place(
                    ground,
                    RECT {
                        top: at.top - 60,
                        left: at.left - 30,
                        right: at.right + 30,
                        bottom: room.bottom,
                    },
                );
                place(hwnd, at);
                rest(app, 800);
                let pictures = Pictures {
                    app,
                    slow: true,
                    bar: bar.clone(),
                    hwnd,
                    id: "",
                    ground,
                    part: RECT {
                        left: at.left + 20,
                        top: at.top + 4,
                        right: at.right - 20,
                        bottom: at.bottom - 20,
                    },
                };
                let button = minimise_button(hwnd);
                let what = format!("{name}, {how:?}, {}", title(hwnd));
                wrong.extend(pictures.look_down(&what, By::AHand(button.0, button.1)));
                vanta_shell::tracker::request_close_window(hwnd);
                rest(app, 800);
            }
        }
        bar_parts::set_current(BarLook::default());
        wrong
    });
}

/// The same on each of several screens, where a PC without a graphics card
/// may take its time: `cargo test -p vanta --test bar
/// in_every_picture_of_each_screen -- --ignored`.
#[test]
#[ignore = "takes the taskbar and opens windows on every screen; run by hand in a VM"]
fn a_minimised_window_is_in_every_picture_of_each_screen() {
    minimise_in_every_picture(true);
}

/// The screen's `r` about every frame, from another thread, while this one
/// runs `act` and then turns the app for `ms`: each picture with its time
/// from the start, ms.
fn record(app: &App, r: RECT, ms: u64, act: impl FnOnce()) -> Vec<(u64, common::Image)> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let stop = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let taking = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            // SAFETY: this thread's own awareness, for physical pixels.
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            let mut frames = Vec::new();
            while !stop.load(Ordering::Relaxed) {
                let at = start.elapsed().as_millis() as u64;
                frames.push((at, grab(r)));
                std::thread::sleep(Duration::from_millis(4));
            }
            frames
        })
    };
    act();
    rest(app, ms);
    stop.store(true, Ordering::Relaxed);
    taking.join().unwrap()
}

/// `frames` to `<dir>/f-<ms>.bmp`.
fn write_frames(frames: &[(u64, common::Image)], dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    for (at, image) in frames {
        std::fs::write(dir.join(format!("f-{at:05}.bmp")), image.bmp()).unwrap();
    }
}

/// The apps' part of `w`, the bar's window, with room for three more
/// buttons on each side: screen pixels.
fn apps_strip(w: &vanta_ui::Window) -> RECT {
    let bar_rect = rect_of(w.hwnd().unwrap());
    let shown = apps_of(w);
    let wide = shown[0].frame.w;
    let left = shown.iter().map(|s| s.frame.x).fold(f32::MAX, f32::min) - 3.0 * wide;
    let right = shown
        .iter()
        .map(|s| s.frame.x + s.frame.w)
        .fold(f32::MIN, f32::max)
        + 3.0 * wide;
    RECT {
        left: on_screen(w, (left.max(0.0), 0.0)).0,
        right: on_screen(w, (right.min(w.size().0), 0.0)).0,
        top: bar_rect.top,
        bottom: bar_rect.bottom,
    }
}

/// `hwnd` minimised into `id`'s button on `w` and brought back out by it,
/// Windows' way and the genie's, to `<shots>/<prefix>minimise-<way>` and
/// `restore-<way>`: the window made smaller near the button first.
fn minimise_scenes(
    app: &App,
    w: &vanta_ui::Window,
    (hwnd, id): (isize, &str),
    shots: &Path,
    prefix: &str,
) {
    use vanta::home::bar_parts;
    use vanta_core::bar_look::{BarLook, Minimise};
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let bar_rect = rect_of(w.hwnd().unwrap());
    let top = bar_rect.top <= 0;
    let button = app_of(w, id).unwrap().frame;
    let (bl, _) = on_screen(w, (button.x, button.y));
    let (br, _) = on_screen(w, (button.x + button.w, button.y));
    let (ww, wh) = (640, 400);
    let wx = ((bl + br) / 2 - ww / 2).max(0);
    let wy = if top {
        bar_rect.bottom + 60
    } else {
        bar_rect.top - 60 - wh
    };
    // SAFETY: a window of the test's own app.
    unsafe {
        SetWindowPos(
            HWND(hwnd as *mut _),
            None,
            wx,
            wy,
            ww,
            wh,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
    }
    let scene = RECT {
        left: (wx.min(bl) - 24).max(0),
        right: (wx + ww).max(br) + 24,
        top: if top { bar_rect.top } else { wy - 24 },
        bottom: if top { wy + wh + 24 } else { bar_rect.bottom },
    };
    for (name, how) in [("windows", Minimise::Windows), ("genie", Minimise::Genie)] {
        bar_parts::set_current(BarLook {
            minimise: how,
            ..BarLook::default()
        });
        bar::restyle();
        vanta_shell::launcher::activate(&[hwnd]);
        rest(app, 800);
        let frames = record(app, scene, 900, || minimise(hwnd));
        write_frames(&frames, &shots.join(format!("{prefix}minimise-{name}")));
        rest(app, 300);
        let frames = record(app, scene, 900, || {
            click_at(w, middle_of(w, id), 0);
        });
        write_frames(&frames, &shots.join(format!("{prefix}restore-{name}")));
        rest(app, 300);
    }
    bar_parts::set_current(BarLook::default());
    bar::restyle();
}

/// S1.9's pictures (`02` §12): the bar's motions frame by frame on this
/// screen, in English and Arabic, in Windows' mode, and a bar along the
/// top: `VANTA_SHOTS=<dir> cargo test -p vanta --test bar
/// bar_motion_shots -- --ignored`; with `VANTA_ATTEMPT`, the attention
/// only, in English.
#[test]
#[ignore = "takes the taskbar, opens windows and writes pictures; run by hand"]
fn bar_motion_shots() {
    use vanta::home::bar_parts;
    use vanta_core::bar_look::BarLook;
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        eprintln!("VANTA_SHOTS is not set: no pictures");
        return;
    };
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    let attempt = std::env::var_os("VANTA_ATTEMPT").is_some();
    set_layout(&dir, "windows", false, false);
    set_look(&dir, &BarLook::default());
    let animate = MinAnimate::set(true);
    let pointer = Pointer::keep();
    pointer.away();
    let apps = Windowed::open(&[("motion-a", 1), ("motion-b", 1)]);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let (ida, idb) = (apps.ids[0].clone(), apps.ids[1].clone());
    let ready = |app: &std::rc::Rc<App>| {
        app.set_bar(true).unwrap();
        assert!(turn_until(app, Duration::from_secs(10), || bar::taken()
            && bar::screens() == screens()
            && windows_of(&ida).len() == 1
            && windows_of(&idb).len() == 1));
    };
    let langs: &[&str] = if attempt { &["en"] } else { &["en", "ar"] };
    for &lang in langs {
        speak(lang);
        let shots = out.join(lang);
        bar_parts::set_current(BarLook::default());
        ready(&app);
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
            .iter()
            .all(|s| s.icon)));
        let (a, b) = (windows_of(&ida)[0], windows_of(&idb)[0]);
        let strip = apps_strip(&w);
        vanta_shell::launcher::activate(&[b]);
        rest(&app, 600);

        // An app asks for attention, then comes forward.
        let frames = record(&app, strip, 5600, || flash(a, 3));
        write_frames(&frames, &shots.join("attention"));
        let frames = record(&app, strip, 700, || vanta_shell::launcher::activate(&[a]));
        write_frames(&frames, &shots.join("attention-end"));
        if attempt {
            app.set_bar(false).unwrap();
            assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()));
            continue;
        }

        // A button pressed, then let go.
        vanta_shell::launcher::activate(&[b]);
        rest(&app, 600);
        let at = middle_of(&w, &ida);
        let frames = record(&app, strip, 400, || {
            mouse(&w, WM_MOUSEMOVE, 0, at);
            mouse(&w, WM_LBUTTONDOWN, MK_LBUTTON, at);
        });
        write_frames(&frames, &shots.join("press"));
        let frames = record(&app, strip, 700, || mouse(&w, WM_LBUTTONUP, 0, at));
        write_frames(&frames, &shots.join("release"));

        // An app opens, then closes.
        let mut opened = None;
        let frames = record(&app, strip, 1800, || {
            opened = Some(Windowed::open(&[("motion-c", 1)]));
        });
        write_frames(&frames, &shots.join("open"));
        let frames = record(&app, strip, 1000, || drop(opened.take()));
        write_frames(&frames, &shots.join("close"));

        // The same with the look's bounce on, and asking for attention.
        bar_parts::set_current(BarLook {
            bounce: true,
            ..BarLook::default()
        });
        bar::restyle();
        rest(&app, 300);
        let frames = record(&app, strip, 2000, || {
            opened = Some(Windowed::open(&[("motion-c", 1)]));
        });
        write_frames(&frames, &shots.join("open-bounce"));
        vanta_shell::launcher::activate(&[b]);
        rest(&app, 600);
        let frames = record(&app, strip, 2500, || flash(a, 3));
        write_frames(&frames, &shots.join("attention-bounce"));
        drop(opened.take());
        vanta_shell::launcher::activate(&[a]);
        rest(&app, 800);
        bar_parts::set_current(BarLook::default());
        bar::restyle();

        minimise_scenes(&app, &w, (a, &ida), &shots, "");
        drop(w);
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    if !attempt {
        // A bar along the top: apps come in from the top, and windows go
        // up into their buttons.
        speak("en");
        let shots = out.join("en");
        set_layout(&dir, "windows", false, true);
        bar_parts::set_current(BarLook::default());
        ready(&app);
        let w = bar::windows()
            .into_iter()
            .find(|w| {
                let r = rect_of(w.hwnd().unwrap());
                r.top <= 0 && r.left <= 0 && 0 < r.right
            })
            .expect("a bar along the primary screen's top");
        assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
            .iter()
            .all(|s| s.icon)));
        let a = windows_of(&ida)[0];
        let strip = apps_strip(&w);
        let mut opened = None;
        let frames = record(&app, strip, 1800, || {
            opened = Some(Windowed::open(&[("motion-c", 1)]));
        });
        write_frames(&frames, &shots.join("top-open"));
        let frames = record(&app, strip, 1000, || drop(opened.take()));
        write_frames(&frames, &shots.join("top-close"));
        minimise_scenes(&app, &w, (a, &ida), &shots, "top-");
        drop(w);
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
        set_layout(&dir, "windows", false, false);

        // Split: each zone's island grows and shrinks with what it holds.
        set_layout(&dir, "split", false, false);
        ready(&app);
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
            .iter()
            .all(|s| s.icon)));
        let whole = rect_of(w.hwnd().unwrap());
        let frames = record(&app, whole, 1500, || {
            opened = Some(Windowed::open(&[("motion-c", 1)]));
        });
        write_frames(&frames, &shots.join("split-open"));
        let frames = record(&app, whole, 1000, || drop(opened.take()));
        write_frames(&frames, &shots.join("split-close"));
        drop(w);
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
        set_layout(&dir, "windows", false, false);

        // Reduced motion: each motion a short fade (`02` §5); windows
        // minimise as Windows animates them.
        ready(&app);
        let w = primary_bar();
        assert!(turn_until(&app, Duration::from_secs(10), || apps_of(&w)
            .iter()
            .all(|s| s.icon)));
        let motion = std::rc::Rc::clone(vanta_ui::Ui::current().unwrap().motion());
        motion.force_reduced(Some(true));
        let (a, b) = (windows_of(&ida)[0], windows_of(&idb)[0]);
        let strip = apps_strip(&w);
        vanta_shell::launcher::activate(&[b]);
        rest(&app, 600);
        let frames = record(&app, strip, 1200, || flash(a, 3));
        write_frames(&frames, &shots.join("reduced-attention"));
        vanta_shell::launcher::activate(&[a]);
        rest(&app, 600);
        let frames = record(&app, strip, 1500, || {
            opened = Some(Windowed::open(&[("motion-c", 1)]));
        });
        write_frames(&frames, &shots.join("reduced-open"));
        let frames = record(&app, strip, 800, || drop(opened.take()));
        write_frames(&frames, &shots.join("reduced-close"));
        motion.force_reduced(None);
        drop(w);
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    speak("en");
    drop(apps);
    drop(pointer);
    drop(animate);
    drop(back);
}

/// Every option of the bar's look shows on the Aesthetics page with its
/// control (`04` S1.8, S1.9): "Minimise windows using" once had its
/// dropdown made and never shown.
#[test]
fn every_option_of_the_bar_s_look_shows_its_control() {
    use vanta::home::settings::{Place, SettingsWindow};
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::widgets::Role;
    let _only = common::exclusive();
    speak("en");
    let ui = vanta_ui::ui::Ui::new().unwrap();
    let page = vanta::home::pages::aesthetics();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page,
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    s.window().show(false);
    ui.run_until(|| false, Duration::from_millis(300)).unwrap();
    let snapshot = s.view().snapshot().expect("the page is shown");
    let has = |name: &str, role: Role| {
        snapshot
            .elements
            .iter()
            .any(|e| e.access.name == name && e.access.role == role)
    };
    for name in ["Button shape", "Mark", "Minimise windows using"] {
        assert!(has(name, Role::ComboBox), "no dropdown for {name}");
    }
    for name in ["Outline round the bar", "Magnify on hover", "Bounce"] {
        assert!(has(name, Role::Switch), "no switch for {name}");
    }
    for name in ["How much it grows (%)", "Neighbours that grow with it"] {
        assert!(has(name, Role::Slider), "no slider for {name}");
    }
    s.window().close();
}

// ---- what Windows changes under the bar (S1.11)

/// Every screen Windows lists, with its rectangle.
fn monitors() -> Vec<(windows::Win32::Graphics::Gdi::HMONITOR, RECT)> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the vector below, alive through the walk.
        let found = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, RECT)>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a monitor Windows handed over; `info` is ours.
        if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
            found.push((m, info.rcMonitor));
        }
        true.into()
    }
    let mut found: Vec<(HMONITOR, RECT)> = Vec::new();
    // SAFETY: `found` outlives the walk.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize));
    }
    found
}

/// The windows of this program that show, named `name`: the bars, an old
/// one left behind too.
fn bars_shown(name: &str) -> Vec<isize> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    shown_windows_titled(name)
        .into_iter()
        .filter(|&h| {
            let mut pid = 0;
            // SAFETY: a plain query; `pid` is ours.
            unsafe { GetWindowThreadProcessId(HWND(h as *mut _), Some(&mut pid)) };
            pid == std::process::id() && title(h) == name
        })
        .collect()
}

/// The bars' windows now.
fn bar_hwnds() -> Vec<isize> {
    bar::windows()
        .iter()
        .filter_map(|w| w.hwnd().map(|h| h.0 as isize))
        .collect()
}

/// `04` S1.11's done-when: exactly one bar of this program on each screen,
/// shown along its bottom, `deep` pixels deep on the main one and as deep
/// at its own scale on every other; the main screen's strip kept; Windows'
/// taskbar hidden.
fn one_bar_a_screen(name: &str, deep: i32) -> Result<(), String> {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let dpi = |m| {
        let (mut x, mut y) = (96, 96);
        // SAFETY: a monitor Windows listed; live slots.
        let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        x as f32
    };
    let bars = bars_shown(name);
    let screens = monitors();
    let main = screens
        .iter()
        .find(|(_, r)| (r.left, r.top) == (0, 0))
        .map_or(96.0, |&(m, _)| dpi(m));
    if bars.len() != screens.len() {
        return Err(format!("{} bars on {} screens", bars.len(), screens.len()));
    }
    for (m, screen) in screens {
        let on: Vec<RECT> = bars
            .iter()
            .map(|&h| HWND(h as *mut _))
            // SAFETY: a plain query.
            .filter(|&h| unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) } == m)
            .map(rect_of)
            .collect();
        let want = RECT {
            top: screen.bottom - (deep as f32 * dpi(m) / main).round() as i32,
            ..screen
        };
        if on != [want] {
            return Err(format!("on {screen:?}: {on:?}, not {want:?}"));
        }
    }
    if !ghosted() {
        return Err("Windows' taskbar shows".to_owned());
    }
    // SAFETY: a plain query.
    let bottom = unsafe { GetSystemMetrics(SM_CYSCREEN) } - deep;
    if work_area().bottom != bottom {
        return Err(format!("the work area is {:?}", work_area()));
    }
    Ok(())
}

/// Shows Windows' taskbar again, as Explorer may (waking, a display
/// changing): neither invisible nor click-through.
fn unghost() {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetLayeredWindowAttributes, SetWindowLongPtrW, LWA_ALPHA,
    };
    let tray = shell().expect("Explorer runs");
    let ghost = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
    // SAFETY: Explorer's taskbar, which the bar hides the same way.
    unsafe {
        let _ = SetLayeredWindowAttributes(tray, COLORREF(0), 255, LWA_ALPHA);
        SetWindowLongPtrW(
            tray,
            GWL_EXSTYLE,
            GetWindowLongPtrW(tray, GWL_EXSTYLE) & !ghost,
        );
    }
}

/// Posts `msg` to each bar, as Windows tells every window of the desktop.
fn tell_bars(msg: u32, wparam: usize) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    for w in bar::windows() {
        if let Some(h) = w.hwnd() {
            // SAFETY: this program's own window.
            unsafe {
                let _ = PostMessageW(Some(h), msg, WPARAM(wparam), LPARAM(0));
            }
        }
    }
}

/// Turns the app for `limit`, then says how many times the bars were made
/// again meanwhile (another set of windows than the last).
fn made_again(app: &App, limit: Duration) -> usize {
    let mut last = bar_hwnds();
    let mut times = 0;
    let at = Instant::now();
    while at.elapsed() < limit {
        app.turn(Duration::from_millis(10)).unwrap();
        let now = bar_hwnds();
        if now != last {
            if !now.is_empty() {
                times += 1;
            }
            last = now;
        }
    }
    times
}

/// The bar on, as Windows 11's taskbar is laid out, with an app of the
/// test's open on it; what S1.11's checks compare with.
struct Followed {
    app: std::rc::Rc<App>,
    dir: PathBuf,
    name: String,
    deep: i32,
    items: Vec<String>,
    apps: Windowed,
}

impl Followed {
    fn start() -> Self {
        // SAFETY: this thread's own awareness, for physical pixels.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let dir = data();
        guard_beside();
        taskbar::give_back(&dir);
        set_layout(&dir, "windows", false, false);
        set_look(&dir, &vanta_core::bar_look::BarLook::default());
        App::start(no_options(), Duration::from_millis(200)).unwrap();
        let app = App::running().unwrap();
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            bar::taken() && bar::screens() == screens()
        }));
        let apps = Windowed::open(&[("follows-a", 1)]);
        assert!(turn_until(&app, Duration::from_secs(10), || {
            ids_of(&primary_bar()).contains(&apps.ids[0])
        }));
        // SAFETY: a plain query.
        let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        assert!(turn_until(&app, Duration::from_secs(5), || work_area()
            .bottom
            < sh));
        settle(&app);
        let main = main_bar().expect("a bar on the main screen");
        let name = title(main.hwnd().unwrap().0 as isize);
        let items = items_of(&main).into_iter().map(|(what, _)| what).collect();
        Self {
            app,
            dir,
            name,
            deep: sh - work_area().bottom,
            items,
            apps,
        }
    }

    /// As it was: one bar a screen, its strip, what the main one shows,
    /// apps' taskbar calls taken.
    fn same(&self) -> Result<(), String> {
        one_bar_a_screen(&self.name, self.deep)?;
        let main = main_bar().ok_or("no bar on the main screen")?;
        let now: Vec<String> = items_of(&main).into_iter().map(|(what, _)| what).collect();
        if now != self.items {
            return Err(format!("it shows {now:?}, not {:?}", self.items));
        }
        if !ids_of(&main).contains(&self.apps.ids[0]) {
            return Err("the test's app is not on it".to_owned());
        }
        if taskband().1 != "VantaTaskband" {
            return Err(format!("apps' taskbar calls go to {:?}", taskband()));
        }
        Ok(())
    }

    /// Turns until it is as it was after `what`, `limit` at most.
    fn follows(&self, what: &str, limit: Duration) {
        let at = Instant::now();
        let mut last = self.same();
        while last.is_err() && at.elapsed() < limit {
            self.app.turn(Duration::from_millis(10)).unwrap();
            last = self.same();
        }
        assert_eq!(last, Ok(()), "after {what}");
        println!("{what}: as it was after {:?}", at.elapsed());
    }

    /// Turns the bar off: Windows' taskbar and apps' calls back.
    fn end(self) {
        self.app.set_bar(false).unwrap();
        assert!(turn_until(&self.app, Duration::from_secs(10), || {
            !bar::taken() && bar::screens() == 0
        }));
        assert!(!ghosted());
        assert!(bars_shown(&self.name).is_empty());
        assert_ne!(taskband().1, "VantaTaskband");
        drop(self.apps);
        assert!(turn_until(&self.app, Duration::from_secs(10), || {
            !bar::holds_ui()
        }));
        self.app.quit();
        self.app.end();
        taskbar::give_back(&self.dir);
    }
}

/// `04` S1.11 on this screen, Windows' messages told to the bars as
/// Windows tells every window: waking, with Windows' taskbar shown again
/// meanwhile, it is hidden again and the bars stay; Explorer started
/// again (`TaskbarCreated`), the bars are made again (its AppBars, its
/// tray) and apps' taskbar calls taken again; a display change makes the
/// bars again only when the screens are not those they were made for.
/// Each time exactly one bar a screen, where it was, the apps on it.
/// Explorer really ended and started again: `explorer_restarts_leave_one_
/// bar_a_screen`; real display changes, sleep, the session locked and a
/// remote session: the PC batch.
#[test]
fn the_bar_follows_what_windows_changes_under_it() {
    use windows::Win32::UI::WindowsAndMessaging::{
        RegisterWindowMessageW, PBT_APMRESUMEAUTOMATIC, WM_DISPLAYCHANGE, WM_POWERBROADCAST,
    };
    let _only = common::exclusive();
    let back = Back(data());
    let pointer = Pointer::keep();
    pointer.away();
    speak("en");
    let bar = Followed::start();
    bar.follows("on", Duration::from_secs(5));

    // Windows woke, Explorer having shown its taskbar again.
    let made = bar_hwnds();
    unghost();
    assert!(!ghosted());
    tell_bars(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize);
    bar.follows("waking", Duration::from_secs(3));
    rest(&bar.app, 300);
    assert_eq!(bar_hwnds(), made, "the same screens: the same bars");

    // Explorer started again: its notice to every bar, three in a burst
    // here, the bars made again once.
    // SAFETY: a static name.
    let restarted = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    for _ in 0..3 {
        tell_bars(restarted, 0);
    }
    assert_eq!(made_again(&bar.app, Duration::from_secs(2)), 1);
    assert!(bar_hwnds().iter().all(|h| !made.contains(h)));
    bar.follows("Explorer's notice", Duration::from_secs(5));

    // A display change, the screens as they were.
    let made = bar_hwnds();
    tell_bars(WM_DISPLAYCHANGE, 0);
    rest(&bar.app, 800);
    assert_eq!(bar_hwnds(), made, "the same screens: nothing made again");
    bar.follows("a display change", Duration::from_secs(2));
    // The screens not those the bars were made for: made again, once for
    // a burst.
    bar::forget_screens();
    for _ in 0..3 {
        tell_bars(WM_DISPLAYCHANGE, 0);
    }
    assert_eq!(made_again(&bar.app, Duration::from_secs(1)), 1);
    assert!(bar_hwnds().iter().all(|h| !made.contains(h)));
    bar.follows("another screen", Duration::from_secs(5));

    // What is no news to the bars (Windows says so of every setting) leaves
    // them as they are; another language builds them again in it.
    let start = || frame_of(&main_bar().unwrap(), "Start").map(|r| r.x);
    let (left, built) = (start(), bar::built());
    bar::look_changed();
    rest(&bar.app, 200);
    assert_eq!(bar::built(), built, "built again for nothing");
    bar.app.set_language("ar").unwrap();
    settle(&bar.app);
    assert!(bar::built() > built);
    // VANTA's language is its words': the bar stands as Windows' does, or
    // as it is told.
    assert_eq!(start(), left, "the language turned the bar");
    let run = |way: &str| {
        let dir = vanta_core::paths::data_dir().unwrap();
        let mut s = vanta_core::settings::load_settings(&dir);
        s.bar_direction = way.to_owned();
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        bar::relayout();
        settle(&bar.app);
    };
    run("right");
    assert!(start() > left, "it runs from the right: {:?}", start());
    bar.app.set_language("en").unwrap();
    settle(&bar.app);
    assert!(start() > left, "the language turned the bar: {:?}", start());
    run("windows");
    assert_eq!(start(), left);

    bar.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// The screens change and the new bars cannot be made at once (a driver
/// starting again): they are made a moment later. When they cannot be at
/// all, Windows' taskbar comes back: the PC is never without one.
#[test]
fn a_bar_that_cannot_be_made_leaves_no_pc_without_a_taskbar() {
    use windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE;
    let _only = common::exclusive();
    let back = Back(data());
    let pointer = Pointer::keep();
    pointer.away();
    let bar = Followed::start();
    bar.follows("on", Duration::from_secs(5));
    bar::forget_screens();
    bar::refuse_screens(2);
    tell_bars(WM_DISPLAYCHANGE, 0);
    assert!(turn_until(&bar.app, Duration::from_secs(2), || {
        bar::screens() == 0
    }));
    bar.follows("two tries that failed", Duration::from_secs(8));
    bar::forget_screens();
    bar::refuse_screens(u8::MAX);
    tell_bars(WM_DISPLAYCHANGE, 0);
    assert!(turn_until(&bar.app, Duration::from_secs(20), || {
        !bar::on() && !bar::taken()
    }));
    assert!(!ghosted());
    bar::refuse_screens(0);
    bar.end();
    drop(pointer);
    drop(back);
    assert!(!ghosted());
}

/// Ends Explorer as a crash ends it: Windows starts it again by itself
/// (`AutoRestartShell`), or, 10 s later, the test does, outside this
/// program and Cargo's job, which would end it with them. How long until
/// its new taskbar was there.
fn restart_explorer(app: &App) -> Duration {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let pid_of = |h: HWND| {
        let mut pid = 0;
        // SAFETY: a plain query; `pid` is ours.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    };
    let old = pid_of(shell().expect("Explorer runs"));
    // SAFETY: Explorer's process, ended as `taskkill /f` ends it.
    unsafe {
        let p = OpenProcess(PROCESS_TERMINATE, false, old).unwrap();
        TerminateProcess(p, 1).unwrap();
        let _ = CloseHandle(p);
    }
    let at = Instant::now();
    // The old taskbar, gone between being found and asked, has no process.
    let new = |app: &App, limit| {
        turn_until(app, limit, || {
            shell().is_some_and(|s| ![0, old].contains(&pid_of(s)))
        })
    };
    if !new(app, Duration::from_secs(10)) {
        println!("Windows did not start Explorer again: the test does");
        start_explorer();
        assert!(new(app, Duration::from_secs(20)), "Explorer did not start");
    }
    at.elapsed()
}

/// Starts Explorer through WMI: its process is not this program's child.
fn start_explorer() {
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='explorer.exe'} | Out-Null",
        ])
        .status()
        .unwrap();
    assert!(status.success());
}

/// Whether this program's icon is in the notification area: changing
/// nothing of it succeeds only then.
fn tray_icon_there() -> bool {
    use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIM_MODIFY, NOTIFYICONDATAW};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    // SAFETY: a plain lookup.
    let Ok(hwnd) = (unsafe { FindWindowW(w!("VANTA.Tray"), None) }) else {
        return false;
    };
    let mut pid = 0;
    // SAFETY: a plain query; `pid` is ours.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    // SAFETY: `data` lives through the call; it changes nothing.
    pid == std::process::id() && unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool()
}

/// How many File Explorer windows show.
fn folder_windows() -> usize {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, IsWindowVisible};
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the count below, alive through the walk.
        let count = unsafe { &mut *(data.0 as *mut usize) };
        let mut name = [0u16; 32];
        // SAFETY: plain queries; `name` is ours.
        let (len, shown) = unsafe { (GetClassNameW(hwnd, &mut name), IsWindowVisible(hwnd)) };
        if shown.as_bool()
            && String::from_utf16_lossy(&name[..usize::try_from(len).unwrap_or(0)])
                == "CabinetWClass"
        {
            *count += 1;
        }
        true.into()
    }
    let mut count = 0usize;
    // SAFETY: `count` outlives the walk.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut count as isize));
    }
    count
}

/// Starts Explorer when dropped if it is not running (a failed test).
struct ShellBack;

impl Drop for ShellBack {
    fn drop(&mut self) {
        let at = Instant::now();
        while shell().is_none() && at.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if shell().is_none() {
            start_explorer();
        }
    }
}

/// `04` S1.11's done-when on this laptop, with Windows' own events:
/// Explorer ended and started again twice. After each, exactly one bar a
/// screen, where it was, Windows' taskbar hidden, the bar's strip kept,
/// the tray read again, apps' taskbar calls taken again and VANTA's own
/// icon back; an app opened after Explorer started again comes to the
/// bar. A display plugged in or out, another resolution or scale (this
/// laptop's screen has one mode: a resolution set would move the user's
/// windows), sleep, the session locked and a remote session: the PC
/// batch.
#[test]
#[ignore = "restarts Explorer twice; run for S1.11's done-when"]
fn explorer_restarts_leave_one_bar_a_screen() {
    let _only = common::exclusive();
    assert_eq!(
        folder_windows(),
        0,
        "File Explorer windows are open: they would close with Explorer"
    );
    let user = auto_hide();
    let back = Back(data());
    let shell_back = ShellBack;
    let pointer = Pointer::keep();
    pointer.away();
    let bar = Followed::start();
    bar.follows("on", Duration::from_secs(5));
    assert!(tray_icon_there());

    for n in 1..=2 {
        let up = restart_explorer(&bar.app);
        println!("Explorer {n}: its taskbar there after {up:?}");
        bar.follows(&format!("Explorer {n}"), Duration::from_secs(20));
        // VANTA's own icon too.
        assert!(turn_until(
            &bar.app,
            Duration::from_secs(5),
            tray_icon_there
        ));
    }
    // Windows' events still come: an app opened now comes to the bar.
    let later = Windowed::open(&[("follows-b", 1)]);
    assert!(turn_until(&bar.app, Duration::from_secs(10), || {
        ids_of(&primary_bar()).contains(&later.ids[0])
    }));
    drop(later);

    bar.end();
    drop(pointer);
    drop(shell_back);
    drop(back);
    assert!(!ghosted());
    // Explorer started with auto-hide on and saved it: one that crashes
    // later must not bring it back.
    assert_eq!(saved_auto_hide(), user);
}

/// Whether auto-hide is on in the settings Explorer starts with.
fn saved_auto_hide() -> bool {
    let explorer = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(explorer)
        .and_then(|key| key.get_raw_value("Settings"))
        .is_ok_and(|saved| saved.bytes[8] & 1 != 0)
}

/// `04` S2 on this screen, in English and Arabic: the clock stands where
/// Windows 11's does, after the network, volume and battery (8 DIP) and
/// before the bell (4 DIP); docked to a corner it ends at the screen's
/// edge with nothing between, either corner; the 12/24 hours switch shows
/// in the next frame; and between two ticks the bar's thread does nothing.
#[test]
fn the_clock_stands_where_its_placement_says() {
    use vanta::home::bar_layout::{BELL_GAP, STATUS_GAP};
    use vanta::home::clock;
    use vanta_core::clock::{Clock, Corner, Hours, Place};
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    if shell().is_none() {
        eprintln!("no Windows taskbar here: nothing to take over");
        return;
    }
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for lang in ["en", "ar"] {
        speak(lang);
        let rtl = lang == "ar";
        set_layout(&dir, "windows", false, false);
        clock::set(|c| *c = Clock::default());
        app.set_bar(true).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            bar::taken()
                && main_bar().is_some_and(|w| {
                    frame_of(&w, "Clock").is_some() && frame_of(&w, "Bell").is_some()
                })
                && !vanta::home::bar_apps::loading()
        }));
        settle(&app);
        let w = main_bar().unwrap();
        let width = w.size().0;
        let get = |name: &str| frame_of(&w, name).unwrap_or_else(|| panic!("{lang}: {name}"));
        let (status, at, bell) = (get("Status"), get("Clock"), get("Bell"));
        let (before, after) = if rtl {
            (status.x - (at.x + at.w), at.x - (bell.x + bell.w))
        } else {
            (at.x - (status.x + status.w), bell.x - (at.x + at.w))
        };
        assert!((before - BELL_GAP).abs() < 0.5, "{lang}: {before}");
        assert!((after - STATUS_GAP).abs() < 0.5, "{lang}: {after}");
        assert!(at.w > 40.0 && at.h > 40.0, "{lang}: {at:?}");
        // Docked: against the screen's edge, nothing between.
        for corner in [Corner::Right, Corner::Left] {
            clock::set(|c| {
                c.place = Place::Corner;
                c.corner = corner;
            });
            let flush = |w: &vanta_ui::Window| {
                frame_of(w, "Clock").is_some_and(|r| match corner {
                    Corner::Right => (r.x + r.w - width).abs() < 0.5,
                    Corner::Left => r.x.abs() < 0.5,
                })
            };
            assert!(
                turn_until(&app, Duration::from_secs(5), || main_bar()
                    .is_some_and(|w| flush(&w))),
                "{lang} {corner:?}: {:?}",
                main_bar().map(|w| items_of(&w))
            );
        }
        clock::set(|c| c.place = Place::Bar);
        settle(&app);
        // 12 to 24 hours: drawn in the next frame. Another program at work
        // can hold one of them up, not three.
        let took: Vec<Duration> = (0..3)
            .map(|_| {
                clock::set(|c| c.hours = Hours::H12);
                settle(&app);
                let twelve = clock::painted();
                assert!(
                    twelve.as_ref().is_some_and(|(_, ampm)| ampm.is_some()),
                    "{lang}: {twelve:?}"
                );
                let asked = Instant::now();
                clock::set(|c| c.hours = Hours::H24);
                assert!(
                    turn_until(&app, Duration::from_secs(2), || clock::painted()
                        .is_some_and(|(_, ampm)| ampm.is_none())),
                    "{lang}: still {:?}",
                    clock::painted()
                );
                let (time, _) = clock::painted().unwrap();
                let hour: u32 = time.split(':').next().unwrap().parse().unwrap();
                assert_eq!(hour, clock::now().hour, "{lang}: {time}");
                asked.elapsed()
            })
            .collect();
        eprintln!("{lang}: 12 to 24 hours shown in {took:?}");
        let soonest = took.iter().min().unwrap();
        assert!(*soonest < Duration::from_millis(100), "{lang}: {took:?}");
        // Between two ticks: no time on the bar's thread. Seconds off,
        // five seconds within one minute. What another program does
        // meanwhile (a window that comes, an icon that changes) is work
        // too, but not every time: one quiet spell of three is enough.
        let quiet = (0..3).any(|_| {
            settle(&app);
            if clock::now().second > 50 {
                turn_until(&app, Duration::from_secs(12), || clock::now().second < 5);
                settle(&app);
            }
            // One wait on the thread's messages, as the app's loop waits
            // (S1's idle measure).
            let ui = app.ui().unwrap();
            let open = bar::tasks();
            let (redraws, used) = (ui.surfaces().redraws(), cpu());
            app.turn(Duration::from_secs(5)).unwrap();
            let (redrawn, spent) = (ui.surfaces().redraws() - redraws, cpu() - used);
            let same = bar::tasks() == open;
            eprintln!("{lang}: 5 s between ticks: {spent:?} processor time, {redrawn} redraws, the same windows open: {same}");
            redrawn == 0 && spent <= Duration::from_millis(10)
        });
        assert!(quiet, "{lang}: never at rest between two ticks");
        app.set_bar(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(10), || !bar::taken()
            && bar::screens() == 0));
    }
    clock::set(|c| *c = Clock::default());
    speak("en");
    assert!(turn_until(
        &app,
        Duration::from_secs(10),
        || !bar::holds_ui()
    ));
    app.quit();
    app.end();
    drop(back);
    assert!(!ghosted());
}

/// S2 without the bar (`04` S2), with Windows' clock turned off in its own
/// Settings beforehand (by hand, or the gate's script): the clock stands on
/// the taskbar beside the notification area, on the apps' side, as tall as
/// the taskbar, in each language; it goes when the mode is turned off. The
/// taskbar is written to `VANTA_SHOTS` (`free-<lang>`) when it is set.
#[test]
#[ignore = "needs Windows' clock turned off in its Settings"]
fn the_clock_stands_on_the_taskbar_without_the_bar() {
    use vanta::home::{clock, clock_free};
    use vanta_core::clock::Clock;
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data();
    guard_beside();
    let back = Back(dir.clone());
    taskbar::give_back(&dir);
    assert!(clock_free::supported());
    let (taskbar, tray, shown) = clock_free::main_area().expect("Windows' taskbar");
    assert!(!shown, "Windows' clock is turned off in its Settings first");
    let tray = tray.expect("its notification area");
    let out = std::env::var("VANTA_SHOTS").ok();
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for lang in ["en", "ar"] {
        speak(lang);
        clock::set(|c| {
            *c = Clock {
                free: true,
                ..Clock::default()
            }
        });
        app.follow_clock();
        assert!(turn_until(&app, Duration::from_secs(10), || {
            clock_free::standing().len() == 1
        }));
        settle(&app);
        let at = clock_free::standing()[0];
        assert_eq!((at.top, at.bottom), (taskbar.top, taskbar.bottom), "{lang}");
        assert!(
            at.left >= taskbar.left && at.right <= taskbar.right,
            "{lang}"
        );
        if (tray.left + tray.right) / 2 > (taskbar.left + taskbar.right) / 2 {
            assert_eq!(at.right, tray.left, "{lang}");
        } else {
            assert_eq!(at.left, tray.right, "{lang}");
        }
        if let Some(out) = &out {
            std::fs::create_dir_all(out).unwrap();
            write_screen(taskbar, out, &format!("free-{lang}"));
        }
    }
    clock::set(|c| *c = Clock::default());
    assert!(turn_until(&app, Duration::from_secs(5), || {
        clock_free::standing().is_empty() && !clock_free::holds_ui()
    }));
    speak("en");
    app.quit();
    app.end();
    drop(back);
    assert!(!ghosted());
}
