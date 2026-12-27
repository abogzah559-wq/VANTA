//! The app's log (`03` F4.3): lines in the debug log of its data folder
//! (`vanta_core::debug`: two files of 1 MB at most), and on stderr for a
//! development run.

use vanta_core::debug::{append_debug_log_lvl, LogLevel};

/// Something that went normally.
pub fn info(text: &str) {
    line(LogLevel::Info, text);
}

/// `what` failed with `e`.
pub fn error(what: &str, e: &dyn std::fmt::Display) {
    line(LogLevel::Error, &format!("{what}: {e}"));
}

/// `done` is part of `what`: work goes on without it, and the log says why
/// it failed.
pub fn failed<T, E: std::fmt::Display>(what: &str, done: Result<T, E>) {
    if let Err(e) = done {
        error(what, &e);
    }
}

fn line(level: LogLevel, text: &str) {
    eprintln!("vanta: {text}");
    if let Some(dir) = vanta_core::paths::data_dir() {
        append_debug_log_lvl(&dir, level, text);
    }
}
