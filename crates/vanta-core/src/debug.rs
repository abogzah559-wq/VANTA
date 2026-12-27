//! The debug log.
//!
//! Imported by all other modules — keep this file free of dependencies on
//! other crate modules to avoid circular imports.

use std::fs::{create_dir_all, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn debug_log_path(dir: &Path) -> PathBuf {
    dir.join("vanta-debug.log")
}

/// Where the debug log goes when it is full ([`MAX_LOG_BYTES`]): the log
/// before the current.
pub fn previous_log_path(dir: &Path) -> PathBuf {
    dir.join("vanta-debug-prev.log")
}

/// Past this the debug log becomes the previous one ([`previous_log_path`])
/// and starts again (`03` F4.3: two files of 1 MB). A normal session
/// writes a few KB, so only something logging over and over gets here —
/// one 150-byte line a second is ~13 MB a day.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Serialises writes to the debug log across the two processes that append
/// to it (`vanta` and `vanta-wallpaper`), so a cut can't drop a line
/// the other process appends meanwhile. An OS lock on a separate file
/// (`File::try_lock`), not on the log itself: readers (Status window,
/// diagnostics export) aren't blocked, and Windows releases it when a
/// process dies, so a crash can't leave it held.
struct DebugLogLock(Option<File>);

impl DebugLogLock {
    /// Waits up to 250 ms; a log line takes microseconds, so only a stalled
    /// disk gets there. Then the caller goes on without the lock (and skips
    /// the cut) rather than hang — it may be the UI thread.
    fn acquire(dir: &Path) -> Self {
        let Ok(file) = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("vanta-debug.lock"))
        else {
            return Self(None);
        };
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            match file.try_lock() {
                Ok(()) => return Self(Some(file)),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(_) => return Self(None),
            }
        }
    }

    fn held(&self) -> bool {
        self.0.is_some()
    }
}

/// Appends `line` and, holding the lock, makes the file the previous log
/// (the one before goes) once it is over `max` — checked from the open
/// handle's metadata, not by reading the file. A rename that fails (a
/// reader holding the file without delete sharing) is tried again at the
/// next line.
fn append_bounded(dir: &Path, line: &str, max: u64) {
    let path = debug_log_path(dir);
    let _ = create_dir_all(dir);
    let lock = DebugLogLock::acquire(dir);
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let _ = writeln!(file, "{line}");
    let over = file.metadata().is_ok_and(|m| m.len() > max);
    drop(file);
    if over && lock.held() {
        let _ = std::fs::rename(&path, previous_log_path(dir));
    }
}

/// Severity of a debug-log line. Rendered as a `[LEVEL]` tag so the Status
/// window's debug log is scannable at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// Verbose detail useful only when diagnosing (e.g. hardware-detection dumps).
    Debug,
    /// Normal lifecycle events (startup, shutdown, connections established).
    Info,
    /// Recoverable problems — connectivity loss, transient probe failures.
    Warning,
    /// Failures that lose data or fall back to defaults.
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warning => "WARNING",
            LogLevel::Error => "ERROR",
        }
    }
}

/// Formats a Unix timestamp as local `YYYY-MM-DD HH:MM:SS`, falling back to the
/// raw seconds if the conversion ever fails (it should not).
pub fn fmt_local_timestamp(secs: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_opt(secs as i64, 0) {
        chrono::offset::LocalResult::Single(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        _ => secs.to_string(),
    }
}

fn format_line(level: LogLevel, message: &str) -> String {
    // Pad the bracketed tag to the width of the longest level ("[WARNING]")
    // so message text lines up in the monospace Status view.
    let tag = format!("[{}]", level.as_str());
    format!(
        "[{}] {tag:<9} {message}",
        fmt_local_timestamp(unix_now_secs())
    )
}

/// Appends a line to the debug log with a human-readable local timestamp and a
/// severity tag, e.g. `[2026-06-16 16:18:33] [WARNING] pipe: read timed out`.
/// Keeps it and the previous one under [`MAX_LOG_BYTES`] each.
pub fn append_debug_log_lvl(dir: &Path, level: LogLevel, message: &str) {
    append_bounded(dir, &format_line(level, message), MAX_LOG_BYTES);
}

/// The last `count` lines of the debug log, the previous log first when
/// the current holds fewer (for a crash report, `01` §10).
pub fn last_lines(dir: &Path, count: usize) -> Vec<String> {
    let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned());
    let current = read(debug_log_path(dir)).unwrap_or_default();
    let mut lines: Vec<String> = current.lines().map(str::to_owned).collect();
    if lines.len() < count {
        let previous = read(previous_log_path(dir)).unwrap_or_default();
        let mut before: Vec<String> = previous.lines().map(str::to_owned).collect();
        before.append(&mut lines);
        lines = before;
    }
    lines.split_off(lines.len().saturating_sub(count))
}

/// Logs at [INFO] — the default level for normal lifecycle events.
pub fn append_debug_log(dir: &Path, message: &str) {
    append_debug_log_lvl(dir, LogLevel::Info, message);
}

/// Logs at [DEBUG] — verbose diagnostic detail.
pub fn log_debug(dir: &Path, message: &str) {
    append_debug_log_lvl(dir, LogLevel::Debug, message);
}

/// Logs at [WARNING] — recoverable problems.
pub fn log_warn(dir: &Path, message: &str) {
    append_debug_log_lvl(dir, LogLevel::Warning, message);
}

/// Logs at [ERROR] — failures that lose data or fall back to defaults.
pub fn log_error(dir: &Path, message: &str) {
    append_debug_log_lvl(dir, LogLevel::Error, message);
}

/// Writes every panic — any thread — to the debug log with its thread,
/// file:line, message and backtrace, then runs the default hook (#219). A
/// GUI process has no console, so without this a panic leaves no trace but
/// an "Application Error" event.
pub fn install_panic_logger(dir: &Path) {
    let dir = dir.to_path_buf();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "(no message)".to_owned());
        let location = info
            .location()
            .map_or_else(|| "unknown location".to_owned(), ToString::to_string);
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        // Enough frames to find the cause, not the whole runtime stack.
        let backtrace = backtrace.lines().take(60).collect::<Vec<_>>().join("\n");
        log_error(
            &dir,
            &format!(
                "PANIC in thread '{}' at {location}: {message}\n{backtrace}",
                thread.name().unwrap_or("unnamed")
            ),
        );
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines `prefix` wrote, in the previous log and then the current.
    fn written(dir: &Path, prefix: &str) -> Vec<u32> {
        [previous_log_path(dir), debug_log_path(dir)]
            .iter()
            .flat_map(|p| {
                std::fs::read_to_string(p)
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter_map(|l| l.strip_prefix(prefix)?.get(..4)?.parse().ok())
            .collect()
    }

    #[test]
    fn the_log_rotates_into_the_previous_one_past_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..200 {
            append_bounded(dir.path(), &format!("line {i:04} {}", "x".repeat(40)), 4096);
        }
        let size = |p: PathBuf| std::fs::metadata(p).unwrap().len();
        assert!(size(debug_log_path(dir.path())) <= 4096);
        assert!(size(previous_log_path(dir.path())) <= 4096 + 51);
        // The newest lines, none lost between the two files, ending at the last.
        let kept = written(dir.path(), "line ");
        assert!(kept.windows(2).all(|w| w[1] == w[0] + 1), "{kept:?}");
        assert_eq!(kept.last(), Some(&199));
        assert!(kept.len() > 80 && kept[0] > 0, "{kept:?}");
        let last = last_lines(dir.path(), 3);
        assert!(last[2].starts_with("line 0199 ") && last[0].starts_with("line 0197 "));
        assert_eq!(last_lines(dir.path(), 10_000).len(), kept.len());
    }

    #[test]
    fn writers_on_several_handles_lose_no_line_after_the_last_rotation() {
        // Each thread opens its own handles, as the two processes do — the
        // OS lock is per handle, so this is the cross-process case.
        let dir = tempfile::tempdir().unwrap();
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let dir = dir.path().to_path_buf();
                std::thread::spawn(move || {
                    for i in 0..300 {
                        append_bounded(&dir, &format!("t{t} {i:04} {}", "x".repeat(40)), 8192);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // A rotation keeps the newest part, so per thread what is left must
        // be its newest lines without a gap — a line lost to a race with a
        // rotation would leave one — ending at its last.
        let mut kept = 0;
        for t in 0..4 {
            let ours = written(dir.path(), &format!("t{t} "));
            assert!(ours.windows(2).all(|w| w[1] == w[0] + 1), "{ours:?}");
            assert!(ours.last().is_none_or(|&n| n == 299), "{ours:?}");
            kept += ours.len();
        }
        assert!(kept > 0);
    }
}
