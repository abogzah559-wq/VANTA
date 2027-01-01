//! What a release brings, for its user: the "what's new" sheet (`07` P8).
//!
//! A release's notes are its section of `CHANGELOG.md`, with the
//! highlights written for users first ([`crate::update_check::with_highlights`]):
//! in English and, under a title of their own, in Arabic. The sheet shows
//! the highlights in the app's language; a release without them shows its
//! changes as they are.

/// The titles of the highlights in the notes, English and Arabic.
pub const HIGHLIGHTS: &str = "Highlights";
pub const HIGHLIGHTS_ARABIC: &str = "أبرز الجديد";

/// The most lines a release without highlights shows: the rest is on its
/// page.
const MOST: usize = 12;

/// One thing a release brings: its name in a few words, when it has one,
/// and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub title: Option<String>,
    pub text: String,
}

/// `[text](link)` as `text`, and no emphasis marks.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let end = after[close + 2..].find(')')?;
            Some((close, close + 2 + end + 1))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "").trim().to_owned()
}

/// `text` as a sentence of its own: after a title and a dash it starts
/// small.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// `**Title** — what it does`, or a line without a title.
fn item(line: &str) -> Item {
    let titled = line
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"))
        .filter(|(title, _)| !title.trim().is_empty());
    match titled {
        Some((title, rest)) => {
            let text = plain(rest.trim_start_matches([' ', '—', '–', '-', ':']));
            let text = sentence(&text);
            Item {
                title: Some(plain(title.trim_end_matches(':'))),
                text,
            }
        }
        None => Item {
            title: None,
            text: plain(line),
        },
    }
}

/// The items of the notes' first release, by the title over them. A line
/// that goes on under its item is joined to it.
fn sections(notes: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut releases = 0;
    let mut open = false;
    for line in notes.lines() {
        let text = line.trim();
        if text.starts_with("## ") {
            releases += 1;
            if releases > 1 {
                break;
            }
            open = false;
        } else if let Some(title) = text.strip_prefix("### ") {
            out.push((title.trim().to_owned(), Vec::new()));
            open = false;
        } else if let Some(entry) = text.strip_prefix("* ").or_else(|| text.strip_prefix("- ")) {
            if out.is_empty() {
                out.push((String::new(), Vec::new()));
            }
            if let Some((_, items)) = out.last_mut() {
                items.push(entry.trim().to_owned());
            }
            open = true;
        } else if text.is_empty() {
            open = false;
        } else if open {
            if let Some(last) = out.last_mut().and_then(|(_, items)| items.last_mut()) {
                last.push(' ');
                last.push_str(text);
            }
        }
    }
    out.retain(|(_, items)| !items.is_empty());
    out
}

/// What the notes' first release brings, in the app's language: its
/// highlights, or its changes when it has none.
pub fn items(notes: &str, arabic: bool) -> Vec<Item> {
    let sections = sections(notes);
    let titled = |title: &str| {
        sections
            .iter()
            .find(|(t, _)| t.eq_ignore_ascii_case(title))
            .map(|(_, items)| items)
    };
    let highlights = arabic
        .then(|| titled(HIGHLIGHTS_ARABIC))
        .flatten()
        .or_else(|| titled(HIGHLIGHTS));
    match highlights {
        Some(items) => items.iter().map(|l| item(l)).collect(),
        None => sections
            .iter()
            .flat_map(|(_, items)| items)
            .take(MOST)
            .map(|l| item(l))
            .collect(),
    }
}

/// What this VANTA brings.
pub fn here(arabic: bool) -> Vec<Item> {
    use crate::update_check::{
        with_highlights, APP_VERSION, BUNDLED_CHANGELOG, BUNDLED_HIGHLIGHTS,
        BUNDLED_HIGHLIGHTS_ARABIC,
    };
    let all = with_highlights(
        BUNDLED_CHANGELOG,
        BUNDLED_HIGHLIGHTS,
        BUNDLED_HIGHLIGHTS_ARABIC,
    );
    items(from(&all, APP_VERSION), arabic)
}

/// The changelog from `version`'s heading on (all of it when it has none:
/// a build between releases shows the newest).
fn from<'a>(changelog: &'a str, version: &str) -> &'a str {
    let mut at = 0;
    for line in changelog.split_inclusive('\n') {
        let heading = line
            .strip_prefix("## ")
            .map(|h| h.trim_start_matches(['[', 'v']))
            .and_then(|h| h.strip_prefix(version));
        let whole = heading.is_some_and(|rest| {
            !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        });
        if whole {
            return &changelog[at..];
        }
        at += line.len();
    }
    changelog
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "\
## [0.3.0](https://x/releases/tag/v0.3.0)

Third release.

### Highlights

- **Replay** — the last minutes,
  always ready.
- **Bar**: yours.

### أبرز الجديد

- **الإعادة** — آخر الدقائق جاهزة دائمًا.

### Fixed

* A thing ([#12](https://x/12)) in `a.rs`.

## [0.2.0](https://x)

### Highlights

- Old.
";

    #[test]
    fn the_highlights_are_in_the_apps_language() {
        let english = items(NOTES, false);
        assert_eq!(
            english,
            [
                Item {
                    title: Some("Replay".into()),
                    text: "The last minutes, always ready.".into()
                },
                Item {
                    title: Some("Bar".into()),
                    text: "Yours.".into()
                },
            ]
        );
        let arabic = items(NOTES, true);
        assert_eq!(arabic.len(), 1);
        assert_eq!(arabic[0].title.as_deref(), Some("الإعادة"));
        // A release without Arabic ones shows the English.
        let without = NOTES.replace(HIGHLIGHTS_ARABIC, "Other");
        assert_eq!(items(&without, true), english);
    }

    #[test]
    fn a_release_without_highlights_shows_its_changes() {
        let notes = "## 0.2.1\n\n### Fixed\n\n* A thing ([#12](https://x/12)) in `a.rs`.\n* **Bar:** another.\n";
        assert_eq!(
            items(notes, false),
            [
                Item {
                    title: None,
                    text: "A thing (#12) in a.rs.".into()
                },
                Item {
                    title: Some("Bar".into()),
                    text: "Another.".into()
                },
            ]
        );
        let many = format!("## 1.0.0\n{}", "* one\n".repeat(40));
        assert_eq!(items(&many, false).len(), MOST);
        assert_eq!(items("", false), []);
        assert_eq!(items("See https://x/releases", true), []);
    }

    #[test]
    fn a_version_is_found_by_its_whole_heading() {
        let log = "# Changelog\n\n## [0.2.0-rc.1](x)\n\n* rc\n\n## [0.2.0](x)\n\n* it\n\n## v0.1.0\n\n* old\n";
        let of = |v| items(from(log, v), false)[0].text.clone();
        assert_eq!(of("0.2.0"), "it");
        assert_eq!(of("0.2.0-rc.1"), "rc");
        assert_eq!(of("0.1.0"), "old");
        assert_eq!(of("9.9.9"), "rc", "none: the newest");
    }

    #[test]
    fn this_version_says_what_it_brings_in_both_languages() {
        for arabic in [false, true] {
            let items = here(arabic);
            assert!(!items.is_empty());
            assert!(items.iter().all(|i| !i.text.is_empty()));
        }
        let own = here(true);
        assert!(own[0].text.chars().any(|c| ('ء'..='ي').contains(&c)));
    }
}
