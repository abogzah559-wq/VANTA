//! `cargo xtask ui-lint`: rules every screen's code keeps.
//!
//! - Every string comes from `locales/` (the checks of `i18n-check`).
//! - No colour, radius, spacing or font size is written outside the design
//!   tokens (`02` §12): in the UI crates (`UI_SOURCES`), a colour literal
//!   (`"#1A1A1E"`) or a colour made from numbers (`rgb(…)`,
//!   `Color::new(0.1, …)`, `from_rgb(…)`), and a radius, a spacing or a font
//!   size written as a number (see [`sizes`]), appear only in a `tokens`
//!   module (`tokens.rs` or `tokens/`).
//! - Windows' file dialogs are opened through the app's `file_dialog`,
//!   which gives them an owner Windows writes its own language for: `rfd`
//!   is not named in the UI code.
//! - Every interactive widget has a UI Automation name, and no text is
//!   clipped at 85, 100 and 150 % in either language: the Gallery's
//!   render tests (`apps/vanta/tests/ui_access.rs`, `ui_render.rs`), which
//!   `ui-lint` runs. `verify` runs every test, these with them, and the
//!   checks of the sources ([`check_sources`]).

use std::path::Path;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// The code the token rules cover: the UI toolkit and what is built on it.
const UI_SOURCES: &[&str] = &[
    "crates/vanta-ui/src",
    "apps/vanta/src/home",
    "apps/vanta/src/ui_gallery",
    "apps/vanta-setup/src",
];

/// The Gallery's tests `ui-lint` runs: every page to assistive technology
/// (an interactive widget with no name is an error), and rendered and
/// measured (no text clipped, golden images).
const RENDER_TESTS: [&str; 2] = ["ui_access", "ui_render"];

/// Calls that make a colour out of numbers.
const COLOUR_CALLS: &[&str] = &[
    "rgb",
    "rgba",
    "from_rgb",
    "from_rgba",
    "from_rgb_u8",
    "from_rgba_u8",
    "from_rgba_unmultiplied",
    "from_rgba_premultiplied",
    "from_hex",
    "hex",
];

pub fn task_ui_lint() -> Result<(), String> {
    let root = crate::project_root();
    let mut failed = Vec::new();
    if let Err(e) = check_sources() {
        failed.push(e);
    }

    println!("── names, clipped text and golden images (the Gallery) ──");
    for test in RENDER_TESTS {
        let ran = std::process::Command::new("cargo")
            .current_dir(&root)
            .args([
                "test",
                "--manifest-path",
                "apps/vanta/Cargo.toml",
                "--test",
                test,
            ])
            .status()
            .map_err(|e| format!("cargo test --test {test}: {e}"))?;
        if !ran.success() {
            failed.push(format!("the Gallery's {test} tests failed"));
        }
    }

    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("ui-lint: {}", failed.join("; ")))
    }
}

/// The strings, and the values written outside the tokens.
pub fn check_sources() -> Result<(), String> {
    let root = crate::project_root();
    let mut failed = Vec::new();
    println!("── strings (locales/) ──");
    if let Err(e) = crate::i18n::task_i18n_check() {
        failed.push(e);
    }

    println!("── values outside the tokens, file dialogs opened by hand ──");
    let mut problems = Vec::new();
    let mut files = 0;
    for dir in UI_SOURCES {
        let dir = root.join(dir);
        if dir.is_dir() {
            lint_dir(&root, &dir, &mut files, &mut problems)?;
        }
    }
    for p in &problems {
        eprintln!("  {p}");
    }
    if problems.is_empty() {
        println!("{files} UI source file(s): nothing.");
    } else {
        failed.push(format!(
            "{} value(s) outside the tokens or dialogs by hand",
            problems.len()
        ));
    }

    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}

fn lint_dir(
    root: &Path,
    dir: &Path,
    files: &mut usize,
    problems: &mut Vec<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let tokens_module = path.file_stem().is_some_and(|s| s == "tokens");
        if path.is_dir() {
            if !tokens_module {
                lint_dir(root, &path, files, problems)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") && !tokens_module {
            *files += 1;
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let tokens: TokenStream = text
                .parse()
                .map_err(|e| format!("{}: {e:?}", path.display()))?;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            let mut found = colours(tokens.clone());
            found.extend(dialogs(tokens.clone()));
            found.extend(sizes(tokens));
            found.sort();
            for (line, what) in found {
                problems.push(format!("{rel}:{line}: {what}"));
            }
        }
    }
    Ok(())
}

/// Colours written as values: (line, what was found).
fn colours(tokens: TokenStream) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Literal(l) => {
                let s = l.to_string();
                if is_hex_colour(s.trim_matches('"')) && s.starts_with('"') {
                    out.push((l.span().start().line, format!("colour literal {s}")));
                }
            }
            TokenTree::Ident(id) if COLOUR_CALLS.contains(&id.to_string().as_str()) => {
                if let Some(TokenTree::Group(g)) = tokens.get(i + 1) {
                    if g.delimiter() == Delimiter::Parenthesis && starts_with_number(g.stream()) {
                        out.push((
                            id.span().start().line,
                            format!("colour from numbers: {id}(…)"),
                        ));
                    }
                }
            }
            TokenTree::Group(g) => out.extend(colours(g.stream())),
            _ => {}
        }
    }
    out
}

/// File dialogs opened by hand (see the module).
fn dialogs(tokens: TokenStream) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Ident(id) if id == "rfd" => out.push((
                id.span().start().line,
                "a file dialog not opened with `file_dialog::over`".to_owned(),
            )),
            TokenTree::Group(g) => out.extend(dialogs(g.stream())),
            _ => {}
        }
    }
    out
}

/// `Color::new(0.1, …)`-style calls are caught by their first argument.
fn starts_with_number(stream: TokenStream) -> bool {
    match stream.into_iter().next() {
        Some(TokenTree::Literal(l)) => l
            .to_string()
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit()),
        Some(TokenTree::Punct(p)) => p.as_char() == '-',
        _ => false,
    }
}

/// What a number written in the UI code stands for, by where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Measure {
    Radius,
    Spacing,
    FontSize,
}

impl Measure {
    fn word(self) -> &'static str {
        match self {
            Measure::Radius => "radius",
            Measure::Spacing => "spacing",
            Measure::FontSize => "font size",
        }
    }

    /// What a name given a value says it is.
    fn of_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let ends = |words: &[&str]| {
            words
                .iter()
                .any(|w| lower == *w || lower.ends_with(&format!("_{w}")))
        };
        if lower.contains("radius") || lower.contains("corner") {
            Some(Measure::Radius)
        } else if ends(&[
            "gap", "pad", "padding", "margin", "spacing", "inset", "insets",
        ]) {
            Some(Measure::Spacing)
        } else if lower == "font_size" || lower == "fontsize" {
            Some(Measure::FontSize)
        } else {
            None
        }
    }
}

/// A number other than zero (zero is no size).
fn is_measure(token: Option<&TokenTree>) -> bool {
    let Some(TokenTree::Literal(l)) = token else {
        return false;
    };
    let s = l.to_string();
    if !s.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let digits: String = s
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '_')
        .chars()
        .filter(|&c| c != '_')
        .collect();
    digits.parse::<f64>().is_ok_and(|v| v != 0.0)
}

/// The first value in `stream`, past a minus sign: a number standing alone
/// (not one that scales a token, as `2.0 * space::CARD_PADDING`)?
fn starts_with_measure(stream: TokenStream) -> bool {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let at = usize::from(matches!(tokens.first(), Some(TokenTree::Punct(p)) if p.as_char() == '-'));
    let alone = match tokens.get(at + 1) {
        None => true,
        Some(TokenTree::Punct(p)) => p.as_char() == ',' || p.as_char() == ';',
        _ => false,
    };
    alone && is_measure(tokens.get(at))
}

/// After `tokens[i]`: `: number` (a field) or `= number` (a binding), or
/// `(number, …)` (a call).
fn given_number(tokens: &[TokenTree], i: usize) -> bool {
    match tokens.get(i + 1) {
        Some(TokenTree::Punct(p)) if p.as_char() == ':' || p.as_char() == '=' => {
            // Not `::`, `==`, `=>`, `:` before a type.
            if p.spacing() == proc_macro2::Spacing::Joint {
                return false;
            }
            // `const GAP: f32 = 12.0`: past the type.
            let at = match (tokens.get(i + 2), tokens.get(i + 3)) {
                (Some(TokenTree::Ident(_)), Some(TokenTree::Punct(q)))
                    if p.as_char() == ':' && q.as_char() == '=' =>
                {
                    i + 4
                }
                _ => i + 2,
            };
            let rest: TokenStream = tokens.iter().skip(at).take(3).cloned().collect();
            starts_with_measure(rest)
        }
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
            starts_with_measure(g.stream())
        }
        _ => false,
    }
}

/// Radii, spacing and font sizes written as numbers: (line, what was
/// found). A number given to a name that says it is one (`corner: 6.0`,
/// `.gap(8.0)`, `let padding = 12.0`); a corner given to a look
/// (`Look::new(6.0, …)`); spacing given to insets (`Insets::all(12.0)`,
/// `Insets { top: 4.0, … }`); a font size given to a type step (`Step {
/// size: 14.0, … }`) or a text format. Test code is left out.
fn sizes(tokens: TokenStream) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut skip_test = false;
    for (i, token) in tokens.iter().enumerate() {
        if skip_test {
            if matches!(token, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace) {
                skip_test = false;
            }
            continue;
        }
        match token {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                if let Some(TokenTree::Group(g)) = tokens.get(i + 1) {
                    let attribute = g.stream().to_string().replace(' ', "");
                    if attribute == "cfg(test)" {
                        skip_test = true;
                    }
                }
            }
            TokenTree::Ident(id) => {
                let name = id.to_string();
                let line = id.span().start().line;
                let path_call = |head: &str, calls: &[&str]| {
                    name == head
                        && matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':')
                        && matches!(tokens.get(i + 3), Some(TokenTree::Ident(c)) if calls.contains(&c.to_string().as_str()))
                        && matches!(tokens.get(i + 4), Some(TokenTree::Group(g)) if starts_with_measure(g.stream()))
                };
                let found =
                    if let Some(m) = Measure::of_name(&name).filter(|_| given_number(&tokens, i)) {
                        Some(m)
                    } else if path_call("Look", &["new"]) {
                        Some(Measure::Radius)
                    } else if path_call("Insets", &["all", "symmetric", "new", "uniform"]) {
                        Some(Measure::Spacing)
                    } else if name == "CreateTextFormat" {
                        match tokens.get(i + 1) {
                            Some(TokenTree::Group(g))
                                if g.stream().into_iter().any(|t| is_measure(Some(&t))) =>
                            {
                                Some(Measure::FontSize)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                if let Some(m) = found {
                    out.push((
                        line,
                        format!("{} written as a number at `{name}`", m.word()),
                    ));
                }
                // Fields of insets and type steps.
                let fields = match name.as_str() {
                    "Insets" => Some((
                        Measure::Spacing,
                        &["top", "bottom", "start", "end", "left", "right"][..],
                    )),
                    "Step" => Some((Measure::FontSize, &["size"][..])),
                    _ => None,
                };
                if let (Some((m, names)), Some(TokenTree::Group(g))) = (fields, tokens.get(i + 1)) {
                    if g.delimiter() == Delimiter::Brace {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        for (j, t) in inner.iter().enumerate() {
                            if let TokenTree::Ident(f) = t {
                                if names.contains(&f.to_string().as_str())
                                    && given_number(&inner, j)
                                {
                                    out.push((
                                        f.span().start().line,
                                        format!(
                                            "{} written as a number at `{name} {{ {f}: … }}`",
                                            m.word()
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            TokenTree::Group(g) => out.extend(sizes(g.stream())),
            _ => {}
        }
    }
    out
}

/// `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA`.
fn is_hex_colour(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(src: &str) -> Vec<(usize, String)> {
        colours(src.parse().unwrap())
    }

    #[test]
    fn colours_written_as_values_are_found() {
        let hits = found(
            "fn f() {\n let a = \"#1A1A1E\";\n let b = Color::from_rgb(10, 20, 30);\n let c = rgba(1.0, 0.5, 0.0, 1.0);\n}",
        );
        let lines: Vec<usize> = hits.iter().map(|(l, _)| *l).collect();
        assert_eq!(lines, [2, 3, 4], "{hits:?}");
    }

    #[test]
    fn colours_from_the_tokens_pass() {
        assert!(found("fn f() { let a = tokens::ACCENT; let b = rgb(base.r, 0, 0); }").is_empty());
        assert!(found("fn f() { let s = \"#tag\"; let t = \"#12345\"; }").is_empty());
    }

    #[test]
    fn file_dialogs_opened_by_hand_are_found() {
        let found = |src: &str| dialogs(src.parse().unwrap());
        let by_hand = "fn f() {\n on(|| rfd::FileDialog::new().pick_file());\n}";
        assert_eq!(found(by_hand).len(), 1);
        assert_eq!(found(by_hand)[0].0, 2);
        assert!(found("fn f() { file_dialog::over(o, |d| d.pick_file()); }").is_empty());
    }

    fn measures(src: &str) -> Vec<(usize, String)> {
        sizes(src.parse().unwrap())
    }

    #[test]
    fn radii_spacing_and_font_sizes_written_as_numbers_are_found() {
        let hits = measures(
            "fn f() {
 let corner = 6.0;
 let s = Stack::row().gap(8.0);
 let l = Look::new(10.0, fill, None);
 let i = Insets::all(12.0);
 let j = Insets { top: 4.0, ..Insets::default() };
 let t = Step { size: 14.0, line: 20.0 };
 let r = Plate { radius: -2.0 };
}
const ROW_GAP: f32 = 12.0;",
        );
        let lines: Vec<usize> = hits.iter().map(|(l, _)| *l).collect();
        assert_eq!(lines, [2, 3, 4, 5, 6, 7, 8, 10], "{hits:?}");
        assert!(hits[0].1.starts_with("radius"), "{hits:?}");
        assert!(hits[1].1.starts_with("spacing"), "{hits:?}");
        assert!(hits[5].1.starts_with("font size"), "{hits:?}");
    }

    #[test]
    fn measures_from_the_tokens_pass() {
        let src = "fn f(corner: f32) {
 let pad = 2.0 * space::CARD_PADDING;
 let s = Stack::row().gap(space::SCALE[2]);
 let l = Look::new(radius::SM, fill, None);
 let i = Insets::all(0.0);
 let gap = space::CARD_GAP;
 let corner_at = corner(rect);
 let size = 14.0;
}
#[cfg(test)]
mod tests {
 fn g() { let i = Insets::all(12.0); }
}";
        assert!(measures(src).is_empty(), "{:?}", measures(src));
    }

    #[test]
    fn hex_colours_have_three_four_six_or_eight_digits() {
        for ok in ["#fff", "#ffff", "#7C6CFF", "#7C6CFF80"] {
            assert!(is_hex_colour(ok), "{ok}");
        }
        for not in ["fff", "#ff", "#fffff", "#GGGGGG", "#7C6CFF8"] {
            assert!(!is_hex_colour(not), "{not}");
        }
    }
}
