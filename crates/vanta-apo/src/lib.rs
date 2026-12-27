//! `vanta_apo.dll` (`06` M1): VANTA's microphone effect, an Audio Processing
//! Object. Windows' audio engine (`audiodg.exe`) loads it for the microphone
//! it is registered for, and hands it that microphone's sound before any
//! program gets it ([`effect`]). The app registers it and takes it away
//! again (`apps/vanta/src/microphone`); this library writes nothing.
//!
//! The effect and the app know of each other by a page of memory
//! ([`section`], [`vanta_audio::link`]).
#![cfg(windows)]
#![allow(unsafe_code)]
// The linker would rather have COM's two functions kept out of an import
// library, which nobody uses.
#![allow(linker_messages)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod aside;
mod class;
mod effect;
mod models;
mod object;
mod off;
mod section;
mod small;
#[cfg(test)]
mod tests;

pub use class::EFFECT;

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::{GUID, HRESULT};
use windows::Win32::Foundation::{S_FALSE, S_OK};

/// The objects of this library Windows still has.
static OBJECTS: AtomicU32 = AtomicU32::new(0);

/// Counts one object while it lives.
struct Counted;

impl Counted {
    fn new() -> Counted {
        OBJECTS.fetch_add(1, Ordering::Relaxed);
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Windows asks for the maker of the effect.
///
/// # Safety
/// COM's own: valid pointers, or null ones, which are refused.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: as COM says.
    unsafe { class::maker(class, interface, object) }
}

/// Whether Windows may unload the library.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECTS.load(Ordering::Relaxed) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}
