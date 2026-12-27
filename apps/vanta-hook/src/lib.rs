//! `vanta_hook.dll` (`05` C7): in a game the user chose it for, it hands each
//! picture the game shows to VANTA's recorder, on the graphics card.
//!
//! The recorder loads it. It looks for the page of memory the recorder made
//! for this process ([`vanta_inside::page`]); without one it goes again. It
//! puts itself before four of DXGI's functions ([`table`]), copies pictures
//! ([`copy`]) while they are wanted, and when it is told to go, or the
//! recorder is gone, it puts the functions back and unloads itself.
//!
//! It opens no file and no connection, starts no program, and keeps no
//! memory beyond what it set up. What can go wrong in the game is caught
//! ([`guard`]): it then never touches a picture again.
#![cfg(windows)]
#![allow(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod copy;
mod guard;
mod line;
mod table;

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use vanta_inside::page::{State, Want};
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HMODULE, TRUE};
use windows::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, FreeLibraryAndExitThread};
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::System::Threading::{CreateThread, THREAD_CREATION_FLAGS};

static MODULE: AtomicIsize = AtomicIsize::new(0);

/// Windows calls it as the library comes and goes. Little may be done here:
/// the work is a thread's.
#[no_mangle]
extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        MODULE.store(module.0 as isize, Ordering::Release);
        // SAFETY: this library's own handle; the thread takes nothing.
        unsafe {
            let _ = DisableThreadLibraryCalls(module);
            let none = THREAD_CREATION_FLAGS(0);
            if let Ok(thread) = CreateThread(None, 0, Some(begin), None, none, None) {
                let _ = CloseHandle(thread);
            }
        }
    }
    TRUE
}

/// The library's thread, for as long as it is there.
unsafe extern "system" fn begin(_: *mut c_void) -> u32 {
    // A panic must not reach the game; what it left is not known, so the
    // library stays where it is.
    let may_go = std::panic::catch_unwind(work).unwrap_or(false);
    if may_go {
        // SAFETY: nothing of this library is in use any more (see `work`).
        unsafe {
            let module = HMODULE(MODULE.load(Ordering::Acquire) as *mut c_void);
            FreeLibraryAndExitThread(module, 0);
        }
    }
    0
}

/// Waits until something is so, no longer than this. False when it is not.
fn soon(most: Duration, so: impl Fn() -> bool) -> bool {
    let end = Instant::now() + most;
    while !so() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Everything, from the page to the last call. True when the library may be
/// unloaded.
fn work() -> bool {
    let Some(line) = line::Line::open() else {
        return true;
    };
    let page = line.page();
    // From here on the line is for the functions put in: it stays.
    if !line::set(line) {
        return false;
    }
    // What Direct3D 12 needs to be known: without it only such a game is
    // refused, by its first picture.
    let _ = guard::run(copy::learn);
    let put = match table::Table::find() {
        Ok(table) => table.put(),
        Err(why) => Err(why),
    };
    let put = match put {
        Ok(put) => put,
        Err(why) => {
            page.refuse(why);
            return true;
        }
    };
    page.state.store(State::Ready as u32, Ordering::SeqCst);
    loop {
        let recorder_there = line::get().is_some_and(line::Line::wait);
        if !recorder_there || page.want() == Want::Leave {
            break;
        }
    }
    // The textures are the game's device's: let go on the thread that draws,
    // with its next picture; here when it draws none.
    copy::leave();
    soon(Duration::from_millis(200), copy::is_empty);
    let back = put.back();
    let alone = soon(Duration::from_secs(2), table::nobody_inside);
    // A driver's fault here is none of the game's either.
    let whole = !alone || copy::is_empty() || guard::run(copy::let_go).is_some();
    page.state.store(State::Gone as u32, Ordering::SeqCst);
    // One that read our address just before it was taken out has begun by
    // now, or one that ended has left the last instruction.
    std::thread::sleep(Duration::from_millis(200));
    back && alone && whole && table::nobody_inside()
}
