//! Crash files (`01` §10): the `.log` with the debug log's last lines and
//! the dump, written by `vanta.exe` started again
//! (`vanta_core::crash::serve`), never by the crashing process itself.

#![cfg(windows)]
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// The `vanta.exe` these tests were built with.
fn vanta() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_vanta"))
}

/// A folder of this test's own under the temporary folder, empty.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-crash-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A little-endian `u32` at `at`.
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// A minidump's streams, each its type and its data.
fn streams(dump: &[u8]) -> Vec<(u32, &[u8])> {
    // "MDMP", the minidump signature.
    assert_eq!(&dump[..4], b"MDMP");
    let (count, directory) = (u32_at(dump, 8) as usize, u32_at(dump, 12) as usize);
    (0..count)
        .map(|i| {
            let at = directory + i * 12;
            let (size, rva) = (u32_at(dump, at + 4) as usize, u32_at(dump, at + 8) as usize);
            (u32_at(dump, at), &dump[rva..rva + size])
        })
        .collect()
}

/// `ExceptionStream`, a minidump's stream type for the exception.
const EXCEPTION_STREAM: u32 = 6;

/// Twenty crashes while eight threads allocate without a pause each
/// write their files. A dump written from inside the process suspended
/// those threads, and one of them holding the heap's lock kept the dump
/// from ever ending: at the first crash here, one run in twenty of
/// `vanta-core`'s own tests.
#[test]
fn crash_files_are_written_while_other_threads_allocate() {
    let stop = Arc::new(AtomicBool::new(false));
    let busy: Vec<_> = (0..8)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut kept = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    kept.push(vec![1u8; 4096]);
                    if kept.len() > 256 {
                        kept.clear();
                    }
                }
            })
        })
        .collect();
    let logs = folder("logs");
    for i in 0..250 {
        vanta_core::debug::append_debug_log(&logs, &format!("line {i}"));
    }
    let to = folder("files");
    for i in 0..20 {
        let (tx, rx) = mpsc::channel();
        let (to, logs) = (to.clone(), logs.clone());
        std::thread::spawn(move || {
            let written = vanta_core::crash::write_into(
                &to,
                &format!("test crash {i}"),
                Some(&logs),
                None,
                vanta(),
            );
            let _ = tx.send(written.map_err(|e| e.to_string()));
        });
        let log = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("the crash files are written")
            .unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(
            text.starts_with(&format!(
                "test crash {i}\n\nThe last 200 lines of the log:\n"
            )),
            "{text}"
        );
        assert!(text.contains("line 50\n") && !text.contains("line 49\n"));
        assert!(text.trim_end().ends_with("line 249"));
        let dump = std::fs::read(log.with_extension("dmp")).unwrap();
        assert!(!streams(&dump).is_empty());
    }
    stop.store(true, Ordering::Relaxed);
    for thread in busy {
        thread.join().unwrap();
    }
    let _ = std::fs::remove_dir_all(&logs);
    let _ = std::fs::remove_dir_all(&to);
}

/// An exception's records, read by `vanta.exe` in the crashing process's
/// memory, are in its dump: their code and the thread they were raised
/// on.
#[test]
fn the_dump_holds_the_exception_and_its_thread() {
    use windows::Win32::Foundation::NTSTATUS;
    use windows::Win32::System::Diagnostics::Debug::{
        RtlCaptureContext, CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;

    const CODE: u32 = 0xE000_0001;
    let mut context = CONTEXT::default();
    // SAFETY: a context the size Windows writes, on this thread.
    unsafe { RtlCaptureContext(&mut context) };
    let mut record = EXCEPTION_RECORD {
        ExceptionCode: NTSTATUS(CODE as i32),
        ..Default::default()
    };
    let pointers = EXCEPTION_POINTERS {
        ExceptionRecord: &mut record,
        ContextRecord: &mut context,
    };
    let to = folder("exception");
    let log = vanta_core::crash::write_into(
        &to,
        "test exception",
        None,
        Some(&raw const pointers),
        vanta(),
    )
    .unwrap();
    let dump = std::fs::read(log.with_extension("dmp")).unwrap();
    let all = streams(&dump);
    let (_, exception) = all
        .iter()
        .find(|(kind, _)| *kind == EXCEPTION_STREAM)
        .expect("an exception stream");
    // MINIDUMP_EXCEPTION_STREAM: the thread, then (after 4 bytes of
    // alignment) the exception's code.
    // SAFETY: a plain query.
    assert_eq!(u32_at(exception, 0), unsafe { GetCurrentThreadId() });
    assert_eq!(u32_at(exception, 8), CODE);
    let _ = std::fs::remove_dir_all(&to);
}
