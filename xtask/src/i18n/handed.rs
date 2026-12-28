//! Texts handed on: a page's helper shows the text it is given
//! (`fn choice(says: &str) { … tr(says) … }`), so the text its caller writes
//! needs a key like one written in `tr("…")` itself.
//!
//! A function hands a parameter on when it passes it, as it is, to `tr` and
//! its like or to a function that does. A call is taken for the function of
//! that name in the same file, else for the only one of that name there is;
//! of the texts, only a literal written as the argument is known.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};

/// What looks a text up.
const LOOKS_UP: [&str; 4] = ["tr", "trf", "trn", "arabic"];

#[derive(Default)]
pub struct Handed {
    functions: Vec<Function>,
    calls: Vec<Call>,
}

struct Function {
    file: PathBuf,
    name: String,
    /// The names of what it takes, but `self`; empty for a pattern.
    takes: Vec<String>,
}

struct Call {
    file: PathBuf,
    /// The function it is written in.
    within: Option<usize>,
    to: String,
    given: Vec<Given>,
}

enum Given {
    Text(String),
    Name(String),
    Other,
}

impl Handed {
    /// Takes note of the functions and calls of one file.
    pub fn read(&mut self, tokens: TokenStream, file: &Path) {
        self.walk(tokens, file, None);
    }

    /// The texts written for a parameter that is looked up, each with its
    /// file. A text without a letter reads the same in every language.
    pub fn texts(&self) -> Vec<(PathBuf, String)> {
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, f) in self.functions.iter().enumerate() {
            by_name.entry(&f.name).or_default().push(i);
        }
        let called = |c: &Call| {
            let all = by_name.get(c.to.as_str())?;
            let here = all.iter().find(|i| self.functions[**i].file == c.file);
            here.or(all.first().filter(|_| all.len() == 1)).copied()
        };
        let mut looked_up: HashSet<(usize, usize)> = HashSet::new();
        let shown = |c: &Call, at: usize, looked_up: &HashSet<(usize, usize)>| {
            if LOOKS_UP.contains(&c.to.as_str()) {
                return at == 0;
            }
            called(c).is_some_and(|f| looked_up.contains(&(f, at)))
        };
        loop {
            let mut more = Vec::new();
            for c in &self.calls {
                let Some(within) = c.within else { continue };
                for (at, given) in c.given.iter().enumerate() {
                    let Given::Name(name) = given else { continue };
                    let takes = &self.functions[within].takes;
                    if let Some(param) = takes.iter().position(|t| t == name) {
                        if shown(c, at, &looked_up) {
                            more.push((within, param));
                        }
                    }
                }
            }
            let before = looked_up.len();
            looked_up.extend(more);
            if looked_up.len() == before {
                break;
            }
        }
        let mut texts = Vec::new();
        for c in &self.calls {
            // `tr("…")` itself is known already.
            if LOOKS_UP.contains(&c.to.as_str()) {
                continue;
            }
            for (at, given) in c.given.iter().enumerate() {
                if let Given::Text(text) = given {
                    if text.chars().any(char::is_alphabetic) && shown(c, at, &looked_up) {
                        texts.push((c.file.clone(), text.clone()));
                    }
                }
            }
        }
        texts
    }

    fn walk(&mut self, tokens: TokenStream, file: &Path, within: Option<usize>) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut test_next = false;
        let mut i = 0;
        while i < tokens.len() {
            match &tokens[i] {
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    if let Some(TokenTree::Group(g)) = tokens.get(i + 1) {
                        test_next |= g.stream().to_string().replace(' ', "") == "cfg(test)";
                        i += 2;
                        continue;
                    }
                }
                TokenTree::Ident(id) if test_next && id == "mod" => {
                    i += 3;
                    test_next = false;
                    continue;
                }
                TokenTree::Ident(id) if id == "fn" => {
                    if let Some((function, body, next)) = function(&tokens, i, file) {
                        self.functions.push(function);
                        let this = self.functions.len() - 1;
                        self.walk(body.stream(), file, Some(this));
                        i = next;
                        test_next = false;
                        continue;
                    }
                }
                TokenTree::Ident(id) => {
                    if let Some(TokenTree::Group(g)) = tokens.get(i + 1) {
                        if g.delimiter() == Delimiter::Parenthesis {
                            self.calls.push(Call {
                                file: file.to_path_buf(),
                                within,
                                to: id.to_string(),
                                given: parts(g).iter().map(|p| given(p)).collect(),
                            });
                        }
                    }
                }
                TokenTree::Group(g) => self.walk(g.stream(), file, within),
                _ => {}
            }
            if !matches!(&tokens[i], TokenTree::Punct(_)) {
                test_next = false;
            }
            i += 1;
        }
    }
}

/// The function whose `fn` is at `at`, its body, and where what follows it
/// starts; `None` for one without a body, or a type (`fn(u32)`).
fn function<'t>(
    tokens: &'t [TokenTree],
    at: usize,
    file: &Path,
) -> Option<(Function, &'t Group, usize)> {
    let TokenTree::Ident(name) = tokens.get(at + 1)? else {
        return None;
    };
    // Past its generics, which may hold parentheses of their own.
    let mut deep = 0;
    let mut i = at + 2;
    let takes = loop {
        match tokens.get(i)? {
            TokenTree::Punct(p) if p.as_char() == '<' => deep += 1,
            TokenTree::Punct(p) if p.as_char() == '>' && !after_dash(tokens, i) => deep -= 1,
            TokenTree::Group(g) if deep == 0 && g.delimiter() == Delimiter::Parenthesis => {
                break parts(g);
            }
            _ => {}
        }
        i += 1;
    };
    let body = loop {
        i += 1;
        match tokens.get(i)? {
            TokenTree::Punct(p) if p.as_char() == ';' => return None,
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => break g,
            _ => {}
        }
    };
    let takes = takes
        .iter()
        .filter(|p| {
            !p.iter()
                .any(|t| matches!(t, TokenTree::Ident(i) if i == "self"))
        })
        .map(|p| {
            let mut names = p
                .iter()
                .skip_while(|t| matches!(t, TokenTree::Ident(i) if i == "mut"));
            match (names.next(), names.next()) {
                (Some(TokenTree::Ident(name)), Some(TokenTree::Punct(c))) if c.as_char() == ':' => {
                    name.to_string()
                }
                _ => String::new(),
            }
        })
        .collect();
    let function = Function {
        file: file.to_path_buf(),
        name: name.to_string(),
        takes,
    };
    Some((function, body, i + 1))
}

/// Whether the `>` at `i` ends an arrow.
fn after_dash(tokens: &[TokenTree], i: usize) -> bool {
    i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '-')
}

/// What stands between the commas of `( … )`: a closure's own (`|a, b|`)
/// and a type's (`HashMap<u32, u32>`) part nothing.
fn parts(group: &Group) -> Vec<Vec<TokenTree>> {
    let tokens: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut out = Vec::new();
    let mut part: Vec<TokenTree> = Vec::new();
    let mut deep = 0;
    let mut closure = false;
    for (i, token) in tokens.iter().enumerate() {
        if let TokenTree::Punct(p) = token {
            let starts = part
                .iter()
                .all(|t| matches!(t, TokenTree::Ident(i) if i == "move"));
            // In a type only: `:` or `::` came right before the name.
            let typed = i > 1 && matches!(&tokens[i - 1], TokenTree::Ident(_));
            match p.as_char() {
                '|' if closure => closure = false,
                '|' if starts => closure = true,
                '<' if typed && is_type(&part) => deep += 1,
                '>' if deep > 0 && !after_dash(&tokens, i) => deep -= 1,
                ',' if !closure && deep == 0 => {
                    out.push(std::mem::take(&mut part));
                    continue;
                }
                _ => {}
            }
        }
        part.push(token.clone());
    }
    if !part.is_empty() {
        out.push(part);
    }
    out
}

/// Whether `part` so far is a parameter with its type begun (`name: Type`).
fn is_type(part: &[TokenTree]) -> bool {
    part.iter()
        .any(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ':'))
}

fn given(part: &[TokenTree]) -> Given {
    match part {
        [TokenTree::Literal(l)] => super::string_value(l).map_or(Given::Other, Given::Text),
        [TokenTree::Ident(name)] => Given::Name(name.to_string()),
        _ => Given::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(files: &[(&str, &str)]) -> Vec<String> {
        let mut handed = Handed::default();
        for (name, text) in files {
            handed.read(text.parse().unwrap(), Path::new(name));
        }
        handed.texts().into_iter().map(|(_, t)| t).collect()
    }

    /// The welcome page's line of 0.2.0: English in the Arabic window.
    #[test]
    fn a_text_given_to_a_helper_that_looks_it_up_is_known() {
        let page = r#"
            fn page(b: &mut B) { choice(b, "Mode", "Says so", 3); choice(b, "Accent", name, 4); }
            fn choice(b: &mut B, name: &str, says: &str, at: u32) { let l = label(tr(says)); b.put(name, at); }
        "#;
        assert_eq!(texts(&[("a.rs", page)]), ["Says so"]);
    }

    #[test]
    fn it_is_followed_from_helper_to_helper_and_file_to_file() {
        let a = r#"fn page(&self) { self.row(|a, b| a + b, "Shown", "not shown"); other("Said") }"#;
        let b = r#"
            impl X { fn row<F: Fn(u32) -> u32>(&self, f: F, title: &str, id: &str) { head(title); } }
            fn head(mut title: &str) { trf(title, &[]); }
            fn other(map: HashMap<u32, u32>, says: &str) { tr(says); }
        "#;
        assert_eq!(texts(&[("a.rs", a), ("b.rs", b)]), ["Shown"]);
    }

    /// Two functions of one name: only the file's own is meant.
    #[test]
    fn a_name_two_files_have_is_the_file_s_own() {
        let looks = r#"fn row(says: &str) { tr(says); } fn page() { row("Here"); }"#;
        let keeps = r#"fn row(id: &str) { keep(id); } fn page() { row("there"); }"#;
        let third = r#"fn page() { row("Which"); }"#;
        let all = [("a.rs", looks), ("b.rs", keeps), ("c.rs", third)];
        assert_eq!(texts(&all), ["Here"]);
    }

    #[test]
    fn tests_and_signs_are_no_texts() {
        let page = r#"
            fn row(says: &str) { tr(says); }
            fn page() { row("—"); row("12 %"); }
            #[cfg(test)]
            mod tests { fn t() { row("In a test"); } }
        "#;
        assert_eq!(texts(&[("a.rs", page)]), Vec::<String>::new());
    }
}
