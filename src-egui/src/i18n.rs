//! The UI language: Arabic by default, English as the other choice.
//!
//! Text is written in English in the code. The translations are in
//! `src-egui/i18n/ar.txt`, one entry per line, `English<TAB>Arabic`; `\n`
//! stands for a line break and `{}` for a value (`{} fans<TAB>{} مراوح`).
//!
//! Text drawn by egui is translated where it is laid out ([`install`]
//! registers [`translate`] with epaint), so labels, buttons and menus need
//! nothing at their call sites. Text that leaves egui — the tray menu,
//! Windows notifications — goes through [`tr`] or [`trf`]. A test checks
//! that every string passed to those has an entry.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const AR: &str = include_str!("../i18n/ar.txt");

/// Arabic until the settings say otherwise; the unit tests lay out in
/// English, as the layout tests were written for it.
static ARABIC: AtomicBool = AtomicBool::new(!cfg!(test));

/// Sets the language from its settings value (`"ar"` or `"en"`).
pub fn set_language(code: &str) {
    ARABIC.store(!code.eq_ignore_ascii_case("en"), Ordering::Relaxed);
}

/// True while Arabic is the UI language (the layout goes right to left).
pub fn is_arabic() -> bool {
    ARABIC.load(Ordering::Relaxed)
}

fn unescape(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\t", "\t")
}

fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| parse(AR))
}

/// The entries with values in them: the English split at its `{}`s, and
/// the Arabic.
fn patterns() -> &'static [(Vec<String>, String)] {
    static PATTERNS: OnceLock<Vec<(Vec<String>, String)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        table()
            .iter()
            .filter(|(en, _)| en.contains("{}") && en.replace("{}", "").trim().len() > 1)
            .map(|(en, ar)| (en.split("{}").map(str::to_owned).collect(), ar.clone()))
            .collect()
    })
}

/// The values `text` has where `parts` (an entry split at its `{}`s) has
/// its placeholders, or `None` when it does not match.
fn match_pattern(parts: &[String], text: &str) -> Option<Vec<String>> {
    let (first, rest) = parts.split_first()?;
    let mut remaining = text.strip_prefix(first.as_str())?;
    let mut values = Vec::with_capacity(rest.len());
    for (i, part) in rest.iter().enumerate() {
        let last = i + 1 == rest.len();
        let at = if last {
            if !remaining.ends_with(part.as_str()) {
                return None;
            }
            remaining.len() - part.len()
        } else if part.is_empty() {
            return None;
        } else {
            remaining.find(part.as_str())?
        };
        let value = &remaining[..at];
        if value.is_empty() || value.contains('\n') {
            return None;
        }
        values.push(value.to_owned());
        remaining = &remaining[at + part.len()..];
    }
    remaining.is_empty().then_some(values)
}

fn has_arabic(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFEFF))
}

/// `text` in the UI language, if it is a whole entry of the table (spaces
/// around it kept). Registered with epaint by [`install`].
pub fn translate(text: &str) -> Option<String> {
    if !is_arabic() {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.len() < 2 || has_arabic(trimmed) {
        return None;
    }
    let arabic = match table().get(trimmed) {
        Some(ar) => ar.clone(),
        None => patterns().iter().find_map(|(parts, ar)| {
            let values = match_pattern(parts, trimmed)?;
            let mut out = String::with_capacity(ar.len() + 16);
            let mut values = values.iter();
            let mut rest = ar.as_str();
            while let Some(at) = rest.find("{}") {
                out.push_str(&rest[..at]);
                out.push_str(values.next().map_or("", String::as_str));
                rest = &rest[at + 2..];
            }
            out.push_str(rest);
            Some(out)
        })?,
    };
    let lead = &text[..text.len() - text.trim_start().len()];
    let trail = &text[text.trim_end().len()..];
    Some(format!("{lead}{arabic}{trail}"))
}

/// Translates everything egui draws from now on.
pub fn install() {
    egui::epaint::text::set_text_translator(Some(translate));
}

/// The language and font last applied, to act only on a change.
static APPLIED: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);

/// Applies the settings' language and font to `ctx`: on a change the fonts
/// are rebuilt, which also drops every laid-out text, so all of it is drawn
/// again in the new language. Cheap when nothing changed.
pub fn apply(ctx: &egui::Context, s: &tzt_core::settings::Settings) {
    let wanted = (s.language.clone(), s.ui_font.clone());
    let Ok(mut applied) = APPLIED.lock() else {
        return;
    };
    if applied.as_ref() == Some(&wanted) {
        return;
    }
    let first = applied.is_none();
    set_language(&wanted.0);
    crate::fonts::set_preferred(&wanted.1);
    crate::fonts::reload();
    install();
    let mut defs = crate::fonts::app_font_definitions();
    if !first {
        crate::fonts::nudge(&mut defs);
    }
    ctx.set_fonts(defs);
    *applied = Some(wanted);
}

fn parse(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .map(|(en, ar)| (unescape(en), unescape(ar.trim())))
        .collect()
}

/// `english` in the UI language.
pub fn tr(english: &str) -> &str {
    if !is_arabic() {
        return english;
    }
    table().get(english).map_or(english, String::as_str)
}

/// `template` in the UI language with each `{}` replaced by the next of
/// `args`, in order. The Arabic entry has the same number of `{}`.
pub fn trf(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let text = tr(template);
    let mut out = String::with_capacity(text.len() + 16);
    let mut args = args.iter();
    let mut rest = text;
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        if let Some(arg) = args.next() {
            out.push_str(&arg.to_string());
        }
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The string literals passed to `tr(`/`trf(` in one source file.
    fn keys_in(source: &str) -> Vec<String> {
        let mut keys = Vec::new();
        for call in ["tr(\"", "trf(\""] {
            let mut rest = source;
            while let Some(at) = rest.find(call) {
                let before = rest[..at].chars().last();
                rest = &rest[at + call.len()..];
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let mut key = String::new();
                let mut chars = rest.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('n') => key.push('\n'),
                            Some('t') => key.push('\t'),
                            Some(other) => key.push(other),
                            None => {}
                        },
                        _ => key.push(c),
                    }
                }
                keys.push(key);
            }
        }
        keys
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_translated_string_has_an_arabic_entry() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&dir, &mut files);
        let table = parse(AR);
        let mut missing = Vec::new();
        for file in files {
            if file.ends_with("i18n.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            for key in keys_in(&text) {
                if !table.contains_key(&key) {
                    missing.push(format!("{}: {key:?}", file.display()));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "missing in ar.txt:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn every_tweak_has_arabic() {
        let table = parse(AR);
        let mut missing = Vec::new();
        for t in tzt_core::tweaks::catalog::all() {
            for text in [t.title, t.what] {
                if !table.contains_key(text) {
                    missing.push(text);
                }
            }
        }
        for g in tzt_core::tweaks::Group::ALL {
            if !table.contains_key(g.title()) {
                missing.push(g.title());
            }
        }
        assert!(
            missing.is_empty(),
            "missing in ar.txt:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn every_entry_keeps_its_placeholders() {
        for (en, ar) in parse(AR) {
            assert_eq!(
                en.matches("{}").count(),
                ar.matches("{}").count(),
                "{en:?} → {ar:?}"
            );
            assert!(!ar.is_empty(), "{en:?} has no Arabic");
        }
    }

    #[test]
    fn a_pattern_takes_its_values() {
        let parts: Vec<String> = "{} of {} fans".split("{}").map(str::to_owned).collect();
        assert_eq!(
            match_pattern(&parts, "2 of 3 fans"),
            Some(vec!["2".to_owned(), "3".to_owned()])
        );
        assert_eq!(match_pattern(&parts, "2 of 3 fan"), None);
        let parts: Vec<String> = "Fan {}".split("{}").map(str::to_owned).collect();
        assert_eq!(match_pattern(&parts, "Fan 4"), Some(vec!["4".to_owned()]));
        assert_eq!(match_pattern(&parts, "Fan "), None);
    }

    #[test]
    fn values_go_into_the_placeholders() {
        // Not in the table, so the same in both languages.
        assert_eq!(trf("{} of {} (test)", &[&1, &"two"]), "1 of two (test)");
    }
}
