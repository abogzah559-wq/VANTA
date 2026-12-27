//! Hears when Windows takes the effect away from the microphone (`06` M1):
//! a driver's update writes a microphone's effects anew, and "Audio
//! enhancements" can be turned off in Windows' own settings. One thread
//! while the effect is on, asleep until Windows says that the microphone's
//! key for its effects changed; no timer looks.
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::time::Duration;

use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Registry::{
    RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_NOTIFY,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
};
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};

use super::places::{self, Missing};

/// A driver writes many values: looked at once it has been quiet this long.
const QUIET: Duration = Duration::from_millis(1500);

struct Event(HANDLE);

// SAFETY: an event is any thread's.
unsafe impl Send for Event {}
// SAFETY: as above.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Event> {
        // SAFETY: a new event of this process, set back by whoever waits.
        unsafe { CreateEventW(None, false, false, None) }.map(Event)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: made above, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Watching ends when this is dropped.
pub struct Watch {
    stop: std::sync::Arc<Event>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watch {
    /// Calls `say` with what is missing of the effect on the microphone
    /// `guid` (nothing: it is there), first now, then whenever that is
    /// another. On a thread of its own.
    pub fn new(
        exe: PathBuf,
        guid: String,
        say: impl Fn(Option<Missing>) + Send + 'static,
    ) -> Result<Watch> {
        let stop = std::sync::Arc::new(Event::new()?);
        let theirs = std::sync::Arc::clone(&stop);
        let changed = Event::new()?;
        let work = move || {
            let mut last = None;
            loop {
                // Asked for before it is read: nothing is missed between.
                let key = listen(&guid, &changed);
                let now = super::missing(&exe, &guid);
                if last != Some(now) {
                    last = Some(now);
                    say(now);
                }
                // SAFETY: both events live as long as this thread.
                let woken =
                    unsafe { WaitForMultipleObjects(&[theirs.0, changed.0], false, INFINITE) };
                if let Some(key) = key {
                    // SAFETY: opened by `listen`, closed once.
                    let _ = unsafe { RegCloseKey(key) };
                }
                // The first one is `stop`, and so is any failure.
                if woken.0 != WAIT_OBJECT_0.0 + 1 {
                    return;
                }
                // SAFETY: as above.
                let stopped = unsafe { WaitForSingleObject(theirs.0, QUIET.as_millis() as u32) };
                if stopped == WAIT_OBJECT_0 {
                    return;
                }
            }
        };
        let named = std::thread::Builder::new().name("microphone-watch".into());
        let thread = named
            .spawn(work)
            .map_err(|_| windows::core::Error::from_thread())?;
        Ok(Watch {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: an event of this process.
        let _ = unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Has Windows set `changed` once the effects of the microphone `guid` are
/// others; without a key of its own, once any microphone's anything is. The
/// key it listens with, to be closed after.
fn listen(guid: &str, changed: &Event) -> Option<HKEY> {
    let mut key = HKEY::default();
    // SAFETY: the key is handed to the caller; the event outlives the wait.
    unsafe {
        let open = |path: &str, key: &mut HKEY| {
            let name = HSTRING::from(path);
            RegOpenKeyExW(HKEY_LOCAL_MACHINE, &name, None, KEY_NOTIFY, key).ok()
        };
        open(&places::effects_key(guid), &mut key)
            .or_else(|_| open(places::CAPTURE, &mut key))
            .ok()?;
        let asked = RegNotifyChangeKeyValue(
            key,
            true,
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
            Some(changed.0),
            true,
        );
        if asked.is_err() {
            let _ = RegCloseKey(key);
            return None;
        }
    }
    Some(key)
}
