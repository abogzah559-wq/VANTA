//! Reading the service's frame rates from the app (any user may read them).
#![allow(unsafe_code)]

use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::memory::{tick, Ask, Reads};
use crate::{AppFrames, Block};

/// The service's block, opened once it exists.
#[derive(Default)]
pub struct Reader {
    block: Reads<Block>,
    /// The service's "someone wants frame rates" event.
    wanted: Ask,
    /// Its "present modes as well" event.
    modes: Ask,
}

impl Reader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Tells the service frame rates are wanted now. It measures (a trace
    /// of every program's frames) only while it is told so about once a
    /// second, and rests otherwise: call this each time the rates will be
    /// shown or kept, and not at all when nobody looks at them.
    pub fn want(&mut self) {
        self.wanted.set(crate::WANTED_NAME);
    }

    /// Tells the service present modes are wanted as well ([`want`]
    /// too): the self-test and diagnostics only, as following them costs
    /// more than counting frames.
    ///
    /// [`want`]: Reader::want
    pub fn want_modes(&mut self) {
        self.want();
        self.modes.set(crate::MODES_WANTED_NAME);
    }

    /// A consistent copy of the block, or `None` while the service isn't
    /// running.
    pub fn read(&mut self) -> Option<Block> {
        self.block.read()
    }

    /// The frame rate of the program in the foreground, if it is drawing.
    pub fn foreground(&mut self) -> Option<AppFrames> {
        // Never this app's own windows: its frame rate means nothing.
        let pid = foreground_pid().filter(|&p| p != std::process::id())?;
        // Events reach the service in buffers flushed once a second.
        self.read()?.find(pid, tick(), 2_500)
    }
}

/// The process id of the foreground window.
pub fn foreground_pid() -> Option<u32> {
    // SAFETY: no arguments; a null window is checked below.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `hwnd` came from the system just now and `pid` is a valid
    // out-pointer; a stale window only yields 0.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}
