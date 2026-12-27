//! A block of shared memory the service writes and any program of a
//! signed-in user reads, and the event a reader asks with.
//!
//! Both are named, and made by the service: SYSTEM and administrators may
//! change them, everyone signed in may read the block and set the event,
//! nothing more. `seq` is odd while the block is written, so a reader can
//! tell a torn copy.
//!
//! `#![allow(unsafe_code)]`: named kernel objects and a mapped view have no
//! safe wrapper.
#![allow(unsafe_code)]

use std::marker::PhantomData;
use std::sync::atomic::{fence, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{CreateEventW, OpenEventW, SetEvent, EVENT_MODIFY_STATE};

/// How long after a failure an object of the service's is looked for again
/// (it is not installed, or stopped).
const AGAIN_MS: u64 = 5_000;

/// SYSTEM and administrators everything, authenticated users read.
const READ: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;AU)";
/// The same, authenticated users set (`EVENT_MODIFY_STATE`) and wait.
const SET: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x100002;;;AU)";

/// What every block begins with.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// Marks a block written by the layout it names.
    pub magic: u32,
    /// Odd while the writer is changing the block.
    pub seq: u32,
    /// `GetTickCount64` when written.
    pub written_ms: u64,
}

/// A block's layout.
///
/// # Safety
/// `repr(C)`, beginning with a [`Head`], with no padding, and any bytes
/// are a value of it.
pub unsafe trait Page: Copy {
    /// The shared memory's name.
    const NAME: &'static str;
    /// Its [`Head::magic`].
    const MAGIC: u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `GetTickCount64`: what the blocks' times are in.
pub fn tick() -> u64 {
    // SAFETY: no arguments.
    unsafe { GetTickCount64() }
}

/// Runs `make` with the security `sddl` describes.
fn secured<T>(
    sddl: &str,
    make: impl FnOnce(&SECURITY_ATTRIBUTES) -> windows::core::Result<T>,
) -> Result<T, String> {
    let sddl = wide(sddl);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl` is NUL-terminated; `sd` receives a LocalAlloc'd
    // descriptor freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| format!("security descriptor: {e}"))?;
    let made = make(&SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    });
    // SAFETY: freeing the descriptor allocated above, once.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sd.0)));
    }
    made.map_err(|e| e.to_string())
}

/// A view of a block, unmapped when dropped.
struct View<T> {
    handle: HANDLE,
    at: *mut T,
}

// SAFETY: the handle and the view belong to this value alone, and are used
// from one thread at a time.
unsafe impl<T: Page> Send for View<T> {}

impl<T: Page> View<T> {
    /// The first `size_of::<T>()` bytes of the mapping `handle`, closed
    /// with the view.
    fn map(handle: HANDLE, access: windows::Win32::System::Memory::FILE_MAP) -> Option<Self> {
        // SAFETY: a mapping's handle, owned; the view is one `T`, the size
        // the writer makes it.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, std::mem::size_of::<T>()) };
        if view.Value.is_null() {
            // SAFETY: the handle this owns, closed once.
            unsafe {
                let _ = CloseHandle(handle);
            }
            return None;
        }
        Some(Self {
            handle,
            at: view.Value.cast(),
        })
    }

    fn seq(&self) -> *mut u32 {
        // SAFETY: a `Page` begins with a `Head`; only the place is taken.
        unsafe { std::ptr::addr_of_mut!((*self.at.cast::<Head>()).seq) }
    }
}

impl<T> Drop for View<T> {
    fn drop(&mut self) {
        // SAFETY: unmapping and closing what this value owns, once each.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.at.cast(),
            });
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The writer's side of a block.
pub struct Written<T: Page>(View<T>);

impl<T: Page> Written<T> {
    /// Makes the block (or takes one left behind), `first` in it.
    pub fn create(first: &T) -> Result<Self, String> {
        let name = wide(&crate::object_name(T::NAME));
        let handle = secured(READ, |sa| {
            // SAFETY: a mapping of the page file; `sa` and `name` outlive
            // the call.
            unsafe {
                CreateFileMappingW(
                    HANDLE(-1isize as *mut core::ffi::c_void),
                    Some(sa),
                    PAGE_READWRITE,
                    0,
                    std::mem::size_of::<T>() as u32,
                    PCWSTR(name.as_ptr()),
                )
            }
        })
        .map_err(|e| format!("shared memory: {e}"))?;
        let view = View::<T>::map(handle, FILE_MAP_ALL_ACCESS)
            .ok_or_else(|| "shared memory: map failed".to_owned())?;
        // SAFETY: a writable view of one `T`; only this process writes it.
        unsafe { std::ptr::write_volatile(view.at, *first) };
        Ok(Self(view))
    }

    /// Writes `block`, its head's `seq` aside.
    pub fn publish(&mut self, block: &T) {
        let seq = self.0.seq();
        // SAFETY: a writable view of one `T` (see `create`); `seq` goes odd
        // before the block is written and even after. The copy written
        // carries the odd one.
        unsafe {
            let odd = std::ptr::read_volatile(seq) | 1;
            std::ptr::write_volatile(seq, odd);
            fence(Ordering::Release);
            let mut block = *block;
            (*std::ptr::addr_of_mut!(block).cast::<Head>()).seq = odd;
            std::ptr::write_volatile(self.0.at, block);
            fence(Ordering::Release);
            std::ptr::write_volatile(seq, odd.wrapping_add(1));
        }
    }
}

/// A reader's side of a block, opened once the service has made it.
pub struct Reads<T: Page> {
    view: Option<View<T>>,
    next_try_ms: u64,
    of: PhantomData<T>,
}

impl<T: Page> Default for Reads<T> {
    fn default() -> Self {
        Self {
            view: None,
            next_try_ms: 0,
            of: PhantomData,
        }
    }
}

impl<T: Page> Reads<T> {
    fn open(&mut self) {
        let now = tick();
        if self.view.is_some() || now < self.next_try_ms {
            return;
        }
        self.next_try_ms = now + AGAIN_MS;
        let name = wide(&crate::object_name(T::NAME));
        // SAFETY: `name` is NUL-terminated and outlives the call.
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, PCWSTR(name.as_ptr())) };
        self.view = handle.ok().and_then(|h| View::map(h, FILE_MAP_READ));
    }

    /// A whole copy of the block; none while the service has made none.
    pub fn read(&mut self) -> Option<T> {
        self.open();
        let view = self.view.as_ref()?;
        let seq = view.seq();
        for _ in 0..4 {
            // SAFETY: a view of one `T`, any bytes of which are a value;
            // volatile, as another process writes it. An even `seq`, the
            // same after the copy, means a whole one.
            let (before, block, after) = unsafe {
                let before = std::ptr::read_volatile(seq);
                fence(Ordering::Acquire);
                let block = std::ptr::read_volatile(view.at);
                fence(Ordering::Acquire);
                (before, block, std::ptr::read_volatile(seq))
            };
            // SAFETY: a `Page` begins with a `Head`.
            let magic = unsafe { (*std::ptr::addr_of!(block).cast::<Head>()).magic };
            if before == after && before % 2 == 0 && magic == T::MAGIC {
                return Some(block);
            }
        }
        None
    }
}

/// An event readers set while they want something: the service's side,
/// made not set, one wait let through at a time. The caller closes it.
pub fn asked(name: &str) -> Result<HANDLE, String> {
    let name = wide(&crate::object_name(name));
    secured(SET, |sa| {
        // SAFETY: `sa` and `name` outlive the call.
        unsafe { CreateEventW(Some(sa), false, false, PCWSTR(name.as_ptr())) }
    })
    .map_err(|e| format!("the readers' event: {e}"))
}

/// A reader's side of such an event.
#[derive(Default)]
pub struct Ask {
    event: Option<HANDLE>,
    next_try_ms: u64,
}

// SAFETY: an event's handle, this value's alone.
unsafe impl Send for Ask {}

impl Ask {
    /// Sets the service's event `name`, opened once it exists; whether it
    /// was.
    pub fn set(&mut self, name: &str) -> bool {
        if self.event.is_none() {
            let now = tick();
            if now < self.next_try_ms {
                return false;
            }
            self.next_try_ms = now + AGAIN_MS;
            let name = wide(&crate::object_name(name));
            // SAFETY: `name` is NUL-terminated and outlives the call.
            self.event =
                unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) }.ok();
        }
        let Some(event) = self.event else {
            return false;
        };
        // SAFETY: the event opened above.
        let set = unsafe { SetEvent(event) }.is_ok();
        if !set {
            // The service went away: its event is opened again later.
            self.close();
        }
        set
    }

    fn close(&mut self) {
        if let Some(event) = self.event.take() {
            // SAFETY: the event `set` opened, closed once.
            unsafe {
                let _ = CloseHandle(event);
            }
        }
    }
}

impl Drop for Ask {
    fn drop(&mut self) {
        self.close();
    }
}
