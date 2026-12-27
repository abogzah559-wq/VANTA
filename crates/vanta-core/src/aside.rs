//! Asking an object that lives in another process (`CoCreateInstance` with
//! Windows' own servers: the desktop's pictures, do not disturb) from a
//! thread with windows.
#![allow(unsafe_code)] // Entering COM has no safe wrapper.

/// Runs `ask` on a thread of its own, in COM's multithreaded apartment, and
/// waits for it.
///
/// A window's thread that asks by itself goes on taking what is posted to
/// it until the answer comes, in the middle of whatever it was doing: the
/// island's pages were made again while they were being opened. Here it
/// takes nothing until it has the answer.
pub fn aside<T: Send>(ask: impl FnOnce() -> T + Send) -> T {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    let asked = std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: a new thread of its own enters COM.
            let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let answer = ask();
            if entered {
                // SAFETY: once for the entry above; what `ask` made is let
                // go of.
                unsafe { CoUninitialize() };
            }
            answer
        })
        .join()
    });
    asked.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}
