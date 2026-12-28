//! `cargo xtask i18n-check`: the strings in `locales/`.
//!
//! `locales/en.ftl` and `locales/ar.ftl` hold every string of the UI as
//! Fluent messages under the same keys. The check fails on:
//! - a file that does not parse, or a key written twice in one file;
//! - a key only one of the languages has;
//! - a key whose variables differ between the languages;
//! - a string the code asks for that has no key (`tr("…")`, `trf("…")`,
//!   `arabic("…")`), or hands to a function that asks for it ([`handed`]);
//!   any other text handed on (`tr(name)`) is not known here, and the check
//!   says how many calls there are;
//! - a key nothing in the code uses.
//!
//! `locales/retired/` keeps translations of text the app no longer shows,
//! in the same form, for when it shows it again. They are checked the same
//! way except for use, and a retired key whose text is used again is
//! reported so it moves back.
//!
//! The 0.1.0 app looks its strings up by their English text, so a key is
//! used when its English text (each variable as `{}`) is a string literal in
//! `apps/` or `crates/`, a format string of the same shape, or a heading or
//! bold title of a Markdown file the code bundles with `include_str!` (the
//! release notes). Doc comments and `#[cfg(test)]` modules don't count.

mod handed;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use fluent_syntax::ast;
use proc_macro2::{Delimiter, Literal, TokenStream, TokenTree};

/// The languages, English first: its text is what the code looks up.
const LANGUAGES: [&str; 2] = ["en", "ar"];

/// Where the code that uses the strings lives.
const SOURCES: [&str; 2] = ["apps", "crates"];

pub fn task_i18n_check() -> Result<(), String> {
    let root = crate::project_root();
    let report = check(&root)?;
    if report.problems.is_empty() {
        println!(
            "i18n-check: {} keys ({} retired), the same in every language, all used.",
            report.keys, report.retired
        );
        println!(
            "  not checked for a key: the texts of {} calls that are handed one (`tr(name)`)",
            report.handed
        );
        return Ok(());
    }
    for p in &report.problems {
        eprintln!("  {p}");
    }
    Err(format!("i18n-check: {} problem(s)", report.problems.len()))
}

struct Report {
    keys: usize,
    retired: usize,
    /// Calls that ask for a text they do not name.
    handed: usize,
    problems: Vec<String>,
}

fn check(root: &Path) -> Result<Report, String> {
    let mut problems = Vec::new();
    let locales = root.join("locales");
    let english = load(&locales, "", &mut problems)?;
    let retired_dir = locales.join("retired");
    let retired = if retired_dir.is_dir() {
        load(&retired_dir, "retired/", &mut problems)?
    } else {
        BTreeMap::new()
    };

    let mut code = Code::default();
    for dir in SOURCES {
        let dir = root.join(dir);
        if dir.is_dir() {
            scan(&dir, &mut code)?;
        }
    }
    let texts: HashSet<&str> = english
        .values()
        .filter_map(|m| m.template.as_deref())
        .collect();
    let given = code.given.texts();
    // A test's helpers are given names of its own.
    let in_tests = |file: &Path| file.components().any(|c| c.as_os_str() == "tests");
    let given: BTreeSet<&(PathBuf, String)> =
        given.iter().filter(|(file, _)| !in_tests(file)).collect();
    for (file, text) in code.asked.iter().chain(given) {
        if !texts.contains(text.as_str()) {
            let file = file.strip_prefix(root).unwrap_or(file);
            problems.push(format!("{}: no key has the text {text:?}", file.display()));
        }
    }
    for (key, m) in &english {
        if !m
            .template
            .as_ref()
            .is_some_and(|t| code.literals.contains(t))
        {
            problems.push(format!("en.ftl:{}: `{key}` is not used", m.line));
        }
    }
    for (key, m) in &retired {
        if english.contains_key(key) {
            problems.push(format!(
                "retired/en.ftl:{}: `{key}` is also in en.ftl",
                m.line
            ));
        } else if m
            .template
            .as_ref()
            .is_some_and(|t| code.literals.contains(t))
        {
            problems.push(format!(
                "retired/en.ftl:{}: `{key}` is used again: move it to en.ftl and ar.ftl",
                m.line
            ));
        }
    }
    Ok(Report {
        keys: english.len(),
        retired: retired.len(),
        handed: code.handed,
        problems,
    })
}

/// The English messages of the `.ftl` files in `dir`, after checking that
/// every language has the same keys with the same variables.
fn load(
    dir: &Path,
    label: &str,
    problems: &mut Vec<String>,
) -> Result<BTreeMap<String, Message>, String> {
    let mut locales = Vec::new();
    for lang in LANGUAGES {
        let path = dir.join(format!("{lang}.ftl"));
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = format!("{label}{lang}.ftl");
        let found = messages(&name, &text, problems);
        locales.push((name, found));
    }
    let (en_name, english) = locales.remove(0);
    for (name, other) in &locales {
        for key in english.keys().filter(|k| !other.contains_key(*k)) {
            problems.push(format!("{name}: missing key `{key}`"));
        }
        for key in other.keys().filter(|k| !english.contains_key(*k)) {
            problems.push(format!("{en_name}: missing key `{key}` (in {name})"));
        }
        for (key, en) in &english {
            if let Some(m) = other.get(key) {
                if m.vars != en.vars {
                    problems.push(format!(
                        "{name}:{}: `{key}` has {:?}, {en_name} has {:?}",
                        m.line, m.vars, en.vars
                    ));
                }
            }
        }
    }
    Ok(english)
}

/// One message: its variables, its text with each variable as `{}` (when it
/// is only text and variables) and the line it starts on.
struct Message {
    vars: BTreeSet<String>,
    template: Option<String>,
    line: usize,
}

/// The messages of one file by key; what is wrong with it goes to `problems`.
fn messages(name: &str, text: &str, problems: &mut Vec<String>) -> BTreeMap<String, Message> {
    let resource = match fluent_syntax::parser::parse(text) {
        Ok(r) => r,
        Err((r, errors)) => {
            for e in errors {
                let at = e.slice.as_ref().map_or(e.pos.start, |s| s.start);
                problems.push(format!("{name}:{}: {}", line_at(text, at), e.kind));
            }
            r
        }
    };
    let mut out = BTreeMap::new();
    for entry in &resource.body {
        match entry {
            ast::Entry::Message(m) => {
                let line = line_at(text, offset_in(text, m.id.name));
                let mut vars = BTreeSet::new();
                if let Some(value) = &m.value {
                    vars_in_pattern(value, &mut vars);
                }
                for a in &m.attributes {
                    vars_in_pattern(&a.value, &mut vars);
                }
                let template = m.value.as_ref().and_then(template_of);
                let key = m.id.name.to_owned();
                if let Some(value) = &m.value {
                    forms_problems(name, line, &key, value, problems);
                }
                if out.contains_key(&key) {
                    problems.push(format!("{name}:{line}: `{key}` is written twice"));
                }
                out.insert(
                    key,
                    Message {
                        vars,
                        template,
                        line,
                    },
                );
            }
            ast::Entry::Junk { content } => {
                let line = line_at(text, offset_in(text, content));
                problems.push(format!(
                    "{name}:{line}: not a message: {:?}",
                    content.trim()
                ));
            }
            _ => {}
        }
    }
    out
}

/// Where `part` (a slice of `text`) starts in it.
fn offset_in(text: &str, part: &str) -> usize {
    (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize)
}

/// The 1-based line of byte `at`.
fn line_at(text: &str, at: usize) -> usize {
    text.get(..at).map_or(0, |t| t.matches('\n').count()) + 1
}

fn vars_in_pattern(p: &ast::Pattern<&str>, vars: &mut BTreeSet<String>) {
    for e in &p.elements {
        if let ast::PatternElement::Placeable { expression } = e {
            vars_in_expression(expression, vars);
        }
    }
}

fn vars_in_expression(e: &ast::Expression<&str>, vars: &mut BTreeSet<String>) {
    match e {
        ast::Expression::Select { selector, variants } => {
            vars_in_inline(selector, vars);
            for v in variants {
                vars_in_pattern(&v.value, vars);
            }
        }
        ast::Expression::Inline(i) => vars_in_inline(i, vars),
    }
}

fn vars_in_inline(i: &ast::InlineExpression<&str>, vars: &mut BTreeSet<String>) {
    match i {
        ast::InlineExpression::VariableReference { id } => {
            vars.insert(id.name.to_owned());
        }
        ast::InlineExpression::FunctionReference { arguments, .. } => {
            vars_in_arguments(arguments, vars);
        }
        ast::InlineExpression::TermReference {
            arguments: Some(arguments),
            ..
        } => vars_in_arguments(arguments, vars),
        ast::InlineExpression::Placeable { expression } => vars_in_expression(expression, vars),
        _ => {}
    }
}

fn vars_in_arguments(a: &ast::CallArguments<&str>, vars: &mut BTreeSet<String>) {
    for p in &a.positional {
        vars_in_inline(p, vars);
    }
    for n in &a.named {
        vars_in_inline(&n.value, vars);
    }
}

/// The plural forms each language writes (`01` §6), its own number's
/// categories as Unicode names them; `other` is the one taken otherwise.
const FORMS: &[(&str, &[&str])] = &[
    ("en.ftl", &["one", "other"]),
    ("ar.ftl", &["zero", "one", "two", "few", "many", "other"]),
];

/// A message that is one choice by a number: its variable and its forms.
fn choice<'p, 's>(p: &'p ast::Pattern<&'s str>) -> Option<(&'s str, &'p [ast::Variant<&'s str>])> {
    match p.elements.as_slice() {
        [ast::PatternElement::Placeable {
            expression:
                ast::Expression::Select {
                    selector: ast::InlineExpression::VariableReference { id },
                    variants,
                },
        }] => Some((id.name, variants.as_slice())),
        _ => None,
    }
}

/// What is wrong with a message's plural forms: only the language's own
/// categories, `other` the default, each form text and variables only.
fn forms_problems(
    name: &str,
    line: usize,
    key: &str,
    value: &ast::Pattern<&str>,
    problems: &mut Vec<String>,
) {
    let Some((_, variants)) = choice(value) else {
        return;
    };
    let file = name.rsplit('/').next().unwrap_or(name);
    let allowed = FORMS
        .iter()
        .find(|(f, _)| *f == file)
        .map_or(&[][..], |(_, a)| *a);
    for v in variants {
        let category = match &v.key {
            ast::VariantKey::Identifier { name } => *name,
            ast::VariantKey::NumberLiteral { value } => value,
        };
        if !allowed.contains(&category) {
            problems.push(format!("{name}:{line}: `{key}` has the form [{category}]"));
        }
        if v.default != (category == "other") {
            problems.push(format!("{name}:{line}: `{key}` must default to [other]"));
        }
        if template_of(&v.value).is_none() {
            problems.push(format!("{name}:{line}: `{key}` [{category}] is not text"));
        }
    }
}

/// The message's text with each variable as `{}`; `None` when it has more
/// than text, variables and quoted characters (a reference, a choice inside
/// text). A choice by a number is its default form's text.
fn template_of(p: &ast::Pattern<&str>) -> Option<String> {
    if let Some((_, variants)) = choice(p) {
        return variants
            .iter()
            .find(|v| v.default)
            .and_then(|v| template_of(&v.value));
    }
    let mut out = String::new();
    for e in &p.elements {
        match e {
            ast::PatternElement::TextElement { value } => out.push_str(value),
            ast::PatternElement::Placeable {
                expression: ast::Expression::Inline(i),
            } => match i {
                ast::InlineExpression::VariableReference { .. } => out.push_str("{}"),
                ast::InlineExpression::StringLiteral { value } => {
                    out.push_str(&fluent_syntax::unicode::unescape_unicode_to_string(value));
                }
                _ => return None,
            },
            ast::PatternElement::Placeable { .. } => return None,
        }
    }
    Some(out)
}

/// What the Rust sources say about text: every string literal (format
/// strings with their `{…}` as `{}`, also trimmed), the text of bundled
/// Markdown, and the literals handed to `tr`/`trf`.
#[derive(Default)]
struct Code {
    literals: HashSet<String>,
    asked: Vec<(PathBuf, String)>,
    /// Calls of them with something else than a literal.
    handed: usize,
    /// The texts given to the functions such calls are in.
    given: handed::Handed,
}

fn scan(dir: &Path, code: &mut Code) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                scan(&path, code)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let tokens: TokenStream = text
                .parse()
                .map_err(|e| format!("{}: {e:?}", path.display()))?;
            code.given.read(tokens.clone(), &path);
            walk(tokens, &path, code);
        }
    }
    Ok(())
}

fn walk(tokens: TokenStream, file: &Path, code: &mut Code) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut test_next = false;
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                let mut j = i + 1;
                if matches!(tokens.get(j), Some(TokenTree::Punct(p)) if p.as_char() == '!') {
                    j += 1;
                }
                if let Some(TokenTree::Group(g)) = tokens.get(j) {
                    if g.delimiter() == Delimiter::Bracket {
                        let attr = g.stream().to_string().replace(' ', "");
                        // Doc comments (`#[doc = "…"]`) are not text the
                        // app shows; `#[cfg(test)]` marks test code.
                        test_next |= attr == "cfg(test)";
                        i = j + 1;
                        continue;
                    }
                }
            }
            TokenTree::Ident(id) if test_next && id == "mod" => {
                // `mod name { … }`: skip the name and the body.
                i += 3;
                test_next = false;
                continue;
            }
            TokenTree::Ident(id) if id == "tr" || id == "trf" || id == "trn" || id == "arabic" => {
                if let Some(text) = first_string_in(tokens.get(i + 1)) {
                    code.asked.push((file.to_path_buf(), text));
                } else if matches!(tokens.get(i + 1), Some(TokenTree::Group(g))
                    if g.delimiter() == Delimiter::Parenthesis)
                    && !(i > 0 && matches!(&tokens[i - 1], TokenTree::Ident(f) if f == "fn"))
                {
                    code.handed += 1;
                }
            }
            TokenTree::Ident(id) if id == "include_str" => {
                let bang =
                    matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                if let Some(name) = first_string_in(tokens.get(i + 2)).filter(|_| bang) {
                    let path = file.parent().unwrap_or(Path::new(".")).join(name);
                    if path.extension().is_some_and(|e| e == "md") {
                        if let Ok(text) = std::fs::read_to_string(&path) {
                            code.literals.extend(markdown_texts(&text));
                        }
                    }
                }
            }
            TokenTree::Literal(l) => {
                if let Some(text) = string_value(l) {
                    code.literals.insert(as_template(&text));
                    code.literals.insert(as_template(text.trim()));
                }
            }
            TokenTree::Group(g) => walk(g.stream(), file, code),
            _ => {}
        }
        if !matches!(&tokens[i], TokenTree::Punct(_)) {
            test_next = false;
        }
        i += 1;
    }
}

/// The string literal that opens a `( … )` group, as in `tr("…")`.
fn first_string_in(token: Option<&TokenTree>) -> Option<String> {
    let TokenTree::Group(g) = token? else {
        return None;
    };
    if g.delimiter() != Delimiter::Parenthesis {
        return None;
    }
    match g.stream().into_iter().next()? {
        TokenTree::Literal(l) => string_value(&l),
        _ => None,
    }
}

/// The text a Markdown file shows: each line without its heading or list
/// marker, and the bold title at the start of an item (`**Title** — …`).
fn markdown_texts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('#').trim_start();
        let line = line
            .strip_prefix("* ")
            .or_else(|| line.strip_prefix("- "))
            .unwrap_or(line)
            .trim();
        if line.is_empty() {
            continue;
        }
        if let Some((title, _)) = line.strip_prefix("**").and_then(|r| r.split_once("**")) {
            out.push(title.trim().to_owned());
        }
        out.push(line.to_owned());
    }
    out
}

/// The text of a string literal (plain or raw); `None` for anything else.
fn string_value(lit: &Literal) -> Option<String> {
    let s = lit.to_string();
    if let Some(rest) = s.strip_prefix('r') {
        let hashes = rest.len() - rest.trim_start_matches('#').len();
        let body = rest[hashes..].strip_prefix('"')?;
        let end = body.len().checked_sub(hashes + 1)?;
        return Some(body[..end].to_owned());
    }
    let body = s.strip_prefix('"')?.strip_suffix('"')?;
    Some(unescape(body))
}

/// A string literal's escapes resolved.
fn unescape(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            Some('u') => {
                let hex: String = chars
                    .by_ref()
                    .skip_while(|c| *c == '{')
                    .take_while(|c| *c != '}')
                    .collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            // A line continuation: the line break and the next line's
            // leading white space are not part of the string.
            Some('\n') | Some('\r') => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// `text` with each format placeholder (`{}`, `{name}`, `{0:>3}`) as `{}`
/// and `{{`/`}}` as one brace.
fn as_template(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut inner = String::new();
                let mut closed = false;
                for d in chars.by_ref() {
                    if d == '}' {
                        closed = true;
                        break;
                    }
                    inner.push(d);
                }
                if closed && !inner.contains('{') {
                    out.push_str("{}");
                } else {
                    out.push('{');
                    out.push_str(&inner);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_of(src: &str) -> Code {
        let mut code = Code::default();
        walk(src.parse().unwrap(), Path::new("x.rs"), &mut code);
        code
    }

    #[test]
    fn literals_are_read_with_their_escapes() {
        let code = code_of(
            r###"fn f() { let a = "Copying files\u{2026}"; let b = r#"Say "hi""#;
                 let c = 'x'; let d = '"'; let e = "Two \
                 lines"; }"###,
        );
        for want in ["Copying files…", "Say \"hi\"", "Two lines"] {
            assert!(code.literals.contains(want), "{want:?}");
        }
    }

    #[test]
    fn format_strings_count_with_any_placeholder() {
        let code = code_of(r#"fn f() { format!("{n} of {total:>3} fans {{x}}", n = 1); }"#);
        assert!(code.literals.contains("{} of {} fans {x}"));
    }

    #[test]
    fn doc_comments_and_test_modules_dont_count() {
        let code = code_of(
            "/// About VANTA\nfn f() {}\n#[cfg(test)]\nmod tests { fn t() { let _ = \"Hidden\"; } }\nfn g() { let _ = \"Shown\"; }",
        );
        assert!(!code.literals.contains("About VANTA"));
        assert!(!code.literals.contains("Hidden"));
        assert!(code.literals.contains("Shown"));
    }

    #[test]
    fn asked_strings_are_found() {
        let code = code_of(
            r#"fn f() { tr("About"); i18n::trf("{} on", &[&1]); ptr("x"); trn("{} days", 2, &[&2]); }"#,
        );
        let asked: Vec<&str> = code.asked.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(asked, ["About", "{} on", "{} days"]);
        assert_eq!(code.handed, 0);
        let code = code_of(
            r#"fn tr(name: &str) {} fn f() { arabic("About"); tr(name); tr(super::name(p)); }"#,
        );
        assert_eq!(code.asked[0].1, "About");
        assert_eq!((code.asked.len(), code.handed), (1, 2));
    }

    #[test]
    fn markdown_shows_its_headings_items_and_titles() {
        let texts = markdown_texts(
            "# Changelog\n\n### Performance\n* **gpu:** faster\n- **Big thing** — what it does\n",
        );
        for want in ["Changelog", "Performance", "Big thing", "**gpu:** faster"] {
            assert!(texts.iter().any(|t| t == want), "{want:?} in {texts:?}");
        }
    }

    #[test]
    fn messages_give_variables_and_templates() {
        let mut problems = Vec::new();
        let m = messages(
            "en.ftl",
            "a = Peak { $value } %\nb = { $n ->\n    [one] One file\n   *[other] { $n } files\n}\nc = Brace {\"{\"}\na = Again\n",
            &mut problems,
        );
        assert_eq!(m["a"].template.as_deref(), Some("Again"));
        assert_eq!(m["b"].vars, BTreeSet::from(["n".to_owned()]));
        // A choice by a number: its default form.
        assert_eq!(m["b"].template.as_deref(), Some("{} files"));
        assert_eq!(m["c"].template.as_deref(), Some("Brace {"));
        assert_eq!(problems, ["en.ftl:7: `a` is written twice"]);
    }

    #[test]
    fn forms_are_the_languages_own() {
        let mut problems = Vec::new();
        let ftl = "a = { $n ->\n    [one] One\n    [few] { $n } few\n   *[other] { $n } many\n}\nb = { $n ->\n   *[one] One\n    [other] { $n }\n}\n";
        messages("locales/en.ftl", ftl, &mut problems);
        assert_eq!(
            problems,
            [
                "locales/en.ftl:1: `a` has the form [few]",
                "locales/en.ftl:6: `b` must default to [other]",
                "locales/en.ftl:6: `b` must default to [other]",
            ]
        );
        problems.clear();
        messages("locales/ar.ftl", ftl, &mut problems);
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn a_broken_file_is_reported() {
        let mut problems = Vec::new();
        messages("t.ftl", "ok = Fine\nbroken = { $x\n", &mut problems);
        assert!(!problems.is_empty());
        assert!(
            problems.iter().all(|p| p.starts_with("t.ftl:2:")),
            "{problems:?}"
        );
    }

    /// A project in a temporary folder: `files` are (path, text).
    fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("xtask-i18n-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn a_tidy_project_passes() {
        let root = project(
            "tidy",
            &[
                (
                    "locales/en.ftl",
                    "about = About\ncount-fans = { $count } fans\nperf = Performance\n",
                ),
                (
                    "locales/ar.ftl",
                    "about = حول\ncount-fans = { $count } مراوح\nperf = الأداء\n",
                ),
                ("locales/retired/en.ftl", "dock = Dock\n"),
                ("locales/retired/ar.ftl", "dock = الشريط السفلي\n"),
                ("CHANGELOG.md", "### Performance\n"),
                (
                    "apps/a/src/main.rs",
                    "const NOTES: &str = include_str!(\"../../../CHANGELOG.md\");\n\
                     fn f(n: u32) { tr(\"About\"); format!(\"{n} fans\"); }",
                ),
            ],
        );
        let report = check(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        assert_eq!((report.keys, report.retired), (3, 1));
    }

    #[test]
    fn every_kind_of_problem_is_reported() {
        let root = project(
            "untidy",
            &[
                (
                    "locales/en.ftl",
                    "about = About\nfans = { $count } fans\nonly-en = Only\nidle = Idle\n",
                ),
                (
                    "locales/ar.ftl",
                    "about = حول\nfans = { $n } مراوح\nidle = خامل\n",
                ),
                ("locales/retired/en.ftl", "dock = Dock\n"),
                ("locales/retired/ar.ftl", "dock = الشريط السفلي\n"),
                (
                    "apps/a/src/main.rs",
                    "fn f() { tr(\"About\"); tr(\"Missing\"); trf(\"{} fans\", &[]); \
                     let _ = \"Only\"; let _ = \"Dock\"; }",
                ),
            ],
        );
        let report = check(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        let all = report.problems.join("\n");
        for want in [
            "ar.ftl: missing key `only-en`",
            "ar.ftl:2: `fans` has {\"n\"}, en.ftl has {\"count\"}",
            "no key has the text \"Missing\"",
            "en.ftl:4: `idle` is not used",
            "retired/en.ftl:1: `dock` is used again",
        ] {
            assert!(all.contains(want), "{want:?} not in:\n{all}");
        }
        assert_eq!(report.problems.len(), 5, "{all}");
    }
}
