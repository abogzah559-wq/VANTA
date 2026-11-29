//! A hook for translating UI text where it is laid out.
//!
//! The app registers a function that returns the text in the UI language
//! (or `None` to keep it). Each section of a job is passed through it whole,
//! so a label, a button or a menu item is translated wherever it is drawn
//! without every call site having to. After the language changes, the app
//! rebuilds the fonts, which empties the galley cache.

use alloc::sync::Arc;

use super::{LayoutJob, LayoutSection, index::{ByteIndex, ByteRangeExt as _}};

/// Returns the translation of a whole piece of text, or `None`.
pub type Translator = fn(&str) -> Option<String>;

static TRANSLATOR: parking_lot::RwLock<Option<Translator>> = parking_lot::RwLock::new(None);

/// Sets (or with `None` removes) the function UI text is translated with.
pub fn set_text_translator(translator: Option<Translator>) {
    *TRANSLATOR.write() = translator;
}

/// `job` with its sections translated, or `None` when nothing changed.
pub(crate) fn translated_job(job: &Arc<LayoutJob>) -> Option<LayoutJob> {
    if super::bidi::measuring() {
        return None;
    }
    let translate = (*TRANSLATOR.read())?;
    let mut changed = false;
    let pieces: alloc::vec::Vec<(alloc::string::String, &LayoutSection)> = job
        .sections
        .iter()
        .map(|section| {
            let text = section.byte_range.slice(&job.text);
            match translate(text) {
                Some(t) if t != text => {
                    changed = true;
                    (t, section)
                }
                _ => (text.into(), section),
            }
        })
        .collect();
    if !changed {
        return None;
    }
    let mut out = LayoutJob {
        text: alloc::string::String::new(),
        sections: alloc::vec::Vec::with_capacity(pieces.len()),
        ..(**job).clone()
    };
    for (text, section) in pieces {
        let start = out.text.len();
        out.text.push_str(&text);
        out.sections.push(LayoutSection {
            byte_range: ByteIndex(start)..ByteIndex(out.text.len()),
            ..section.clone()
        });
    }
    Some(out)
}
