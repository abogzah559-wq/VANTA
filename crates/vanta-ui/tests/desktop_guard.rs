//! The guard that keeps a test from holding the user's screen
//! (`common/desktop_guard.rs`): on 2026-12-24 a graphics driver hung, the
//! compositor drew once in twenty seconds, and the tests went on for a
//! quarter of an hour, opening windows over everything.
//!
//! Each case runs in a process of its own with a stand-in for what hangs
//! and for the screen: nothing is shown on the real one.

#![cfg(windows)]
#![allow(unsafe_code)]

mod common;

use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::desktop_guard::{covers, start_with, Watch, ENDED, SILENT};
use windows::core::w;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, ShowWindow, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Set for a process that is one of the cases below.
const CASE: &str = "VANTA_GUARD_CASE";
/// Longer than any of them may live.
const LONG: Duration = Duration::from_secs(15);

/// Runs the case `name` in a process of its own.
fn case(name: &str) -> (Output, Duration) {
    let begun = Instant::now();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--ignored", "--nocapture"])
        .env(CASE, "1")
        .output()
        .unwrap();
    (out, begun.elapsed())
}

fn is_case() -> bool {
    std::env::var_os(CASE).is_some()
}

/// It was ended in `within`, and says why.
fn ended(name: &str, within: Duration, why: &str) -> String {
    let (out, took) = case(name);
    let (said, errors) = (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    );
    assert_eq!(out.status.code(), Some(ENDED), "{said}\n{errors}");
    assert!(errors.contains(why), "{errors}");
    assert!(took < within, "{took:?}");
    assert!(!said.contains("went on"), "{said}");
    said
}

static HANGS: AtomicBool = AtomicBool::new(false);

fn stand_in() {
    while HANGS.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Left of every screen.
fn pretend_screen() -> RECT {
    let (left, top) = common::offscreen();
    RECT {
        left,
        top,
        right: left + 1000,
        bottom: top + 600,
    }
}

fn window(width: i32) {
    // In pixels, as the guard looks at it.
    // SAFETY: changes only how this thread's windows see the scale.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let s = pretend_screen();
    let kind = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    // SAFETY: a system class; the window is this thread's, and goes with
    // the process.
    unsafe {
        let hwnd = CreateWindowExW(
            kind,
            w!("STATIC"),
            w!("VANTA test"),
            WS_POPUP,
            s.left,
            s.top,
            width,
            600,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

#[test]
#[ignore = "a case of the tests below"]
fn hangs_later() {
    if !is_case() {
        return;
    }
    start_with(Watch {
        answers: stand_in,
        ..Watch::default()
    });
    // What it started goes with it.
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["lives_on", "--exact", "--ignored"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    println!("child {}", child.id());
    window(100);
    HANGS.store(true, Ordering::SeqCst);
    let _ = child.wait();
    println!("went on");
}

#[test]
#[ignore = "a case of the tests below"]
fn lives_on() {
    if is_case() {
        std::thread::sleep(LONG);
    }
}

#[test]
#[ignore = "a case of the tests below"]
fn hangs_from_the_start() {
    if !is_case() {
        return;
    }
    HANGS.store(true, Ordering::SeqCst);
    start_with(Watch {
        answers: stand_in,
        ..Watch::default()
    });
    println!("went on");
}

fn stands_over(width: i32, limit: Duration) {
    start_with(Watch {
        screens: || vec![pretend_screen()],
        covers: limit,
        ..Watch::default()
    });
    window(width);
}

#[test]
#[ignore = "a case of the tests below"]
fn covers_the_screen() {
    if is_case() {
        stands_over(1000, Duration::from_secs(1));
        std::thread::sleep(LONG);
        println!("went on");
    }
}

#[test]
#[ignore = "a case of the tests below"]
fn leaves_the_screen_free() {
    if is_case() {
        stands_over(400, Duration::from_secs(1));
        std::thread::sleep(Duration::from_secs(4));
        println!("went on");
    }
}

#[test]
fn a_hung_desktop_ends_the_test_and_what_it_started() {
    // The limit, two looks, and the processes' own start.
    let within = SILENT + Duration::from_secs(4);
    let said = ended("hangs_later", within, "does not answer");
    let child = said.split("child ").nth(1).expect("its child's number");
    let digits: String = child.chars().take_while(char::is_ascii_digit).collect();
    let child: u32 = digits.parse().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!common::desktop_guard::is_running(child), "{child}");
}

#[test]
fn no_test_begins_on_a_hung_desktop() {
    let within = SILENT + Duration::from_secs(3);
    ended("hangs_from_the_start", within, "nothing begins");
}

#[test]
fn a_window_is_not_left_over_a_screen() {
    let within = Duration::from_secs(6);
    ended("covers_the_screen", within, "over a screen for too long");
    let (out, _) = case("leaves_the_screen_free");
    assert!(out.status.success(), "a smaller one stays");
}

#[test]
fn half_a_screen_counts_as_covered() {
    let r = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let screens = [r(0, 0, 1920, 1080), r(1920, 0, 4480, 1440)];
    assert!(covers(r(0, 0, 1920, 1080), &screens));
    // A maximized window's edges are past the screen's.
    assert!(covers(r(-8, -8, 1928, 1040), &screens));
    assert!(covers(r(960, 0, 1920, 1080), &screens));
    assert!(!covers(r(1395, 12, 1908, 1028), &screens), "the panel");
    assert!(!covers(r(-4000, 0, -2000, 1080), &screens));
    assert!(covers(r(1920, 0, 4480, 1440), &screens), "the second one");
}
