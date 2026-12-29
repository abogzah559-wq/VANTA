//! The tray's watch beside other programs' windows.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use vanta_shell::tray::Watch;
use windows::core::w;
use windows::Win32::System::Memory::{
    GetProcessHeaps, HeapLock, HeapUnlock, HeapWalk, PROCESS_HEAP_ENTRY,
};
use windows::Win32::System::SystemServices::PROCESS_HEAP_ENTRY_BUSY;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, ShowWindow, MSG, PM_REMOVE,
    SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Windows another program opens in all, and how many at a time.
const WINDOWS: usize = 200;
const AT_A_TIME: usize = 50;

/// The blocks this process holds in its heaps.
fn blocks() -> usize {
    let mut heaps = [Default::default(); 64];
    // SAFETY: this process's heaps, each locked while it is walked.
    unsafe {
        let n = (GetProcessHeaps(&mut heaps) as usize).min(heaps.len());
        let mut busy = 0;
        for heap in &heaps[..n] {
            if HeapLock(*heap).is_err() {
                continue;
            }
            let mut entry = PROCESS_HEAP_ENTRY::default();
            while HeapWalk(*heap, &mut entry).is_ok() {
                busy += usize::from(u32::from(entry.wFlags) & PROCESS_HEAP_ENTRY_BUSY != 0);
            }
            let _ = HeapUnlock(*heap);
        }
        busy
    }
}

/// Serves this thread's messages for `long`.
fn rest(long: Duration) {
    let start = Instant::now();
    while start.elapsed() < long {
        let mut message = MSG::default();
        // SAFETY: this thread's own messages.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "the other program of `other_programs_windows_leave_nothing_behind`"]
fn opens_and_closes_windows() {
    for _ in 0..WINDOWS / AT_A_TIME {
        let mut windows = Vec::new();
        for i in 0..AT_A_TIME {
            // SAFETY: a window of this thread's, left of every screen.
            unsafe {
                let window = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("Static"),
                    w!("VANTA test window"),
                    WS_POPUP,
                    -30000,
                    i as i32 * 10,
                    8,
                    8,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                windows.push(window);
            }
            // One after another, as a user's: UI Automation passes over some
            // of those that come at once.
            rest(Duration::from_millis(10));
        }
        rest(Duration::from_millis(300));
        for window in windows {
            // SAFETY: the window made above.
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
}

/// While a program follows an event of UI Automation, it keeps an entry for
/// every window that opens on the computer, until the program ends. VANTA's
/// watch of the taskbar did.
#[test]
fn other_programs_windows_leave_nothing_behind() {
    let watch = Watch::new(0, 0).unwrap();
    let start = Instant::now();
    while watch
        .snapshot()
        .part(vanta_shell::tray::Part::Clock)
        .is_none()
    {
        if start.elapsed() > Duration::from_secs(15) {
            eprintln!("no taskbar of Windows 11 to read here");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let others = || {
        let ended = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "opens_and_closes_windows"])
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(ended.success());
        std::thread::sleep(Duration::from_secs(1));
    };
    // What is made once is there after the first time.
    others();
    let before = blocks();
    others();
    let after = blocks();
    println!("{before} blocks, {after} after {WINDOWS} more windows");
    assert!(
        after < before + WINDOWS / 4,
        "{before} blocks became {after} with {WINDOWS} windows of another program"
    );
}
