//! The thread beside the audio engine's own (`06` M2): there the chains are
//! made and the models work ([`vanta_audio::keeper`]), at the priority
//! Windows gives to sound. It is there as long as a program listens to the
//! microphone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta_audio::keeper::Keeper;
use windows::core::{w, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};

use crate::off;
use crate::small::Small;

/// How often the switch in the registry is looked at (`06` M7).
const SWITCH: Duration = Duration::from_secs(1);

/// An object of Windows' that is closed once.
struct Owned(HANDLE);

// SAFETY: events and timers are any thread's.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub struct Aside {
    stop: Arc<Owned>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Aside {
    /// `off` is what the switch says, from now on.
    pub fn new<K>(keeper: K, off: Arc<AtomicBool>) -> Result<Aside>
    where
        K: FnOnce() -> Keeper + Send + 'static,
    {
        // SAFETY: a new event and a new timer, nobody else's.
        let (stop, timer) = unsafe {
            let stop = Owned(CreateEventW(None, true, false, None)?);
            let access = TIMER_ALL_ACCESS.0;
            let fine = CREATE_WAITABLE_TIMER_HIGH_RESOLUTION;
            // Windows before 10 1803 has no fine ones.
            let timer = CreateWaitableTimerExW(None, None, fine, access)
                .or_else(|_| CreateWaitableTimerExW(None, None, 0, access))?;
            (Arc::new(stop), Owned(timer))
        };
        let stopped = Arc::clone(&stop);
        let is_set = off::looker();
        let work = move || {
            let timer = timer;
            let mut task = 0;
            // SAFETY: undone below, on this thread.
            let sound = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) };
            let _small = Small::flushed();
            let mut keeper = keeper();
            let mut looked = Instant::now();
            loop {
                if looked.elapsed() >= SWITCH {
                    looked = Instant::now();
                    off.store(is_set(), Ordering::Relaxed);
                }
                let rests = keeper.turn();
                if wait(&stopped, &timer, rests) {
                    break;
                }
            }
            if let Ok(sound) = sound {
                // SAFETY: what was given above, once.
                let _ = unsafe { AvRevertMmThreadCharacteristics(sound) };
            }
        };
        let named = std::thread::Builder::new().name("vanta-microphone".into());
        let thread = named.spawn(work).map_err(windows::core::Error::from)?;
        Ok(Aside {
            stop,
            thread: Some(thread),
        })
    }
}

/// Waits so long; true: it is over.
fn wait(stop: &Owned, timer: &Owned, rests: Duration) -> bool {
    // From now on, in units of 100 ns.
    let due = -((rests.as_nanos() / 100) as i64).max(1);
    // SAFETY: both live as long as the thread that waits.
    unsafe {
        if SetWaitableTimer(timer.0, &due, 0, None, None, false).is_err() {
            return WaitForMultipleObjects(&[stop.0], false, INFINITE) == WAIT_OBJECT_0;
        }
        WaitForMultipleObjects(&[stop.0, timer.0], false, INFINITE) == WAIT_OBJECT_0
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        // SAFETY: open as long as this is.
        let _ = unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
