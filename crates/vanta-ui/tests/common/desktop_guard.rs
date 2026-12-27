//! Keeps a test from holding the user's screen. The process ends itself,
//! and what it started, as soon as Windows' desktop compositor (DWM)
//!
//! - does not answer for [`SILENT`]: the graphics driver hangs. Nothing is
//!   drawn then, no input seems to work, and each window more, a topmost
//!   one above all, only makes it worse. No process begins on such a
//!   desktop either;
//! - restarts: what made it fail would be sent to the new one again and
//!   again, and Windows gives up on the graphics driver after a few
//!   restarts;
//!
//! or one of its own windows covers a screen for longer than [`COVERS`].
//!
//! `common` starts it in every test program before its first test
//! ([`guard_from_the_start`]); programs that show windows for long call
//! [`start`].
#![allow(unsafe_code, dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessTimes, GetThreadTimes,
    OpenProcess, OpenThread, TerminateProcess, WaitForMultipleObjects, PROCESS_ACCESS_RIGHTS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

/// The exit code of a process that was ended here.
pub const ENDED: i32 = 70;
/// How long the compositor may take to answer: it does within a frame,
/// busy as the computer may be.
pub const SILENT: Duration = Duration::from_secs(3);
/// How long a window may cover half a screen or more.
pub const COVERS: Duration = Duration::from_secs(10);
/// Between two questions to the compositor, and between two looks.
const EVERY: Duration = Duration::from_millis(500);

/// What is watched, and for how long it may be (tests: stand-ins).
#[derive(Clone, Copy)]
pub struct Watch {
    /// Returns once the compositor has answered.
    pub answers: fn(),
    /// Where the screens are.
    pub screens: fn() -> Vec<RECT>,
    pub covers: Duration,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            answers: || {
                // SAFETY: no arguments. An error is an answer too: there
                // is no compositor to wait for.
                let _ = unsafe { DwmFlush() };
            },
            screens,
            covers: COVERS,
        }
    }
}

/// Starts it, once in a process. Returns when the compositor has answered.
pub fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if !compositors().is_empty() {
            start_with(Watch::default());
        }
    });
}

/// Starts it from the test program's own beginning, so that no test can
/// forget to.
macro_rules! guard_from_the_start {
    ($start:path) => {
        /// Run by the C runtime before `main`.
        #[used]
        #[link_section = ".CRT$XCU"]
        static GUARD_FROM_THE_START: extern "C" fn() = {
            extern "C" fn begin() {
                $start();
            }
            begin
        };
    };
}

/// When the compositor was last asked and has not answered yet, in
/// milliseconds since the start; 0 when it has.
struct Asked(AtomicU64);

pub fn start_with(watch: Watch) {
    let begun = Instant::now();
    let asked = Arc::new(Asked(AtomicU64::new(1)));
    let now = move || begun.elapsed().as_millis() as u64 + 1;
    let asks = Arc::clone(&asked);
    std::thread::spawn(move || {
        counts();
        loop {
            asks.0.store(now(), Ordering::SeqCst);
            (watch.answers)();
            asks.0.store(0, Ordering::SeqCst);
            std::thread::sleep(EVERY);
        }
    });
    // No window is made before it has answered once.
    while asked.0.load(Ordering::SeqCst) != 0 {
        if begun.elapsed() > SILENT {
            end("does not answer: nothing begins on a desktop that hangs");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let first = compositors();
    std::thread::spawn(move || {
        counts();
        // SAFETY: changes only how this thread sees windows: in pixels.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let restarted = restarts(first);
        let mut late = 0;
        let mut covered: Option<Instant> = None;
        loop {
            if restarted(EVERY) {
                end("restarted");
            }
            // Twice in a row: the first look after the computer slept
            // finds a question from before.
            let since = asked.0.load(Ordering::SeqCst);
            let silent = now().saturating_sub(since) > SILENT.as_millis() as u64;
            late = if since != 0 && silent { late + 1 } else { 0 };
            if late > 1 {
                end("does not answer");
            }
            if !covering(&(watch.screens)()) {
                covered = None;
            } else if covered.get_or_insert_with(Instant::now).elapsed() > watch.covers {
                end("has had a window of this test over a screen for too long");
            }
        }
    });
}

/// Whether the compositor is another one than `first`, waiting `every` for
/// it: on the processes when Windows allows that, else by looking.
fn restarts(first: Vec<u32>) -> impl Fn(Duration) -> bool {
    let handles: Vec<HANDLE> = first
        .iter()
        // SAFETY: a plain open for waiting; the handles are never closed,
        // the process ends with them.
        .filter_map(|&pid| unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok())
        .collect();
    move |every| {
        if !handles.is_empty() && handles.len() == first.len() {
            // SAFETY: live handles that outlive the wait.
            let woke = unsafe { WaitForMultipleObjects(&handles, false, every.as_millis() as u32) };
            return woke != WAIT_TIMEOUT;
        }
        std::thread::sleep(every);
        let now = compositors();
        !first.iter().all(|pid| now.contains(pid))
    }
}

/// Ends this process and those it started, at once: no thread is waited
/// for, one may be stuck in the driver.
fn end(why: &str) -> ! {
    eprintln!("the desktop compositor {why}: the test process stops here");
    end_children();
    // SAFETY: ends this process.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), ENDED as u32) };
    std::process::abort()
}

/// Every running process: its number, its parent's, and its name.
fn processes() -> Vec<(u32, u32, String)> {
    let mut found = Vec::new();
    // SAFETY: a process snapshot, read with an entry of the right size and
    // closed at the end.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let name = &entry.szExeFile;
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            let name = String::from_utf16_lossy(&name[..len]);
            found.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// The process ids of every running dwm.exe.
pub fn compositors() -> Vec<u32> {
    let all = processes().into_iter();
    all.filter(|(_, _, name)| name.eq_ignore_ascii_case("dwm.exe"))
        .map(|(pid, ..)| pid)
        .collect()
}

pub fn is_running(process: u32) -> bool {
    processes().iter().any(|(pid, ..)| *pid == process)
}

/// When a process began, in Windows' own ticks.
fn began(process: HANDLE) -> Option<u64> {
    let (mut a, mut b, mut c, mut d) = Default::default();
    // SAFETY: a live handle and four valid out slots.
    unsafe { GetProcessTimes(process, &mut a, &mut b, &mut c, &mut d) }.ok()?;
    Some(ticks(a))
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// Ends what this process started (a recorder that goes on keeps the
/// graphics card busy).
fn end_children() {
    // SAFETY: plain queries of this process.
    let (me, mine) = unsafe { (GetCurrentProcessId(), began(GetCurrentProcess())) };
    for (pid, parent, _) in processes() {
        if parent != me || pid == me {
            continue;
        }
        let rights: PROCESS_ACCESS_RIGHTS = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: a handle opened here and closed here.
        unsafe {
            let Ok(child) = OpenProcess(rights, false, pid) else {
                continue;
            };
            // Windows gives numbers out again: an older one is not ours.
            if began(child) >= mine {
                let _ = TerminateProcess(child, ENDED as u32);
            }
            let _ = CloseHandle(child);
        }
    }
}

/// Where the screens are, in pixels.
fn screens() -> Vec<RECT> {
    extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, all: LPARAM) -> BOOL {
        // SAFETY: the caller's vector, and the rectangle Windows gives.
        unsafe { (*(all.0 as *mut Vec<RECT>)).push(*r) };
        true.into()
    }
    let mut all: Vec<RECT> = Vec::new();
    // SAFETY: `all` outlives the call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Whether `window` covers half of a screen or more.
pub fn covers(window: RECT, screens: &[RECT]) -> bool {
    let area =
        |r: &RECT| i64::from((r.right - r.left).max(0)) * i64::from((r.bottom - r.top).max(0));
    screens.iter().any(|s| {
        let both = RECT {
            left: window.left.max(s.left),
            top: window.top.max(s.top),
            right: window.right.min(s.right),
            bottom: window.bottom.min(s.bottom),
        };
        area(s) > 0 && area(&both) * 2 >= area(s)
    })
}

/// Whether a window of this process that can be seen covers a screen.
fn covering(screens: &[RECT]) -> bool {
    extern "system" fn each(hwnd: HWND, all: LPARAM) -> BOOL {
        let mut pid = 0;
        // SAFETY: plain queries of a window, valid out slots, and the
        // caller's vector.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != GetCurrentProcessId()
                || !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
            {
                return true.into();
            }
            let mut cloaked = 0u32;
            let to = (&raw mut cloaked).cast();
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, to, size_of::<u32>() as u32);
            let mut r = RECT::default();
            if cloaked == 0 && GetWindowRect(hwnd, &mut r).is_ok() {
                (*(all.0 as *mut Vec<RECT>)).push(r);
            }
        }
        true.into()
    }
    let mut all: Vec<RECT> = Vec::new();
    // SAFETY: `all` outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all.into_iter().any(|w| covers(w, screens))
}

/// The guard's own threads.
static THREADS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn counts() {
    // SAFETY: no arguments.
    let id = unsafe { GetCurrentThreadId() };
    let mut threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
    threads.push(id);
}

/// The guard's own threads: a test that counts more finely than [`time`]
/// leaves them out itself.
pub fn threads() -> Vec<u32> {
    let threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
    threads.clone()
}

/// The processor time the guard's threads have used so far: the tests'
/// machinery, not the code they measure.
pub fn time() -> Duration {
    let threads = THREADS.lock().unwrap_or_else(PoisonError::into_inner);
    threads.iter().map(|&id| used(id)).sum()
}

fn used(thread: u32) -> Duration {
    let (mut a, mut b, mut kernel, mut user) = Default::default();
    // SAFETY: an open for reading the thread's times, closed at once; four
    // valid out slots.
    let read = unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, thread) else {
            return Duration::ZERO;
        };
        let read = GetThreadTimes(thread, &mut a, &mut b, &mut kernel, &mut user);
        let _ = CloseHandle(thread);
        read
    };
    match read {
        Ok(()) => Duration::from_nanos((ticks(kernel) + ticks(user)) * 100),
        Err(_) => Duration::ZERO,
    }
}
