//! Runs a piece of work so that nothing that goes wrong in it reaches the
//! game: neither a panic nor a fault (a stray pointer, a driver's error).

use std::arch::global_asm;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};

// `vanta_hook_guarded(work, data)`: calls `work(data)` and answers 1; when a
// fault is raised in it, Windows' own handler for `__except` (what a C
// compiler writes) goes on at the end, which answers 0.
global_asm!(
    ".text",
    ".globl vanta_hook_guarded",
    ".p2align 4",
    ".seh_proc vanta_hook_guarded",
    "vanta_hook_guarded:",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    ".seh_endprologue",
    "mov rax, rcx",
    "mov rcx, rdx",
    "vanta_hook_from:",
    "call rax",
    "nop",
    "vanta_hook_to:",
    "mov eax, 1",
    "add rsp, 40",
    "ret",
    "vanta_hook_caught:",
    "xor eax, eax",
    "add rsp, 40",
    "ret",
    ".seh_handler __C_specific_handler, @except",
    ".seh_handlerdata",
    ".long 1",
    ".long vanta_hook_from@IMGREL",
    ".long vanta_hook_to@IMGREL",
    ".long 1",
    ".long vanta_hook_caught@IMGREL",
    ".text",
    ".seh_endproc",
);

unsafe extern "C" {
    fn vanta_hook_guarded(work: unsafe extern "C" fn(*mut c_void), data: *mut c_void) -> i32;
}

/// Runs `work`. `None` when it panicked or a fault was raised in it; what it
/// held then is not let go.
pub fn run<T>(work: impl FnOnce() -> T) -> Option<T> {
    struct Both<F, T>(Option<F>, Option<T>);
    unsafe extern "C" fn call<F: FnOnce() -> T, T>(data: *mut c_void) {
        // SAFETY: `run`'s own, alive through the call, and used by nobody
        // else.
        let both = unsafe { &mut *data.cast::<Both<F, T>>() };
        if let Some(work) = both.0.take() {
            both.1 = catch_unwind(AssertUnwindSafe(work)).ok();
        }
    }
    fn start<F: FnOnce() -> T, T>(_: &Both<F, T>) -> unsafe extern "C" fn(*mut c_void) {
        call::<F, T>
    }
    let mut both = Both(Some(work), None);
    let start = start(&both);
    // SAFETY: `both` outlives the call, and `start` is the function for it.
    let whole = unsafe { vanta_hook_guarded(start, (&raw mut both).cast()) };
    if whole == 1 {
        both.1
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::run;

    #[test]
    fn faults_and_panics_end_here() {
        assert_eq!(run(|| 7), Some(7));
        let nowhere = std::hint::black_box(8 as *const u32);
        // SAFETY: none: this is the fault to be caught.
        assert_eq!(run(|| unsafe { nowhere.read_volatile() }), None);
        assert_eq!(run(|| -> i32 { panic!("caught") }), None);
        // And again: it is no state that was left.
        assert_eq!(run(|| "whole"), Some("whole"));
    }

    #[test]
    fn a_fault_deep_inside_unwinds_to_here() {
        fn deep(n: u32, at: *const u8) -> u32 {
            if n == 0 {
                // SAFETY: none: the fault to be caught.
                return unsafe { u32::from(std::hint::black_box(at).read_volatile()) };
            }
            deep(n - 1, at) + std::hint::black_box(n)
        }
        for _ in 0..100 {
            assert_eq!(run(|| deep(40, 16 as *const u8)), None);
        }
    }
}
