//! The line to the recorder: its page, and the bells.

use std::sync::OnceLock;

use vanta_inside::page::{self, Page};
use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, FILE_MAP_WRITE,
    MEMORY_MAPPED_VIEW_ADDRESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, SetEvent, WaitForMultipleObjects, INFINITE,
    PROCESS_SYNCHRONIZE,
};

pub struct Line {
    page: *const Page,
    recorder: HANDLE,
}

// SAFETY: the page is of atomics, and handles are for any thread.
unsafe impl Send for Line {}
// SAFETY: as above.
unsafe impl Sync for Line {}

static LINE: OnceLock<Line> = OnceLock::new();

/// Keeps the line for the functions put in. False when there was one.
pub fn set(line: Line) -> bool {
    LINE.set(line).is_ok()
}

pub fn get() -> Option<&'static Line> {
    LINE.get()
}

impl Line {
    /// The page made for this process, by a recorder that is there.
    pub fn open() -> Option<Self> {
        // SAFETY: plain calls; the view is as large as the page, or none.
        unsafe {
            let name = HSTRING::from(page::name(GetCurrentProcessId()));
            let all = FILE_MAP_READ | FILE_MAP_WRITE;
            let map = OpenFileMappingW(all.0, false, &name).ok()?;
            let view = MapViewOfFile(map, all, 0, 0, size_of::<Page>());
            let _ = CloseHandle(map);
            if view.Value.is_null() {
                return None;
            }
            let page = view.Value.cast::<Page>().cast_const();
            let pid = (*page).recorder.load(std::sync::atomic::Ordering::SeqCst);
            let recorder = if (*page).is_ours() {
                OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok()
            } else {
                None
            };
            let Some(recorder) = recorder else {
                let _ = UnmapViewOfFile(view);
                return None;
            };
            Some(Self { page, recorder })
        }
    }

    /// The page. It stays until the library is gone.
    pub fn page(&self) -> &'static Page {
        // SAFETY: mapped in `open` and never unmapped while the library is
        // there: what reads it may be in the middle of it.
        unsafe { &*self.page }
    }

    /// Sleeps until the recorder asks for something. False when it is gone.
    pub fn wait(&self) -> bool {
        let ask = handle(&self.page().ask);
        // SAFETY: handles of this process; a wrong one is an error.
        unsafe { WaitForMultipleObjects(&[ask, self.recorder], false, INFINITE) == WAIT_OBJECT_0 }
    }

    /// There is a new picture.
    pub fn ring(&self) {
        // SAFETY: a handle of this process; a wrong one is an error.
        let _ = unsafe { SetEvent(handle(&self.page().bell)) };
    }
}

/// A handle on the page.
pub fn handle(on: &page::Handle) -> HANDLE {
    let n = on.load(std::sync::atomic::Ordering::SeqCst);
    HANDLE(n as usize as *mut _)
}

/// Lets go of the page as the library goes: nothing reads it any more.
impl Drop for Line {
    fn drop(&mut self) {
        // SAFETY: made in `open`.
        unsafe {
            let _ = CloseHandle(self.recorder);
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.page.cast_mut().cast(),
            });
        }
    }
}
