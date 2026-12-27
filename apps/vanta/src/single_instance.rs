//! One `vanta` at a time.
//!
//! A named mutex, created before anything else at the start, says whether
//! this copy is the first: `CreateMutexW` with `ERROR_ALREADY_EXISTS` leaves
//! no moment in which two copies started together both think so. A named
//! event is how a later copy, started by the user, asks the first to show its
//! window before it ends. The event is there from before the mutex and stays
//! set until it is heard, so a VANTA still starting is asked too and answers
//! once it listens ([`listen_for_show`]). Another named event asks it to
//! quit: the installer's, before it changes VANTA's files.

#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

/// `Local\com.vanta.app.SingleInstance` for the installed copy; a copy with
/// a data folder of its own uses its own name (`vanta_core::paths::instance`).
fn mutex_name() -> String {
    format!("Local\\{}.SingleInstance", vanta_core::paths::instance())
}
/// Set by a second launch: the running instance opens its window.
fn show_event_name() -> String {
    format!("Local\\{}.Show", vanta_core::paths::instance())
}

/// Set by the installer: the running instance quits.
fn quit_event_name() -> String {
    format!("Local\\{}.Quit", vanta_core::paths::instance())
}

/// Makes this copy the one that runs, or finds that another is: then it is
/// asked to show its window when `show` (the user started this one, not
/// Windows), and the answer is `true`: the caller should end at once.
pub fn ensure_single_instance(show: bool) -> bool {
    another_runs(&mutex_name(), &show_event_name(), show)
}

/// [`ensure_single_instance`] by any names (the tests').
fn another_runs(mutex: &str, event: &str, show: bool) -> bool {
    // First, so that it is there for whoever finds the mutex taken.
    let event = show_event(event);
    if acquire_named_mutex(mutex) {
        return false;
    }
    if let (true, Some(event)) = (show, event) {
        // The user started this one: the first may come in front in its
        // place (Windows would only flash its taskbar button).
        // SAFETY: a plain call, and the event made above.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetEvent(event);
        }
    }
    true
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// The event `name`, made when it is not there; auto-reset. Its handle is
/// never closed: Windows does, when the process ends.
fn show_event(name: &str) -> Option<HANDLE> {
    let name = wide(name);
    // SAFETY: a NUL-terminated name; auto-reset, not signalled.
    unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) }.ok()
}

/// In the running instance: calls `show` each time VANTA is started
/// again, from a thread of its own.
pub fn listen_for_show(show: impl Fn() + Send + 'static) {
    listen(&show_event_name(), show);
}

/// In the running instance: calls `quit` when the installer asks for it.
pub fn listen_for_quit(quit: impl Fn() + Send + 'static) {
    listen(&quit_event_name(), quit);
}

/// Asks the VANTA that runs to quit; false when none listens (0.1.0 does
/// not).
pub fn ask_to_quit() -> bool {
    ask(&quit_event_name())
}

/// Sets the event `name`, when somebody made it.
fn ask(name: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    let name = wide(name);
    // SAFETY: a NUL-terminated name; the handle is closed once.
    unsafe {
        let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) else {
            return false;
        };
        let asked = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        asked
    }
}

fn listen(name: &str, show: impl Fn() + Send + 'static) {
    let Some(event) = show_event(name) else {
        return;
    };
    let event = event.0 as isize;
    let _ = std::thread::Builder::new()
        .name("asked".into())
        .spawn(move || loop {
            let handle = HANDLE(event as *mut _);
            // SAFETY: the event handle above, never closed.
            let r = unsafe { WaitForSingleObject(handle, INFINITE) };
            if r.0 != 0 {
                return;
            }
            show();
        });
}

/// Atomically creates (or opens) the named mutex and reports whether this
/// process was first to do so. The handle is intentionally never closed:
/// Windows releases it when the process exits, keeping the mutex held for
/// the process's whole lifetime.
fn acquire_named_mutex(name: &str) -> bool {
    let name_w = wide(name);
    // SAFETY: name_w is null-terminated; no security attributes and
    // initial-owner false are valid per CreateMutexW's contract. The
    // handle is never closed (see above); GetLastError is read right after.
    unsafe {
        if CreateMutexW(None, false, PCWSTR(name_w.as_ptr())).is_err() {
            // Creation failed outright (rare): don't block startup on it.
            return true;
        }
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// #702: the named mutex: the first caller gets it, a second one sees
    /// it taken.
    #[test]
    fn the_first_takes_the_mutex_and_a_second_sees_it_taken() {
        let name = format!("Local\\com.vanta.app.test-702-{}", std::process::id());
        assert!(acquire_named_mutex(&name), "the first caller is first");
        assert!(!acquire_named_mutex(&name), "a second caller sees it taken");
    }

    /// The installer's question is heard, and nobody is asked where none
    /// listens.
    #[test]
    fn the_one_that_runs_is_asked_to_quit() {
        let event = format!("Local\\com.vanta.app.test-quit-{}", std::process::id());
        assert!(!ask(&event), "no VANTA");
        let (tx, asked) = channel();
        listen(&event, move || {
            let _ = tx.send(());
        });
        assert!(ask(&event));
        assert!(asked.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    /// VANTA started by the user while the copy Windows started is not
    /// ready yet: it is asked all the same, and shows its window once it
    /// listens. A copy started by Windows asks for nothing.
    #[test]
    fn a_copy_that_is_still_starting_is_asked_to_show_too() {
        let id = std::process::id();
        let mutex = format!("Local\\com.vanta.app.test-once-{id}");
        let event = format!("Local\\com.vanta.app.test-show-{id}");
        assert!(!another_runs(&mutex, &event, false), "the first runs");
        assert!(another_runs(&mutex, &event, true), "a second ends");

        let (tx, shown) = channel();
        listen(&event, move || {
            let _ = tx.send(());
        });
        let long = Duration::from_secs(10);
        assert!(shown.recv_timeout(long).is_ok(), "asked before it listened");
        assert!(another_runs(&mutex, &event, false), "Windows' start");
        let short = Duration::from_millis(200);
        assert!(shown.recv_timeout(short).is_err(), "asks for nothing");
        assert!(another_runs(&mutex, &event, true));
        assert!(shown.recv_timeout(long).is_ok(), "asked while it listens");
    }
}
