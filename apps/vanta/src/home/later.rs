//! A wait for a time far away: the weekly health check's (`07` P7) and the
//! daily look for updates' (`07` P8).
//!
//! A thread waits on one absolute time, without waking before it
//! (`docs/timers.md`): a computer asleep then is late, not skipped. It asks
//! for the next time after each, and ends when its [`Wait`] is dropped.
//!
//! `#![allow(unsafe_code)]`: the waitable timer has no safe wrapper.
#![allow(unsafe_code)]

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    INFINITE, TIMER_ALL_ACCESS,
};

/// Now, seconds since 1970.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A handle closed when dropped.
struct Handle(HANDLE);

// SAFETY: an event's or a timer's handle may be used from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above; it is only closed by Drop.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle this value owns, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The thread that waits; dropped, it ends.
pub struct Wait(Arc<Handle>);

impl Drop for Wait {
    fn drop(&mut self) {
        // SAFETY: a live event of this value's.
        let _ = unsafe { SetEvent(self.0 .0) };
    }
}

impl Wait {
    /// Calls `come` at each time `next` gives (seconds since 1970), on a
    /// thread named `name`. None when Windows gives no thread or event.
    pub fn start(
        name: &str,
        mut next: impl FnMut() -> i64 + Send + 'static,
        mut come: impl FnMut() + Send + 'static,
    ) -> Option<Wait> {
        // SAFETY: an unnamed event, closed by its Handle.
        let end = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(h) => Arc::new(Handle(h)),
            Err(e) => {
                crate::log::error(name, &e);
                return None;
            }
        };
        let theirs = Arc::clone(&end);
        let started = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                while until(next(), &theirs) {
                    come();
                }
            });
        match started {
            Ok(_) => Some(Wait(end)),
            Err(e) => {
                crate::log::error(name, &e);
                None
            }
        }
    }
}

/// Seconds since 1970 as Windows' absolute time (100 ns since 1601).
fn windows_time(at: i64) -> i64 {
    (at + 11_644_473_600) * 10_000_000
}

/// Waits until `at` (seconds since 1970), through sleep; false when `end`
/// is set first.
fn until(at: i64, end: &Handle) -> bool {
    // SAFETY: an unnamed timer closed by its Handle; the due time is read
    // during the call; both handles live through the wait.
    unsafe {
        let timer = match CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0) {
            Ok(h) => Handle(h),
            Err(e) => {
                crate::log::error("wait", &e);
                return false;
            }
        };
        let when = windows_time(at);
        if let Err(e) = SetWaitableTimer(timer.0, &when, 0, None, None, false) {
            crate::log::error("wait", &e);
            return false;
        }
        let woke = WaitForMultipleObjects(&[end.0, timer.0], false, INFINITE);
        woke.0 == WAIT_OBJECT_0.0 + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn the_wait_ends_at_its_time_or_when_told() {
        // SAFETY: an unnamed event, closed by its Handle.
        let end = Handle(unsafe { CreateEventW(None, true, false, None) }.unwrap());
        assert!(until(now(), &end), "its time has come");
        let end = Arc::new(end);
        let theirs = Arc::clone(&end);
        let started = Instant::now();
        let waits = std::thread::spawn(move || until(now() + 3600, &theirs));
        // SAFETY: a live event.
        unsafe { SetEvent(end.0) }.unwrap();
        assert!(!waits.join().unwrap(), "told to end");
        assert!(started.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn each_time_is_asked_for_after_the_one_before_it() {
        let (say, heard) = mpsc::channel();
        let mut times = vec![now() + 3600, now() - 5, now() - 9];
        let wait = Wait::start(
            "test-wait",
            move || times.pop().unwrap(),
            move || say.send(()).unwrap(),
        );
        assert!(wait.is_some());
        for _ in 0..2 {
            heard.recv_timeout(Duration::from_secs(60)).unwrap();
        }
        assert!(heard.try_recv().is_err(), "the third is an hour away");
        // Dropped, its thread ends, and with it what it held.
        drop(wait);
        let gone = heard.recv_timeout(Duration::from_secs(60));
        assert_eq!(gone, Err(mpsc::RecvTimeoutError::Disconnected));
    }
}
