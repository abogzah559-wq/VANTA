//! `cargo xtask release-notes <version> [--app]`: a release's text on the
//! standard output: its section of `CHANGELOG.md`, with its highlights
//! (`release-highlights.md`) first. With `--app` it is the text of the app's
//! update sheet (`latest.json`): the highlights in Arabic too
//! (`locales/highlights-ar.md`), as the app itself puts them there
//! (`update_check::with_highlights`).
//!
//! Each paragraph and each item is one line: GitHub's release page breaks a
//! line where the text does, and VANTA 0.1.0 shows an item's first line only.

use std::env;

/// The titles of the highlights in the notes, English and Arabic.
const TITLES: [&str; 2] = ["Highlights", "أبرز الجديد"];

/// The highlights' files, in the same order.
const FILES: [&str; 2] = ["release-highlights.md", "locales/highlights-ar.md"];

pub fn task_release_notes() -> Result<(), String> {
    let version = env::args()
        .nth(2)
        .ok_or("usage: cargo xtask release-notes <version> [--app]")?;
    let app = env::args().skip(3).any(|a| a == "--app");
    let root = crate::project_root();
    let read = |name: &str| {
        std::fs::read_to_string(root.join(name)).map_err(|e| format!("cannot read {name}: {e}"))
    };
    let highlights = [
        read(FILES[0])?,
        if app { read(FILES[1])? } else { String::new() },
    ];
    let notes = notes(&read("CHANGELOG.md")?, &highlights, &version)
        .ok_or_else(|| format!("CHANGELOG.md has no section [{version}]"))?;
    println!("{notes}");
    Ok(())
}

/// The section of `version` (a beta's is its release's) in `changelog`,
/// with that version's `highlights`, English and Arabic, first.
fn notes(changelog: &str, highlights: &[String; 2], version: &str) -> Option<String> {
    let version = version.trim_start_matches('v').split('-').next()?;
    let mut lines = changelog
        .lines()
        .skip_while(|l| !l.starts_with(&format!("## [{version}]")));
    let mut out = vec![lines.next()?.to_owned()];
    for (title, file) in TITLES.iter().zip(highlights) {
        let items = of_version(file, version);
        if !items.is_empty() {
            out.extend([String::new(), format!("### {title}"), String::new()]);
            out.extend(items);
        }
    }
    for line in lines.take_while(|l| !l.starts_with("## ")) {
        let text = line.trim();
        let begins = text.is_empty() || ["#", "* ", "- "].iter().any(|m| text.starts_with(m));
        match out.last_mut() {
            Some(last) if !begins && !last.is_empty() && !last.starts_with('#') => {
                last.push(' ');
                last.push_str(text);
            }
            _ => out.push(text.to_owned()),
        }
    }
    Some(out.join("\n").trim_end().to_owned())
}

/// The highlights for `version` in a file; none when it is for another one.
/// HTML comments (its instructions) are skipped.
fn of_version(text: &str, version: &str) -> Vec<String> {
    let mut visible = String::new();
    let mut rest = text;
    while let Some((before, comment)) = rest.split_once("<!--") {
        visible.push_str(before);
        rest = comment.split_once("-->").map_or("", |(_, after)| after);
    }
    visible.push_str(rest);
    visible
        .lines()
        .map(str::trim)
        .skip_while(|l| l.strip_prefix("# ").map(str::trim) != Some(version))
        .skip(1)
        .take_while(|l| !l.starts_with("# "))
        .filter(|l| l.starts_with("- "))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "# Changelog\n\n## [0.3.0](x)\n\nWritten\nagain.\n\n### Bar\n\n* One thing\n  over two lines.\n* Another.\n\n## [0.2.0](x)\n\n* Old.\n";
    const TOLD: &str =
        "<!--\n# 0.3.0\n- not this\n-->\n\n# 0.3.0\n- **Big** — good.\n\n# 0.2.0\n- Older.\n";
    const TOLD_ARABIC: &str = "# 0.3.0\n- **كبير** — جيد.\n\n# 0.2.0\n- أقدم.\n";

    fn files(english: &str, arabic: &str) -> [String; 2] {
        [english.to_owned(), arabic.to_owned()]
    }

    #[test]
    fn a_release_s_notes_start_with_its_highlights_and_break_no_line() {
        let want = "## [0.3.0](x)\n\n### Highlights\n\n- **Big** — good.\n\n### أبرز الجديد\n\n- **كبير** — جيد.\n\nWritten again.\n\n### Bar\n\n* One thing over two lines.\n* Another.";
        let app = files(TOLD, TOLD_ARABIC);
        assert_eq!(notes(LOG, &app, "0.3.0").as_deref(), Some(want));
        // A beta has its release's.
        assert_eq!(notes(LOG, &app, "v0.3.0-beta.1").as_deref(), Some(want));
        // The page's has the English ones alone.
        let page = notes(LOG, &files(TOLD, ""), "0.3.0").unwrap();
        assert_eq!(
            page,
            want.replace("### أبرز الجديد\n\n- **كبير** — جيد.\n\n", "")
        );
    }

    #[test]
    fn highlights_of_another_version_and_unknown_versions_are_none() {
        let old = files("# 0.1.0\n- Long ago.\n", "");
        assert_eq!(
            notes(LOG, &old, "0.2.0").as_deref(),
            Some("## [0.2.0](x)\n\n* Old.")
        );
        assert_eq!(notes(LOG, &old, "0.4.0"), None);
    }

    /// The version being worked on has its notes, highlights in both
    /// languages, before it is tagged.
    #[test]
    fn this_version_s_notes_are_written() {
        let root = crate::project_root();
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let app = read("apps/vanta/Cargo.toml");
        let version = app
            .lines()
            .find_map(|l| l.strip_prefix("version = \""))
            .and_then(|l| l.split('"').next())
            .unwrap();
        let notes = notes(&read("CHANGELOG.md"), &FILES.map(read), version);
        let notes = notes.expect("a section in CHANGELOG.md");
        for title in TITLES {
            assert!(notes.contains(&format!("### {title}\n")), "no {title}");
        }
    }
}
