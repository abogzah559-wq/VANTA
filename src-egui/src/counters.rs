//! How often VANTA does each kind of thing, counted in development builds
//! only and written out once a minute: a thing repeated while nothing
//! changes shows here as a count that is not zero when the PC is idle.
//! In a release build [`count`] is empty and nothing is started.

use crate::lock_ext::LockSafe;
use std::collections::BTreeMap;
use std::sync::Mutex;

static COUNTS: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// One more of `kind` ("frame", "registry write"...).
#[inline]
pub fn count(kind: &'static str) {
    if cfg!(debug_assertions) {
        *COUNTS.lock_safe().entry(kind).or_insert(0) += 1;
    }
}

/// The counts since the last call, as one line ("frame 3, sample 60"), and
/// starts them over.
pub fn take_line() -> String {
    let counts = std::mem::take(&mut *COUNTS.lock_safe());
    line(&counts)
}

fn line(counts: &BTreeMap<&'static str, u64>) -> String {
    if counts.is_empty() {
        return "nothing".to_owned();
    }
    counts
        .iter()
        .map(|(kind, n)| format!("{kind} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// In a development build: writes the counts to the debug log every
/// `every`. TZT_RIG_COUNT_EVERY=<seconds> sets another period.
pub fn start(dir: std::path::PathBuf) {
    if !cfg!(debug_assertions) {
        return;
    }
    let every = std::env::var("TZT_RIG_COUNT_EVERY")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(60);
    let _ = std::thread::Builder::new()
        .name("counters".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(every));
            tzt_core::debug::append_debug_log(
                &dir,
                &format!("counts in {every} s: {}", take_line()),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_each_kind_with_its_count() {
        let mut counts = BTreeMap::new();
        assert_eq!(line(&counts), "nothing");
        counts.insert("frame", 3);
        counts.insert("sample", 60);
        assert_eq!(line(&counts), "frame 3, sample 60");
    }
}
