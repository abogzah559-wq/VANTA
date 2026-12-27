//! Crash files (`01` §10): when `vanta.exe` ends at once — a panic (a
//! release build aborts) or an exception nothing handled — a minidump of
//! the process and the last [`LAST_LINES`] lines of the debug log go to
//! `%LOCALAPPDATA%\VANTA\crash\` ([`dir`]). Each crash is a pair,
//! `vanta-<date>-<time>-<pid>.dmp` and `.log`. The dump is written by a
//! second `vanta.exe` ([`serve`]) while the crashing thread waits, as
//! Windows has a minidump written from outside the process: from inside,
//! Windows suspends the process's other threads, and one holding a lock
//! the dump needs (the heap's) keeps it from ever ending.

use std::path::{Path, PathBuf};

/// How much of the debug log a crash keeps.
pub const LAST_LINES: usize = 200;

/// The argument that makes `vanta.exe` write another process's dump
/// ([`serve`]) and nothing else.
pub const DUMP_ARG: &str = "--crash-dump";

/// The crash folder: `%LOCALAPPDATA%\VANTA\crash`; for a copy with a data
/// folder of its own (`VANTA_DATA_DIR`), `crash` in that folder, so it
/// never writes into the installed copy's.
pub fn dir() -> Option<PathBuf> {
    if let Some(own) = crate::paths::own_dir() {
        return Some(own.join("crash"));
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|l| !l.is_empty())
        .map(|l| PathBuf::from(l).join("VANTA").join("crash"))
}

/// The name both files of a crash at `when` (local time) of process
/// `pid` share.
pub fn stem(when: chrono::DateTime<chrono::Local>, pid: u32) -> String {
    format!("vanta-{}-{pid}", when.format("%Y%m%d-%H%M%S"))
}

/// The `.log` of a crash: why, then the last lines of the debug log.
pub fn log_text(why: &str, lines: &[String]) -> String {
    let mut text = format!("{why}\n\nThe last {} lines of the log:\n", lines.len());
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// What the app says about itself in a crash's `.log` ([`install`]).
static APP: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Writes the crash files of this process into [`dir`]: the `.log`
/// (`why`, after the app's name and version, then the last lines of the
/// debug log in `log_dir`), then the dump (with the exception, when there
/// is one), written by this program started again ([`serve`]). Returns
/// the `.log`'s path.
#[cfg(windows)]
pub fn write(
    why: &str,
    log_dir: Option<&Path>,
    exception: Option<*const windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS>,
) -> std::io::Result<PathBuf> {
    let to = dir().ok_or_else(|| std::io::Error::other("no crash folder"))?;
    write_into(&to, why, log_dir, exception, &std::env::current_exe()?)
}

/// [`write`] into `to`, the dump written by `helper` (a program that
/// starts with [`serve`] when given [`DUMP_ARG`]).
#[cfg(windows)]
pub fn write_into(
    to: &Path,
    why: &str,
    log_dir: Option<&Path>,
    exception: Option<*const windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS>,
    helper: &Path,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(to)?;
    let name = stem(chrono::Local::now(), std::process::id());
    let lines = log_dir
        .map(|d| crate::debug::last_lines(d, LAST_LINES))
        .unwrap_or_default();
    let why = match APP.get() {
        Some(app) => format!("{app}: {why}"),
        None => why.to_owned(),
    };
    let log = to.join(format!("{name}.log"));
    std::fs::write(&log, log_text(&why, &lines))?;
    win::dump(helper, &to.join(format!("{name}.dmp")), exception)?;
    Ok(log)
}

/// `vanta.exe` [`DUMP_ARG`] `<pid> <thread> <exception> <file>`: writes
/// the dump of process `pid` into `file`, with the exception whose
/// records are at `exception` (hexadecimal) in that process's memory,
/// raised on `thread` (`0` for none). Returns the exit code: 0 when the
/// dump is written, 1 when it is not, 2 when the arguments are not these.
#[cfg(windows)]
pub fn serve(args: &[String]) -> i32 {
    let parsed = (|| {
        let [pid, thread, exception, file] = args else {
            return None;
        };
        Some((
            pid.parse().ok()?,
            thread.parse().ok()?,
            usize::from_str_radix(exception, 16).ok()?,
            PathBuf::from(file),
        ))
    })();
    match parsed {
        Some((pid, thread, exception, file)) => match win::dump_of(pid, thread, exception, &file) {
            Ok(()) => 0,
            Err(_) => 1,
        },
        None => 2,
    }
}

/// Writes the crash files when an exception reaches no handler (`app`:
/// the name and version said first in each `.log`).
#[cfg(windows)]
pub fn install(app: &str) {
    let _ = APP.set(app.to_owned());
    win::install_filter();
}

#[cfg(windows)]
mod win {
    #![allow(unsafe_code)]

    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::Debug::{
        MiniDumpNormal, MiniDumpWriteDump, SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
        MINIDUMP_EXCEPTION_INFORMATION,
    };
    use windows::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };

    /// A minidump of this process into `file`, written by `helper`
    /// ([`super::serve`]) while this thread waits; the exception's records
    /// stay where they are, read from this process's memory.
    pub(super) fn dump(
        helper: &Path,
        file: &Path,
        exception: Option<*const EXCEPTION_POINTERS>,
    ) -> std::io::Result<()> {
        let (thread, records) = match exception {
            // SAFETY: a plain query.
            Some(pointers) => (
                unsafe { GetCurrentThreadId() },
                pointers.expose_provenance(),
            ),
            None => (0, 0),
        };
        let status = Command::new(helper)
            .arg(super::DUMP_ARG)
            .arg(std::process::id().to_string())
            .arg(thread.to_string())
            .arg(format!("{records:x}"))
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("no dump written ({status})")))
        }
    }

    /// A minidump of process `pid` into `file`, with the exception whose
    /// records are at `records` in that process's memory, raised on
    /// `thread` (`0`: none).
    pub(super) fn dump_of(
        pid: u32,
        thread: u32,
        records: usize,
        file: &Path,
    ) -> std::io::Result<()> {
        // SAFETY: a plain open; the handle is closed below.
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) }
                .map_err(std::io::Error::other)?;
        let written = std::fs::File::create(file).and_then(|out| {
            let info = (records != 0).then(|| MINIDUMP_EXCEPTION_INFORMATION {
                ThreadId: thread,
                ExceptionPointers: std::ptr::with_exposed_provenance_mut(records),
                ClientPointers: true.into(),
            });
            // SAFETY: a process open for reading, a file handle open for
            // writing; the records' address is read in that process
            // (`ClientPointers`), which waits for this to end.
            unsafe {
                MiniDumpWriteDump(
                    process,
                    pid,
                    HANDLE(out.as_raw_handle()),
                    MiniDumpNormal,
                    info.as_ref().map(std::ptr::from_ref),
                    None,
                    None,
                )
            }
            .map_err(std::io::Error::other)
        });
        // SAFETY: the handle opened above, closed once.
        let _ = unsafe { CloseHandle(process) };
        written
    }

    unsafe extern "system" fn filter(pointers: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows passes the exception's records.
        let code = unsafe { pointers.as_ref().and_then(|p| p.ExceptionRecord.as_ref()) }
            .map_or(0, |r| r.ExceptionCode.0 as u32);
        let _ = super::write(
            &format!("ended by exception {code:#010x}"),
            crate::paths::data_dir().as_deref(),
            Some(pointers),
        );
        // EXCEPTION_CONTINUE_SEARCH: Windows ends the process as it would.
        0
    }

    pub(super) fn install_filter() {
        // SAFETY: the filter above, for the life of the process.
        unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_and_the_log_are_as_written() {
        use chrono::TimeZone;
        let when = chrono::Local
            .with_ymd_and_hms(2026, 12, 13, 7, 5, 9)
            .unwrap();
        assert_eq!(stem(when, 4242), "vanta-20261213-070509-4242");
        let text = log_text("VANTA 1.0: panic", &["a".into(), "b".into()]);
        assert_eq!(
            text,
            "VANTA 1.0: panic\n\nThe last 2 lines of the log:\na\nb\n"
        );
    }

    /// [`serve`] writes another process's dump (here a `cmd.exe` waiting
    /// for a key) and refuses arguments it does not know. The crash files
    /// of a process, its dump by `vanta.exe`, are the app's tests
    /// (`apps/vanta/tests/crash.rs`).
    #[cfg(windows)]
    #[test]
    fn another_process_s_dump_is_written() {
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe");
        let mut waiting = std::process::Command::new(cmd)
            .args(["/d", "/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Its prompt says it is up: a process still loading cannot be read
        // whole (the full run, under load, failed here).
        let mut prompt = [0u8; 1];
        std::io::Read::read_exact(waiting.stdout.as_mut().unwrap(), &mut prompt).unwrap();
        let to = tempfile::tempdir().unwrap();
        let file = to.path().join("cmd.dmp");
        let code = serve(&[
            waiting.id().to_string(),
            "0".into(),
            "0".into(),
            file.display().to_string(),
        ]);
        let _ = waiting.kill();
        let _ = waiting.wait();
        assert_eq!(code, 0);
        // "MDMP", the minidump signature.
        assert_eq!(&std::fs::read(&file).unwrap()[..4], b"MDMP");
        assert_eq!(serve(&["4242".into()]), 2);
        assert_eq!(serve(&["x".into(), "0".into(), "0".into(), "f".into()]), 2);
    }
}
