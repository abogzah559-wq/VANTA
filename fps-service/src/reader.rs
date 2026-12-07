//! Reading the service's block from the app (any user may read it).
#![allow(unsafe_code)]

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::{AppFrames, Block, MAGIC, MAPPING_NAME};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The service's block, opened once it exists.
pub struct Reader {
    view: Option<(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS)>,
    next_try_ms: u64,
    /// The service's "someone wants frame rates" event, once opened.
    wanted: Option<HANDLE>,
    wanted_try_ms: u64,
}

// SAFETY: the handle and the read-only view are only used through `&mut
// self`, never shared between threads at the same time.
unsafe impl Send for Reader {}

impl Default for Reader {
    fn default() -> Self {
        Self::new()
    }
}

impl Reader {
    pub fn new() -> Self {
        Self {
            view: None,
            next_try_ms: 0,
            wanted: None,
            wanted_try_ms: 0,
        }
    }

    /// Tells the service frame rates are wanted now. It measures (a trace
    /// of every program's frames) only while it is told so about once a
    /// second, and rests otherwise: call this each time the rates will be
    /// shown or kept, and not at all when nobody looks at them.
    pub fn want(&mut self) {
        use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
        if self.wanted.is_none() {
            // SAFETY: no arguments.
            let now = unsafe { GetTickCount64() };
            if now < self.wanted_try_ms {
                return;
            }
            self.wanted_try_ms = now + 5_000;
            let name = wide(crate::WANTED_NAME);
            // SAFETY: `name` is NUL-terminated and outlives the call.
            self.wanted =
                unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) }.ok();
        }
        if let Some(event) = self.wanted {
            // SAFETY: the event opened above.
            if unsafe { SetEvent(event) }.is_err() {
                // The service went away: open its event again later.
                // SAFETY: closing the handle opened above, once.
                unsafe {
                    let _ = CloseHandle(event);
                }
                self.wanted = None;
            }
        }
    }

    fn open(&mut self, now: u64) {
        if self.view.is_some() || now < self.next_try_ms {
            return;
        }
        // Not running (not installed, or stopped): look again in a while.
        self.next_try_ms = now + 5_000;
        let name = wide(MAPPING_NAME);
        // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
        // call; a failure is returned as an error.
        let Ok(handle) =
            (unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())) })
        else {
            return;
        };
        // SAFETY: `handle` is a valid mapping handle opened above; the view
        // covers exactly one `Block`, which the service created at that size.
        let view =
            unsafe { MapViewOfFile(handle, FILE_MAP_READ, 0, 0, std::mem::size_of::<Block>()) };
        if view.Value.is_null() {
            // SAFETY: closing the handle opened above, once.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return;
        }
        self.view = Some((handle, view));
    }

    /// A consistent copy of the block, or `None` while the service isn't
    /// running.
    pub fn read(&mut self) -> Option<Block> {
        // SAFETY: no arguments.
        let now = unsafe { GetTickCount64() };
        self.open(now);
        let (_, view) = self.view.as_ref()?;
        let ptr = view.Value.cast::<Block>();
        for _ in 0..4 {
            // SAFETY: `ptr` points at a mapped `Block` for as long as the
            // view exists; volatile reads because another process writes it.
            // `seq` is odd while it is being written, and read again after
            // the copy: an unchanged even value means a whole snapshot.
            let (before, block, after) = unsafe {
                let before = std::ptr::read_volatile(std::ptr::addr_of!((*ptr).seq));
                std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
                let block = std::ptr::read_volatile(ptr);
                std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
                let after = std::ptr::read_volatile(std::ptr::addr_of!((*ptr).seq));
                (before, block, after)
            };
            if before == after && before % 2 == 0 && block.magic == MAGIC {
                return Some(block);
            }
        }
        None
    }

    /// The frame rate of the program in the foreground, if it is drawing.
    pub fn foreground(&mut self) -> Option<AppFrames> {
        // Never this app's own windows: its frame rate means nothing.
        let pid = foreground_pid().filter(|&p| p != std::process::id())?;
        let block = self.read()?;
        // SAFETY: no arguments.
        let now = unsafe { GetTickCount64() };
        // Events reach the service in buffers flushed once a second.
        block.find(pid, now, 2_500)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(event) = self.wanted.take() {
            // SAFETY: closing the event `want` opened, once.
            unsafe {
                let _ = CloseHandle(event);
            }
        }
        if let Some((handle, view)) = self.view.take() {
            // SAFETY: unmapping and closing what `open` mapped, once each.
            unsafe {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(handle);
            }
        }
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
