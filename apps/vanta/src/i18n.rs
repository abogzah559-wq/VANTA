//! The UI language (`01` §6): the settings' choice, `auto`, `ar` or `en`;
//! `auto` is Arabic when Windows' first preferred display language is
//! Arabic, English otherwise. `auto` by default.
//!
//! Text is written in English in the code. `locales/en.ftl` and
//! `locales/ar.ftl` hold it under the same keys (`count-fans = { $count }
//! fans`); this module joins the two on the key into one English → Arabic
//! table, each `{ $name }` as `{}` in order (`{} fans` → `{} مراوح`).
//! `cargo xtask i18n-check` checks the files against the code.
//!
//! Text with a count in it has a form for each of the language's number
//! categories (`01` §6): a message that is one choice by a number,
//!
//! ```text
//! count-days = { $count ->
//!         [one] { $count } day
//!        *[other] { $count } days
//!     }
//! ```
//!
//! with Arabic's `zero`, `one`, `two`, `few`, `many` and `other`; [`trn`]
//! takes the form for its count. Elsewhere the default form stands for it.
//!
//! Every text goes through [`tr`], [`trf`] or [`trn`] where it is written;
//! `i18n-check` finds one without an entry.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

const EN: &str = include_str!("../../../locales/en.ftl");
const AR: &str = include_str!("../../../locales/ar.ftl");

/// The language in use: [`UNSAID`] until the settings say one (Windows'
/// display language then), [`ENGLISH`] or [`ARABIC`]. The unit tests lay out
/// in English, as the layout tests were written for it.
static LANGUAGE: AtomicU8 = AtomicU8::new(if cfg!(test) { ENGLISH } else { UNSAID });
const UNSAID: u8 = 0;
const ENGLISH: u8 = 1;
const ARABIC: u8 = 2;

/// How Windows' display language reads, as a test says instead: 0 when none
/// does, else one more than [`windows_reads_right_to_left`]'s answer.
static PRETENDED: AtomicU8 = AtomicU8::new(0);

#[cfg(test)]
thread_local! {
    /// The language a unit test set, for its own thread: the others run at
    /// the same time in this process.
    static ARABIC_HERE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Sets the language from its settings value (`"auto"`, `"ar"` or `"en"`;
/// anything else is Windows' display language, as `"auto"`).
pub fn set_language(code: &str) {
    #[cfg(test)]
    ARABIC_HERE.set(Some(arabic_for(code)));
    #[cfg(not(test))]
    keep(arabic_for(code));
}

fn keep(arabic: bool) {
    LANGUAGE.store(if arabic { ARABIC } else { ENGLISH }, Ordering::Relaxed);
}

/// Whether choice `code` means Arabic now.
pub fn arabic_for(code: &str) -> bool {
    if code.eq_ignore_ascii_case("en") {
        false
    } else if code.eq_ignore_ascii_case("ar") {
        true
    } else {
        first_is_arabic(&windows_languages())
    }
}

/// The language now as a settings value: `"ar"` or `"en"`.
pub fn code() -> &'static str {
    if is_arabic() {
        "ar"
    } else {
        "en"
    }
}

/// Whether the first of `languages` (as Windows names them: `ar-SA`,
/// `en-US`) is Arabic.
pub fn first_is_arabic(languages: &[String]) -> bool {
    languages
        .first()
        .is_some_and(|l| l.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("ar")))
}

/// Whether Windows' display language reads right to left: its taskbar
/// stands the other way round then, whatever VANTA's language is.
pub fn windows_reads_right_to_left() -> bool {
    match PRETENDED.load(Ordering::Relaxed) {
        0 => windows_languages()
            .first()
            .is_some_and(|l| reads_right_to_left(l)),
        said => said == 2,
    }
}

/// For the tests: Windows' display language reads right to left, or not,
/// whatever this PC's does; `None`: this PC's again.
#[doc(hidden)]
pub fn pretend_windows_reads(right_to_left: Option<bool>) {
    PRETENDED.store(
        right_to_left.map_or(0, |r| 1 + u8::from(r)),
        Ordering::Relaxed,
    );
}

/// Whether the language `name` (`ar-SA`, `he-IL`) reads right to left, as
/// Windows has it.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn reads_right_to_left(name: &str) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_IREADINGLAYOUT, LOCALE_RETURN_NUMBER,
    };
    // A number comes as two UTF-16 units.
    let mut layout = [0u16; 2];
    // SAFETY: writes the one number into `layout`, two units long.
    let got = unsafe {
        GetLocaleInfoEx(
            &HSTRING::from(name),
            LOCALE_IREADINGLAYOUT | LOCALE_RETURN_NUMBER,
            Some(&mut layout),
        )
    };
    got == 2 && layout == [1, 0]
}

#[cfg(not(windows))]
pub fn reads_right_to_left(_name: &str) -> bool {
    false
}

/// The user's preferred display languages, first the one Windows shows.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn windows_languages() -> Vec<String> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let mut count = 0u32;
    let mut len = 0u32;
    // SAFETY: first the size, then a buffer of that size.
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_err() {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
        .is_err()
        {
            return Vec::new();
        }
        buf.split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }
}

#[cfg(not(windows))]
pub fn windows_languages() -> Vec<String> {
    Vec::new()
}

/// True while Arabic is the UI language (the layout goes right to left).
pub fn is_arabic() -> bool {
    #[cfg(test)]
    if let Some(arabic) = ARABIC_HERE.get() {
        return arabic;
    }
    match LANGUAGE.load(Ordering::Relaxed) {
        UNSAID => {
            keep(arabic_for("auto"));
            LANGUAGE.load(Ordering::Relaxed) == ARABIC
        }
        now => now == ARABIC,
    }
}

fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| parse(EN, AR))
}

/// Text with a count: its forms in each language, each variable as `{i}`
/// (its place among the English's values).
struct Counted {
    en: Vec<(String, String)>,
    ar: Vec<(String, String)>,
}

/// The texts with a count, by their English (the default form, as `trf`
/// takes it).
fn counted() -> &'static HashMap<String, Counted> {
    static COUNTED: OnceLock<HashMap<String, Counted>> = OnceLock::new();
    COUNTED.get_or_init(|| {
        let ar = messages(AR);
        messages(EN)
            .into_iter()
            .filter_map(|(key, en)| {
                let (Value::Forms(en), Some(Value::Forms(ar))) = (en, ar.get(key)) else {
                    return None;
                };
                let english = en.default_text();
                let order = names_in(english);
                let indexed = |forms: &Forms| {
                    forms
                        .variants
                        .iter()
                        .map(|(c, t)| ((*c).to_owned(), indexed(t, &order)))
                        .collect()
                };
                Some((
                    positional(english),
                    Counted {
                        en: indexed(&en),
                        ar: indexed(ar),
                    },
                ))
            })
            .collect()
    })
}

/// The Arabic number category of `n` (Unicode's plural rules).
pub fn arabic_plural(n: u64) -> &'static str {
    match n {
        0 => "zero",
        1 => "one",
        2 => "two",
        _ => match n % 100 {
            3..=10 => "few",
            11..=99 => "many",
            _ => "other",
        },
    }
}

/// The English number category of `n`.
pub fn english_plural(n: u64) -> &'static str {
    if n == 1 {
        "one"
    } else {
        "other"
    }
}

/// The form of `forms` for `category`, else the default.
fn form<'a>(forms: &'a [(String, String)], category: &str) -> Option<&'a str> {
    forms
        .iter()
        .find(|(c, _)| c == category)
        .or_else(|| forms.iter().find(|(c, _)| c == "other"))
        .map(|(_, t)| t.as_str())
}

/// `text` with each `{i}` replaced by `args[i]`.
fn fill(text: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        match after.split_once('}') {
            Some((i, tail)) if !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()) => {
                if let Some(arg) = i.parse::<usize>().ok().and_then(|i| args.get(i)) {
                    out.push_str(&arg.to_string());
                }
                rest = tail;
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A message's value: text, or the forms of a text with a count.
enum Value<'a> {
    Text(&'a str),
    Forms(Forms<'a>),
}

/// The forms of a text with a count: each form by its category
/// (`other` the default).
struct Forms<'a> {
    /// The count's variable: only a test looks (both languages have one).
    #[cfg(test)]
    var: &'a str,
    variants: Vec<(&'a str, &'a str)>,
}

impl<'a> Forms<'a> {
    fn default_text(&self) -> &'a str {
        self.variants
            .iter()
            .find(|(c, _)| *c == "other")
            .map_or("", |(_, t)| t)
    }
}

/// The messages of a Fluent file by key. The files hold one-line messages
/// of text and variables, and texts with a count written as the module
/// shows (a test keeps it so).
fn messages(ftl: &str) -> HashMap<&str, Value<'_>> {
    let mut out = HashMap::new();
    let mut lines = ftl.lines();
    while let Some(line) = lines.next() {
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        if !(value.starts_with("{ $") && value.ends_with(" ->")) {
            out.insert(key, Value::Text(value));
            continue;
        }
        let mut variants = Vec::new();
        for line in lines.by_ref() {
            let line = line.trim();
            if line == "}" {
                break;
            }
            let line = line.strip_prefix('*').unwrap_or(line);
            if let Some((category, text)) = line.strip_prefix('[').and_then(|l| l.split_once("] "))
            {
                variants.push((category, text));
            }
        }
        out.insert(
            key,
            Value::Forms(Forms {
                #[cfg(test)]
                var: value.trim_start_matches("{ $").trim_end_matches(" ->"),
                variants,
            }),
        );
    }
    out
}

/// The messages of a Fluent file, key → its text (a text with a count: its
/// default form).
fn raw(ftl: &str) -> HashMap<&str, &str> {
    messages(ftl)
        .into_iter()
        .map(|(key, value)| {
            let text = match value {
                Value::Text(t) => t,
                Value::Forms(f) => f.default_text(),
            };
            (key, text)
        })
        .collect()
}

/// The variables of a value, in order.
fn names_in(value: &str) -> Vec<&str> {
    value
        .split("{ $")
        .skip(1)
        .filter_map(|s| s.split_once(" }").map(|(name, _)| name))
        .collect()
}

/// `value` with each `{ $name }` as `{i}`, `i` its place in `order`.
fn indexed(value: &str, order: &[&str]) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("{ $") {
        let Some(end) = rest[at..].find(" }") else {
            break;
        };
        out.push_str(&rest[..at]);
        let name = &rest[at + 3..at + end];
        match order.iter().position(|n| *n == name) {
            Some(i) => out.push_str(&format!("{{{i}}}")),
            None => out.push_str(&rest[at..at + end + 2]),
        }
        rest = &rest[at + end + 2..];
    }
    out.push_str(rest);
    out
}

/// `value` with each `{ $name }` as `{}`.
fn positional(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find("{ $") {
        let Some(end) = rest[at..].find('}') else {
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str("{}");
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

/// The English → Arabic table: the two files joined on the key.
fn parse(en: &str, ar: &str) -> HashMap<String, String> {
    let ar = raw(ar);
    raw(en)
        .into_iter()
        .filter_map(|(key, en)| Some((positional(en), positional(ar.get(key)?))))
        .collect()
}

/// `english` in Arabic, whatever the UI shows: the command palette
/// finds an option by its name in either language (`03` F2.1).
pub fn arabic(english: &str) -> &str {
    table().get(english).map_or(english, String::as_str)
}

/// `english` in the UI language.
pub fn tr(english: &str) -> &str {
    if !is_arabic() {
        return english;
    }
    table().get(english).map_or(english, String::as_str)
}

/// `template` (the English for many, as written in `en.ftl`'s default
/// form) in the UI language, in its form for `count`, each `{}` replaced by
/// the next of `args` (the count among them, where the text shows it).
pub fn trn(template: &str, count: u64, args: &[&dyn std::fmt::Display]) -> String {
    trn_in(is_arabic(), template, count, args)
}

/// [`trn`] with the language given.
fn trn_in(arabic: bool, template: &str, count: u64, args: &[&dyn std::fmt::Display]) -> String {
    let Some(c) = counted().get(template) else {
        return trf(template, args);
    };
    let (forms, category) = if arabic {
        (&c.ar, arabic_plural(count))
    } else {
        (&c.en, english_plural(count))
    };
    match form(forms, category) {
        Some(text) => fill(text, args),
        None => trf(template, args),
    }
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

    #[test]
    fn a_choice_that_is_no_language_follows_windows() {
        assert!(arabic_for("ar"));
        assert!(!arabic_for("en"));
        assert!(!arabic_for("EN"));
        let windows = first_is_arabic(&windows_languages());
        assert_eq!(arabic_for("de"), windows);
        assert_eq!(arabic_for(""), windows);
    }

    #[test]
    fn a_count_takes_its_form_in_each_language() {
        assert_eq!(trn_in(false, "In {} days", 1, &[&1]), "In 1 day");
        assert_eq!(trn_in(false, "In {} days", 5, &[&5]), "In 5 days");
        let days: Vec<String> = [1u64, 2, 3, 11, 100]
            .into_iter()
            .map(|n| trn_in(true, "In {} days", n, &[&n]))
            .collect();
        assert_eq!(
            days,
            [
                "بعد يوم واحد",
                "بعد يومين",
                "بعد 3 أيام",
                "بعد 11 يوماً",
                "بعد 100 يوم"
            ]
        );
        // Not in the table: as `trf`.
        assert_eq!(
            trn_in(true, "{} widgets (test)", 2, &[&2]),
            "2 widgets (test)"
        );
    }

    /// A test that sets Arabic leaves the ones beside it in English (it
    /// had not: their texts came in Arabic under a full run).
    #[test]
    fn a_tests_language_is_its_own() {
        set_language("ar");
        assert!(is_arabic());
        assert_eq!(tr("Cancel"), "إلغاء");
        assert!(!std::thread::spawn(is_arabic).join().unwrap());
        set_language("en");
        assert_eq!(tr("Cancel"), "Cancel");
    }

    #[test]
    fn auto_follows_windows_first_display_language() {
        let list = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(first_is_arabic(&list(&["ar-SA", "en-US"])));
        assert!(first_is_arabic(&list(&["ar"])));
        assert!(first_is_arabic(&list(&["AR-EG"])));
        assert!(!first_is_arabic(&list(&["en-US", "ar-SA"])));
        assert!(!first_is_arabic(&list(&["fr-FR"])));
        assert!(!first_is_arabic(&list(&["a"])));
        assert!(!first_is_arabic(&[]));
        // Windows always names at least one.
        assert!(!windows_languages().is_empty());
        let auto = first_is_arabic(&windows_languages());
        // A value nobody knows is no language either.
        for code in ["auto", "", "fr"] {
            assert_eq!(arabic_for(code), auto, "{code:?}");
        }
        assert!(arabic_for("ar") && !arabic_for("en"));
    }

    #[test]
    fn windows_says_which_languages_read_right_to_left() {
        for (name, yes) in [
            ("ar-SA", true),
            ("he-IL", true),
            ("fa-IR", true),
            ("en-US", false),
            ("ja-JP", false),
            ("", false),
            ("no such", false),
        ] {
            assert_eq!(reads_right_to_left(name), yes, "{name}");
        }
    }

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
        let table = parse(EN, AR);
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
            "missing in locales/:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn every_tweak_has_arabic() {
        let table = parse(EN, AR);
        let mut missing = Vec::new();
        for t in vanta_core::tweaks::catalog::all() {
            for text in [t.title, t.what] {
                if !table.contains_key(text) {
                    missing.push(text);
                }
            }
        }
        for g in vanta_core::tweaks::Group::ALL {
            if !table.contains_key(g.title()) {
                missing.push(g.title());
            }
        }
        assert!(
            missing.is_empty(),
            "missing in locales/:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn the_files_hold_only_what_this_reader_reads() {
        for (name, ftl, categories) in [
            ("en.ftl", EN, &["one", "other"][..]),
            (
                "ar.ftl",
                AR,
                &["zero", "one", "two", "few", "many", "other"][..],
            ),
        ] {
            let mut forms: Option<Vec<&str>> = None;
            for (n, line) in ftl.lines().enumerate() {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let at = format!("{name}:{}: {line:?}", n + 1);
                if let Some(seen) = forms.as_mut() {
                    // A form: `[category] text`, eight spaces in, the
                    // default `*[other]` seven; the end: `}`, four.
                    if line == "    }" {
                        assert_eq!(seen.last(), Some(&"other"), "{at}: [other] last");
                        forms = None;
                        continue;
                    }
                    let form = line
                        .strip_prefix("       *[other] ")
                        .map(|t| ("other", t))
                        .or_else(|| {
                            line.strip_prefix("        [")
                                .and_then(|l| l.split_once("] "))
                        });
                    let (category, text) = form.expect(&at);
                    assert!(
                        categories.contains(&category) && !seen.contains(&category),
                        "{at}"
                    );
                    assert!(seen.last() != Some(&"other"), "{at}: after [other]");
                    seen.push(category);
                    let text = positional(text).replace("{}", "");
                    assert!(!text.contains('{') && !text.contains('}'), "{at}");
                    continue;
                }
                let (key, value) = line.split_once(" = ").expect(&at);
                if let Some(var) = value
                    .strip_prefix("{ $")
                    .and_then(|v| v.strip_suffix(" ->"))
                {
                    assert!(
                        var.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                        "{at}"
                    );
                    forms = Some(Vec::new());
                    continue;
                }
                assert!(
                    !key.is_empty()
                        && key
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                    "{at}"
                );
                assert!(!value.is_empty() && value.trim() == value, "{at}");
                let text = positional(value).replace("{}", "");
                assert!(!text.contains('{') && !text.contains('}'), "{at}");
            }
        }
    }

    #[test]
    fn every_key_has_both_languages_and_its_own_text() {
        let (en, ar) = (raw(EN), raw(AR));
        let mut en_keys: Vec<_> = en.keys().collect();
        let mut ar_keys: Vec<_> = ar.keys().collect();
        en_keys.sort();
        ar_keys.sort();
        assert_eq!(en_keys, ar_keys);
        assert_eq!(
            parse(EN, AR).len(),
            en.len(),
            "an English text with two keys"
        );
    }

    /// The variables of a value, in order.
    fn names(value: &str) -> Vec<&str> {
        value
            .split("{ $")
            .skip(1)
            .filter_map(|s| s.split_once(" }").map(|(name, _)| name))
            .collect()
    }

    #[test]
    fn values_keep_their_order() {
        // The table fills `{}`s in order, so both languages name the
        // values in the same order.
        let ar = raw(AR);
        for (key, en) in raw(EN) {
            if let Some(ar) = ar.get(key) {
                assert_eq!(names(en), names(ar), "`{key}`");
            }
        }
    }

    #[test]
    fn every_entry_keeps_its_placeholders() {
        for (en, ar) in parse(EN, AR) {
            assert_eq!(
                en.matches("{}").count(),
                ar.matches("{}").count(),
                "{en:?} → {ar:?}"
            );
            assert!(!ar.is_empty(), "{en:?} has no Arabic");
        }
    }

    #[test]
    fn numbers_fall_into_their_categories() {
        let ar: Vec<&str> = [0, 1, 2, 3, 10, 11, 99, 100, 101, 102, 103, 111, 1000]
            .into_iter()
            .map(arabic_plural)
            .collect();
        assert_eq!(
            ar,
            [
                "zero", "one", "two", "few", "few", "many", "many", "other", "other", "other",
                "few", "many", "other"
            ]
        );
        assert_eq!(english_plural(1), "one");
        assert_eq!(english_plural(0), "other");
        assert_eq!(english_plural(2), "other");
    }

    #[test]
    fn every_count_has_its_forms_and_its_value() {
        let en = messages(EN);
        let ar = messages(AR);
        for (key, value) in &en {
            let (Value::Forms(e), Some(Value::Forms(a))) = (value, ar.get(key)) else {
                assert!(
                    !matches!(value, Value::Forms(_))
                        && !matches!(ar.get(key), Some(Value::Forms(_))),
                    "`{key}` has forms in one language only"
                );
                continue;
            };
            assert_eq!(e.var, a.var, "`{key}`");
            assert!(names_in(e.default_text()).contains(&e.var), "`{key}`");
            assert!(
                counted().contains_key(&positional(e.default_text())),
                "`{key}`"
            );
        }
    }

    #[test]
    fn values_go_into_the_placeholders() {
        // Not in the table, so the same in both languages.
        assert_eq!(trf("{} of {} (test)", &[&1, &"two"]), "1 of two (test)");
    }
}
