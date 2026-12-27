//! A thread that waits for its windows' messages, or for a while.

#![allow(unsafe_code)]

use std::time::Duration;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    QS_ALLINPUT,
};

/// Handles what Windows sent this thread's windows, then sleeps until
/// `wait` has passed or something arrives.
pub fn rest(wait: Duration) {
    // SAFETY: this thread's own message queue.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32, QS_ALLINPUT);
    }
}
