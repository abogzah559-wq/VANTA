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

/// One more of a kind named as it happens (why a frame was drawn, say).
/// Each different name is kept for the life of the program, so only for
/// names of which there are few. Nothing in a release build.
pub fn count_named(kind: impl FnOnce() -> String) {
    if cfg!(debug_assertions) {
        static NAMES: Mutex<BTreeMap<String, &'static str>> = Mutex::new(BTreeMap::new());
        let kind = kind();
        let name = *NAMES
            .lock_safe()
            .entry(kind)
            .or_insert_with_key(|k| Box::leak(k.clone().into_boxed_str()));
        *COUNTS.lock_safe().entry(name).or_insert(0) += 1;
    }
}

/// What reached a window this frame (a development build's count of each
/// kind of input, and of a change in the window's own place or size), to
/// find what keeps a window drawing.
pub fn count_input(ctx: &eframe::egui::Context, window: &'static str) {
    if !cfg!(debug_assertions) {
        return;
    }
    for cause in ctx.repaint_causes() {
        count_named(|| format!("{window} frame asked by {cause}"));
    }
    ctx.input(|i| {
        for e in &i.events {
            let text = format!("{e:?}");
            let kind: String = text.chars().take_while(|c| c.is_alphanumeric()).collect();
            count_named(|| format!("{window} input {kind}"));
        }
        let v = i.viewport();
        count_named(|| {
            format!(
                "{window} frame: focused {:?} minimized {:?} outer {:?} inner {:?}",
                v.focused,
                v.minimized,
                v.outer_rect.map(|r| (
                    r.min.x as i32,
                    r.min.y as i32,
                    r.width() as i32,
                    r.height() as i32
                )),
                v.inner_rect.map(|r| (r.width() as i32, r.height() as i32)),
            )
        });
    });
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
