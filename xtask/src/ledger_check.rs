//! `cargo xtask ledger-check`: no code changes Windows' registry outside
//! the change ledger (`01` §7, `vanta-core::ledger`).
//!
//! VANTA's code (`SOURCES`, tests included) is read as Rust tokens, so
//! comments and text do not count. A write is a Win32 call that writes or
//! deletes a registry value or key (`WIN32`), a `winreg` method that does
//! (`set_value` with two arguments, `delete_value`... `METHODS`), `reg.exe`
//! asked to change something, and a service's start type changed
//! (`ChangeServiceConfigW`, `sc.exe config`), which Windows keeps in the
//! registry. Only the ledger and the files in `ALLOWED`, each with its
//! reason, may hold one; a file in `ALLOWED` that holds none is an error
//! too, so the list only shrinks.

use std::path::Path;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// VANTA's own code.
const SOURCES: [&str; 3] = ["apps", "crates", "shell-engine"];

/// Where Windows is changed: the ledger.
const LEDGER: &str = "crates/vanta-core/src/ledger/";

/// The files that may write outside the ledger, and why.
const ALLOWED: &[(&str, &str)] = &[
    (
        "apps/vanta-setup/src/keys.rs",
        "VANTA's own install and uninstall entries, and what goes at the next sign-in",
    ),
    (
        "apps/vanta-setup/src/person.rs",
        "what 0.1.0 left in the user's part of Windows, taken away for good",
    ),
    ("apps/vanta-setup/src/services.rs", "VANTA's own service"),
    (
        "apps/vanta/src/microphone/keys.rs",
        "empty keys for the microphone's values, which the ledger writes",
    ),
    (
        "apps/vanta/src/shell_mods.rs",
        r"VANTA's own key, HKCU\Software\VANTA\Shell",
    ),
    (
        "apps/vanta/tests/home.rs",
        "a test's own key, removed whole after it",
    ),
    (
        "crates/vanta-apo/src/tests.rs",
        "a test's own key, removed whole after it",
    ),
    (
        "crates/vanta-core/src/autostart.rs",
        "VANTA's own start with Windows",
    ),
    (
        "crates/vanta-shell/src/tray/fixture.rs",
        "a test's own notification icon and its key, removed after it",
    ),
    (
        "crates/vanta-shell/src/watch.rs",
        "a test's own volatile key, removed after it",
    ),
    (
        "shell-engine/src/host.rs",
        r"VANTA's own key, HKCU\Software\VANTA\Shell",
    ),
    (
        "shell-engine/src/util.rs",
        r"VANTA's own key, HKCU\Software\VANTA\Shell",
    ),
];

/// Win32 calls that write the registry or a service's configuration.
const WIN32: &[&str] = &[
    "RegSetValueExW",
    "RegSetValueExA",
    "RegSetValueW",
    "RegSetKeyValueW",
    "RegCreateKeyW",
    "RegCreateKeyExW",
    "RegDeleteValueW",
    "RegDeleteKeyW",
    "RegDeleteKeyExW",
    "RegDeleteKeyValueW",
    "RegDeleteTreeW",
    "RegCopyTreeW",
    "RegRenameKey",
    "RegRestoreKeyW",
    "RegReplaceKeyW",
    "ChangeServiceConfigW",
    "ChangeServiceConfig2W",
];

/// `winreg` methods that write, and how many arguments make one a write
/// (`set_value(name, value)`; a widget's `set_value(x)` is not).
const METHODS: &[(&str, usize)] = &[
    ("set_value", 2),
    ("set_raw_value", 2),
    ("delete_value", 1),
    ("delete_subkey", 1),
    ("delete_subkey_all", 1),
    ("delete_subkey_with_flags", 2),
    ("create_subkey", 1),
    ("create_subkey_with_flags", 2),
    ("create_subkey_transacted", 2),
];

/// Programs asked to change the registry: the program and its verbs.
const PROGRAMS: &[(&[&str], &[&str])] = &[
    (
        &["reg", "reg.exe"],
        &["add", "delete", "import", "copy", "restore", "load"],
    ),
    (&["sc", "sc.exe"], &["config"]),
];

pub fn task_ledger_check() -> Result<(), String> {
    let root = crate::project_root();
    let mut found: Vec<(String, usize, String)> = Vec::new();
    let mut files = 0;
    for dir in SOURCES {
        walk(&root, &root.join(dir), &mut files, &mut found)?;
    }
    let mut problems = Vec::new();
    for (file, line, what) in &found {
        if !file.starts_with(LEDGER) && !ALLOWED.iter().any(|(f, _)| f == file) {
            problems.push(format!("{file}:{line}: {what} outside the ledger"));
        }
    }
    for (file, why) in ALLOWED {
        if !found.iter().any(|(f, _, _)| f == file) {
            problems.push(format!(
                "{file}: allowed ({why}) but writes nothing: take it off the list"
            ));
        }
    }
    let ledger = found.iter().filter(|(f, ..)| f.starts_with(LEDGER)).count();
    for p in &problems {
        eprintln!("  {p}");
    }
    if problems.is_empty() {
        println!(
            "{files} source file(s): {ledger} write(s) in the ledger, {} in {} allowed file(s).",
            found.len() - ledger,
            ALLOWED.len()
        );
        Ok(())
    } else {
        Err(format!("ledger-check: {} problem(s)", problems.len()))
    }
}

fn walk(
    root: &Path,
    dir: &Path,
    files: &mut usize,
    found: &mut Vec<(String, usize, String)>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" {
                walk(root, &path, files, found)?;
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            *files += 1;
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let tokens: TokenStream = text
                .parse()
                .map_err(|e| format!("{}: {e:?}", path.display()))?;
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            for (line, what) in writes(tokens) {
                found.push((rel.clone(), line, what));
            }
        }
    }
    Ok(())
}

/// The writes in `tokens`: line and what.
pub fn writes(tokens: TokenStream) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let list: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, t) in list.iter().enumerate() {
        match t {
            TokenTree::Group(g) => out.extend(writes(g.stream())),
            TokenTree::Ident(id) => {
                let name = id.to_string();
                let line = id.span().start().line;
                if WIN32.contains(&name.as_str()) {
                    out.push((line, name));
                    continue;
                }
                let after_dot =
                    i > 0 && matches!(&list[i - 1], TokenTree::Punct(p) if p.as_char() == '.');
                let Some((_, least)) = METHODS.iter().find(|(m, _)| *m == name) else {
                    continue;
                };
                // `RegKey::set_value(&key, …)`: the key is an argument too.
                let on_type = i > 2
                    && matches!(&list[i - 1], TokenTree::Punct(p) if p.as_char() == ':')
                    && matches!(&list[i - 3], TokenTree::Ident(t) if t == "RegKey");
                let least = least + usize::from(on_type);
                if !after_dot && !on_type {
                    continue;
                }
                if let Some(TokenTree::Group(args)) = list.get(after_generics(&list, i + 1)) {
                    if args.delimiter() == Delimiter::Parenthesis
                        && arguments(args.stream()) >= least
                    {
                        let how = if on_type { "RegKey::" } else { "." };
                        out.push((line, format!("{how}{name}(…)")));
                    }
                }
            }
            TokenTree::Literal(lit) => {
                let Some(program) = text(lit) else {
                    continue;
                };
                // "reg", "add": the next literal after a comma.
                let verb = match (list.get(i + 1), list.get(i + 2)) {
                    (Some(TokenTree::Punct(p)), Some(TokenTree::Literal(v)))
                        if p.as_char() == ',' =>
                    {
                        text(v)
                    }
                    _ => None,
                };
                let Some(verb) = verb else {
                    continue;
                };
                if let Some(what) = asked(&program, &verb) {
                    out.push((lit.span().start().line, what));
                }
            }
            TokenTree::Punct(_) => {}
        }
        // `Command::new("reg")` alone in its parentheses: its verb is in
        // what is called on it (`.args(["add", …])`).
        if let Some((line, program)) = alone(t) {
            let rest = list[i + 1..]
                .iter()
                .take_while(|t| !matches!(t, TokenTree::Punct(p) if p.as_char() == ';'));
            let mut words = Vec::new();
            rest.for_each(|t| literals(t, &mut words));
            if let Some(what) = words.iter().find_map(|verb| asked(&program, verb)) {
                out.push((line, what));
            }
        }
    }
    out
}

/// `program` asked to do `verb`, when that changes the registry.
fn asked(program: &str, verb: &str) -> Option<String> {
    let program = program.to_lowercase();
    let verb = verb.to_lowercase();
    PROGRAMS
        .iter()
        .any(|(p, v)| p.contains(&program.as_str()) && v.contains(&verb.as_str()))
        .then(|| format!("{program} {verb}"))
}

/// The text of a string that is all a pair of parentheses holds, and its
/// line.
fn alone(t: &TokenTree) -> Option<(usize, String)> {
    let TokenTree::Group(g) = t else {
        return None;
    };
    let mut inside = g.stream().into_iter();
    match (g.delimiter(), inside.next(), inside.next()) {
        (Delimiter::Parenthesis, Some(TokenTree::Literal(l)), None) => {
            Some((l.span().start().line, text(&l)?))
        }
        _ => None,
    }
}

/// Every string in `t`, in order.
fn literals(t: &TokenTree, out: &mut Vec<String>) {
    match t {
        TokenTree::Group(g) => g.stream().into_iter().for_each(|t| literals(&t, out)),
        TokenTree::Literal(l) => out.extend(text(l)),
        _ => {}
    }
}

/// Where a call's arguments are, from `at`: past `::<…>` if there is one.
fn after_generics(list: &[TokenTree], at: usize) -> usize {
    let is =
        |i: usize, c: char| matches!(list.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
    if !(is(at, ':') && is(at + 1, ':') && is(at + 2, '<')) {
        return at;
    }
    let mut deep = 0i32;
    for i in at + 2..list.len() {
        // A `->` in it closes nothing.
        if is(i, '<') {
            deep += 1;
        } else if is(i, '>') && !is(i - 1, '-') {
            deep -= 1;
        }
        if deep == 0 {
            return i + 1;
        }
    }
    at
}

/// How many arguments a call's parentheses hold.
fn arguments(stream: TokenStream) -> usize {
    let mut count = 0;
    let mut open = false;
    let mut angle = 0i32;
    for t in stream {
        match &t {
            TokenTree::Punct(p) if p.as_char() == '<' => angle += 1,
            TokenTree::Punct(p) if p.as_char() == '>' => angle -= 1,
            TokenTree::Punct(p) if p.as_char() == ',' && angle <= 0 => {
                if open {
                    count += 1;
                }
                open = false;
                continue;
            }
            _ => {}
        }
        open = true;
    }
    count + usize::from(open)
}

/// The text of a string literal, plain or raw.
fn text(lit: &proc_macro2::Literal) -> Option<String> {
    let s = lit.to_string();
    let s = s
        .strip_prefix('r')
        .map_or(s.as_str(), |raw| raw.trim_matches('#'));
    s.strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(code: &str) -> Vec<String> {
        writes(code.parse().unwrap())
            .into_iter()
            .map(|(_, w)| w)
            .collect()
    }

    #[test]
    fn writes_are_found_and_the_rest_is_not() {
        assert_eq!(
            found("unsafe { RegSetValueExW(k, n, None, REG_DWORD, Some(&b)) }"),
            ["RegSetValueExW"]
        );
        assert_eq!(found("key.set_value(\"x\", &1u32)?;"), [".set_value(…)"]);
        assert_eq!(
            found("hk.delete_subkey_all(path).ok();"),
            [".delete_subkey_all(…)"]
        );
        assert_eq!(found("run(&[\"reg.exe\", \"ADD\", k])"), ["reg.exe add"]);
        assert_eq!(
            found("run(&[\"sc.exe\", \"config\", n, \"start=\", s])"),
            ["sc.exe config"]
        );
        assert_eq!(
            found("fn f() { if x { k.set_raw_value(\"S\", &v); } }"),
            [".set_raw_value(…)"]
        );
        // The same said in other ways.
        assert_eq!(
            found("key.set_value::<u32, _>(\"x\", &1);"),
            [".set_value(…)"]
        );
        assert_eq!(
            found("RegKey::set_value(&key, \"x\", &1u32)?;"),
            ["RegKey::set_value(…)"]
        );
        assert_eq!(found("run(&[r\"reg.exe\", r#\"add\"#])"), ["reg.exe add"]);
        assert_eq!(
            found("Command::new(\"reg\").args([\"delete\", k]).status();"),
            ["reg delete"]
        );
        assert_eq!(
            found("Command::new(\"sc.exe\").arg(\"config\").arg(n)"),
            ["sc.exe config"]
        );
        assert!(found("Command::new(\"reg\").arg(\"query\"); f(\"add\")").is_empty());
        assert!(found("RegKey::get_value::<u32, _>(&key, \"x\")").is_empty());
        // A widget's value, a read, a comment, text and a query are not.
        assert!(found("slider.set_value(0.5); key.get_value::<u32, _>(\"x\")").is_empty());
        assert!(found("// RegSetValueExW\n/// key.set_value(a, b)\nfn f() {}").is_empty());
        assert!(
            found("let s = \"RegDeleteValueW reg add\"; run(&[\"sc.exe\", \"query\"]);").is_empty()
        );
        assert!(found("set_value(a, b)").is_empty(), "not a method");
        assert_eq!(
            arguments("a, Vec::<u8, u16>::new(), c,".parse().unwrap()),
            3
        );
    }
}
