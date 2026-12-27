//! The switch that takes VANTA out of the sound's way whatever the app and
//! the page say (`06` M7): a value in the registry an administrator sets,
//! for a computer on which the processing itself is what is wrong. With it
//! on the effect hands every block on as it came, and runs none of its own
//! code on it.
//!
//! The thread beside looks at it once a second ([`crate::aside`]); the
//! audio engine's own thread reads a flag.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
#[cfg(test)]
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
#[cfg(not(test))]
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Registry::{RegGetValueW, HKEY, RRF_RT_REG_DWORD};

/// `HKLM\SOFTWARE\VANTA`, `MicrophoneOff` (a DWORD): 1 is off.
#[cfg(not(test))]
const KEY: PCWSTR = w!(r"SOFTWARE\VANTA");
pub const VALUE: PCWSTR = w!("MicrophoneOff");

/// A test may write only what is its own user's.
#[cfg(test)]
pub const ROOT: HKEY = HKEY_CURRENT_USER;
#[cfg(not(test))]
const ROOT: HKEY = HKEY_LOCAL_MACHINE;

#[cfg(test)]
thread_local! {
    /// The key a test has the switch in.
    pub static MINE: std::cell::Cell<Option<PCWSTR>> = const { std::cell::Cell::new(None) };
}

fn key() -> PCWSTR {
    #[cfg(test)]
    let key = MINE.get().unwrap_or(w!(r"SOFTWARE\VANTA-test-none"));
    #[cfg(not(test))]
    let key = KEY;
    key
}

/// Whether it is on.
pub fn is_set() -> bool {
    look(key())
}

/// A look at it, for another thread.
pub fn looker() -> impl Fn() -> bool + Send + 'static {
    // The name is the program's own and lives as long as it does.
    let key = key().0 as usize;
    move || look(PCWSTR(key as *const u16))
}

fn look(key: PCWSTR) -> bool {
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: two names that live as long as the program; Windows writes
    // one number of the size said.
    let read = unsafe {
        RegGetValueW(
            ROOT,
            key,
            VALUE,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read == ERROR_SUCCESS && value != 0
}
