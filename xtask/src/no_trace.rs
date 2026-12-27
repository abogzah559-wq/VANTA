//! `cargo xtask no-trace [--words <file>] [--range <revisions>]`: words that
//! must not be published.
//!
//! Looks for each word or phrase of a list (one per line, `#` starts a
//! comment; whole words, any case) in every file git tracks or would add
//! (as it is on disk; ignored files are left out), in what every file was
//! in every commit of the range (all of `HEAD` by default), in `HEAD` and
//! in what is staged, and in their paths; in the message, author and
//! committer of those commits, and in every tag. UTF-16 is read as text; of
//! a picture or a program the bytes are read, for words of
//! [`LONG`] letters or more. What stays unread is said at the end.
//! The list is not part of the repository: by default it is read from
//! `_dev/no-trace-words.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Shorter words come up in any picture's bytes by chance.
const LONG: usize = 4;

pub fn task_no_trace(args: &[String]) -> Result<(), String> {
    let root = crate::project_root();
    let mut words_file = root.join("_dev").join("no-trace-words.txt");
    let mut range = "HEAD".to_owned();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--words" => words_file = PathBuf::from(args.next().ok_or("--words needs a file")?),
            "--range" => range = args.next().ok_or("--range needs revisions")?.clone(),
            other => return Err(format!("no-trace: unknown argument `{other}`")),
        }
    }
    let list = std::fs::read_to_string(&words_file).map_err(|e| {
        format!(
            "{}: {e} (one word or phrase per line)",
            words_file.display()
        )
    })?;
    let words = words_in(&list);
    if words.is_empty() {
        return Err(format!("{}: no words in the list", words_file.display()));
    }

    let seen = look(&root, &words, &range)?;
    for u in &seen.unread {
        println!("  not looked at: {u}");
    }
    let what = format!(
        "{} files, {} versions of files and {} commits ({range})",
        seen.files, seen.versions, seen.commits
    );
    if seen.hits.is_empty() {
        println!("no-trace: {what}: nothing found.");
        return Ok(());
    }
    for h in &seen.hits {
        eprintln!("  {h}");
    }
    Err(format!("no-trace: {what}: {} hit(s)", seen.hits.len()))
}

/// What [`look`] went through.
#[derive(Default)]
struct Seen {
    /// Files on disk.
    files: usize,
    /// What files were in the commits, in `HEAD` and staged.
    versions: usize,
    commits: usize,
    /// Where a word is, a line each.
    hits: Vec<String>,
    /// What was not looked at, in words.
    unread: Vec<String>,
}

fn look(root: &Path, words: &[String], range: &str) -> Result<Seen, String> {
    let mut seen = Seen::default();
    files(root, words, &mut seen)?;
    versions(root, words, range, &mut seen)?;
    commits(root, words, range, &mut seen)?;
    tags(root, words, &mut seen)?;
    left_out(root, words, range, &mut seen)?;
    Ok(seen)
}

/// The files on disk that git tracks or would add.
fn files(root: &Path, words: &[String], seen: &mut Seen) -> Result<(), String> {
    let all = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    // A file in conflict is listed once for each side.
    let all: BTreeSet<&str> = all.split('\0').filter(|n| !n.is_empty()).collect();
    for name in all {
        for word in found(words, name) {
            seen.hits.push(format!("{name}: path has \"{word}\""));
        }
        let path = root.join(name);
        if path.is_dir() {
            // Another repository's folder.
            seen.unread.push(format!("the folder {name}"));
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            // Deleted on disk: what it was is read from git.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        seen.files += 1;
        for hit in hits_in(words, &bytes) {
            seen.hits.push(format!("{name}{hit}"));
        }
    }
    Ok(())
}

/// What every file was in the commits of `range`, in `HEAD` and staged: a
/// word taken out later is published with the history all the same.
fn versions(root: &Path, words: &[String], range: &str, seen: &mut Seen) -> Result<(), String> {
    /// A folder that is a commit of another repository.
    const SUBMODULE: &str = "160000";
    let mut all: BTreeMap<String, String> = BTreeMap::new();
    let mut paths: BTreeSet<String> = BTreeSet::new();
    let objects = git(root, &["rev-list", "--objects", range])?;
    // `<id> <path>`; a commit has no path.
    for (id, path) in objects.lines().filter_map(|l| l.split_once(' ')) {
        if !path.is_empty() {
            paths.insert(path.to_owned());
            all.insert(id.to_owned(), path.to_owned());
        }
    }
    // `<mode> blob <id><tab><path>`, `<mode> <id> <stage><tab><path>`.
    let head = git(root, &["ls-tree", "-r", "-z", "HEAD"])?;
    let staged = git(root, &["ls-files", "-s", "-z"])?;
    for (list, at) in [(&head, 2), (&staged, 1)] {
        for (what, path) in list.split('\0').filter_map(|l| l.split_once('\t')) {
            if what.starts_with(SUBMODULE) {
                continue;
            }
            if let Some(id) = what.split(' ').nth(at) {
                paths.insert(path.to_owned());
                all.entry(id.to_owned()).or_insert_with(|| path.to_owned());
            }
        }
    }
    for path in &paths {
        for word in found(words, path) {
            seen.hits
                .push(format!("{path}: a path in git has \"{word}\""));
        }
    }
    let mut objects = Objects::open(root)?;
    for (id, path) in &all {
        let Some(bytes) = objects.file(id)? else {
            continue; // a folder
        };
        seen.versions += 1;
        for hit in hits_in(words, &bytes) {
            // `git log --find-object=<id>` names its commits.
            seen.hits.push(format!("{path} (in git, {id}){hit}"));
        }
    }
    Ok(())
}

fn commits(root: &Path, words: &[String], range: &str, seen: &mut Seen) -> Result<(), String> {
    let log = git(
        root,
        &[
            "log",
            "--format=%h%x1f%an <%ae>%x1f%cn <%ce>%x1f%B%x1e",
            range,
        ],
    )?;
    for record in log.split('\x1e').map(str::trim).filter(|r| !r.is_empty()) {
        seen.commits += 1;
        let mut fields = record.split('\x1f');
        let hash = fields.next().unwrap_or("?");
        for (what, text) in ["author", "committer", "message"].iter().zip(fields) {
            for word in found(words, text) {
                seen.hits
                    .push(format!("commit {hash}: {what} has \"{word}\""));
            }
        }
    }
    Ok(())
}

fn tags(root: &Path, words: &[String], seen: &mut Seen) -> Result<(), String> {
    let tags = git(
        root,
        &[
            "for-each-ref",
            "refs/tags",
            "--format=%(refname:short)%1f%(taggername) %(taggeremail)%0a%(contents)%1e",
        ],
    )?;
    for record in tags.split('\x1e').map(str::trim).filter(|r| !r.is_empty()) {
        let (tag, text) = record.split_once('\x1f').unwrap_or((record, ""));
        for word in found(words, &format!("{tag}\n{text}")) {
            seen.hits.push(format!("tag {tag}: \"{word}\""));
        }
    }
    Ok(())
}

/// What the rest does not go through.
fn left_out(root: &Path, words: &[String], range: &str, seen: &mut Seen) -> Result<(), String> {
    let short: Vec<String> = words
        .iter()
        .filter(|w| !long(w))
        .map(|w| format!("\"{w}\""))
        .collect();
    if !short.is_empty() {
        seen.unread.push(format!(
            "{} in the bytes of pictures and programs (too short to tell from chance)",
            short.join(", ")
        ));
    }
    seen.unread
        .push("what is packed inside archives and pictures".to_owned());
    if git(root, &["rev-parse", "--is-shallow-repository"])?.trim() == "true" {
        seen.unread
            .push("the older commits, which this copy does not have".to_owned());
    }
    // An option for the range (`--all`) names its own branches.
    let tip = range.rsplit("..").next().filter(|t| !t.is_empty());
    let tip = tip.unwrap_or("HEAD");
    if !tip.starts_with('-') {
        let others = git(
            root,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                &format!("--no-merged={tip}"),
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ],
        )?;
        for name in others.lines() {
            seen.unread.push(format!("the commits only {name} has"));
        }
    }
    Ok(())
}

/// What git's objects hold, one after another.
struct Objects {
    git: Child,
    ask: ChildStdin,
    answers: BufReader<ChildStdout>,
}

impl Objects {
    fn open(root: &Path) -> Result<Self, String> {
        let mut git = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("git: {e}"))?;
        let (Some(ask), Some(answers)) = (git.stdin.take(), git.stdout.take()) else {
            return Err("git: no pipes".to_owned());
        };
        Ok(Self {
            git,
            ask,
            answers: BufReader::new(answers),
        })
    }

    /// The bytes of the file `id`; none for a folder.
    fn file(&mut self, id: &str) -> Result<Option<Vec<u8>>, String> {
        let failed = |e: std::io::Error| format!("git cat-file {id}: {e}");
        writeln!(self.ask, "{id}").map_err(failed)?;
        self.ask.flush().map_err(failed)?;
        let mut head = String::new();
        self.answers.read_line(&mut head).map_err(failed)?;
        // `<id> <type> <size>`, or `<id> missing`.
        let mut said = head.split_whitespace().skip(1);
        let kind = said.next().unwrap_or_default();
        let Some(size) = said.next().and_then(|s| s.parse::<usize>().ok()) else {
            return Err(format!("git cat-file: {}", head.trim()));
        };
        // A line's end follows it.
        let mut bytes = vec![0; size + 1];
        self.answers.read_exact(&mut bytes).map_err(failed)?;
        bytes.truncate(size);
        Ok((kind == "blob").then_some(bytes))
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        let _ = self.git.kill();
        let _ = self.git.wait();
    }
}

/// `git <args>` in `root`, its output as text.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The words of a list: one per line, trimmed, comments and blanks left out.
fn words_in(list: &str) -> Vec<String> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect()
}

fn long(word: &str) -> bool {
    word.chars().count() >= LONG
}

/// Where a file's `bytes` have one of `words`, to put after its name.
fn hits_in(words: &[String], bytes: &[u8]) -> Vec<String> {
    let (text, written) = text_of(bytes);
    let all = found(words, &text);
    if !written {
        return all
            .into_iter()
            .filter(|w| long(w))
            .map(|w| format!(": \"{w}\" in its bytes"))
            .collect();
    }
    if all.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        for word in found(words, line) {
            out.push(format!(":{}: \"{word}\"", n + 1));
        }
    }
    out
}

/// `bytes` as text, and whether they are one: UTF-8, or UTF-16 with its
/// mark. Of anything else (a picture, a program), the bytes read as both.
fn text_of(bytes: &[u8]) -> (String, bool) {
    let wide = |b: &[u8], one: fn([u8; 2]) -> u16| {
        let all: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| one(*c)).collect();
        String::from_utf16_lossy(&all)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => (wide(rest, u16::from_le_bytes), true),
        [0xFE, 0xFF, rest @ ..] => (wide(rest, u16::from_be_bytes), true),
        _ if !bytes.contains(&0) => (String::from_utf8_lossy(bytes).into_owned(), true),
        _ => {
            let mut all = String::from_utf8_lossy(bytes).into_owned();
            // A text in it may start at an even byte or at an odd one.
            for from in 0..2 {
                all.push('\n');
                all.push_str(&wide(&bytes[from..], u16::from_le_bytes));
            }
            (all, false)
        }
    }
}

/// The words of `words` (lower case) that `text` has as whole words.
fn found<'w>(words: &'w [String], text: &str) -> Vec<&'w str> {
    let text = text.to_lowercase();
    words
        .iter()
        .filter(|w| has_word(&text, w))
        .map(String::as_str)
        .collect()
}

/// True when `word` is in `text` with no letter or digit touching it.
fn has_word(text: &str, word: &str) -> bool {
    let joined = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut from = 0;
    while let Some(at) = text[from..].find(word) {
        let start = from + at;
        let end = start + word.len();
        if !joined(text[..start].chars().next_back()) && !joined(text[end..].chars().next()) {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_words_count() {
        assert!(has_word("a big apple.", "big"));
        assert!(has_word("big", "big"));
        assert!(has_word("x-big-y", "big"));
        assert!(!has_word("bigger", "big"));
        assert!(!has_word("ambig", "big"));
        assert!(!has_word("big_name", "big"));
        assert!(has_word("made by: big name", "big name"));
    }

    #[test]
    fn any_case_and_any_line_of_the_list() {
        let words = words_in("# a comment\n\nBig\n  Two Words  \n");
        assert_eq!(words, ["big", "two words"]);
        assert_eq!(
            found(&words, "A BIG thing, two WORDS."),
            ["big", "two words"]
        );
        assert!(found(&words, "nothing here").is_empty());
    }

    #[test]
    fn a_utf_16_text_and_a_pictures_bytes_are_read() {
        let words = words_in("mark\nab");
        let wide = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let text = wide("\u{feff}one\r\nthe mark, ab");
        assert_eq!(hits_in(&words, &text), [":2: \"mark\"", ":2: \"ab\""]);
        // In a picture, whole words of some length only.
        let mut picture = b"\x89PNG\0Author\0ab\0Mark\0".to_vec();
        assert_eq!(hits_in(&words, &picture), [": \"mark\" in its bytes"]);
        picture = b"\0\x01\x02".to_vec();
        picture.extend(wide("\0Mark\0"));
        assert_eq!(hits_in(&words, &picture), [": \"mark\" in its bytes"]);
        assert!(hits_in(&words, b"\0marked\0").is_empty());
    }

    /// A repository of the test's own.
    struct Repo(PathBuf);

    impl Repo {
        fn new() -> Repo {
            let dir = std::env::temp_dir().join(format!("xtask-trace-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo(dir);
            repo.git(&["init", "-q"]);
            assert!(repo.0.join(".git").is_dir());
            repo
        }

        fn git(&self, args: &[&str]) {
            let out = Command::new("git")
                .args(["-c", "user.name=Tester", "-c", "user.email=t@example.com"])
                .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
                .args(["-c", "core.autocrlf=false", "-c", "core.hooksPath=none"])
                .args(args)
                .current_dir(&self.0)
                // Never the repository these tests are run from.
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "--all"]);
            self.git(&["commit", "-q", "-m", message]);
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A word taken out in a later commit is in the history still; one that
    /// is committed and changed on disk only is in what is pushed.
    #[test]
    fn a_word_is_found_wherever_git_would_publish_it() {
        if std::env::var_os("GIT_DIR").is_some() {
            return; // run by a hook: git would read the hook's repository
        }
        let repo = Repo::new();
        repo.write("a.txt", "one\nthe oldword\n");
        repo.commit("first");
        repo.write("a.txt", "one\n");
        repo.write("b.txt", "the newword\n");
        repo.commit("second");
        repo.write("b.txt", "nothing\n");
        repo.git(&["tag", "-a", "v1", "-m", "a tag"]);
        repo.git(&["branch", "other"]);

        let words = words_in("oldword\nnewword");
        let seen = look(&repo.0, &words, "HEAD").unwrap();
        assert_eq!((seen.files, seen.commits), (2, 2));
        assert_eq!(seen.hits.len(), 2, "{:?}", seen.hits);
        for (file, said) in [
            ("a.txt (in git", ":2: \"oldword\""),
            ("b.txt (in git", "newword"),
        ] {
            let there = |h: &String| h.starts_with(file) && h.contains(said);
            assert!(seen.hits.iter().any(there), "{file}: {:?}", seen.hits);
        }
        assert!(!seen.unread.iter().any(|u| u.contains("other")), "all read");

        // Only the last commit asked for: the first is a range not read,
        // the tag's maker is read.
        let seen = look(&repo.0, &words_in("oldword\ntester"), "HEAD^..HEAD").unwrap();
        assert!(!seen.hits.iter().any(|h| h.contains("oldword")));
        assert!(seen.hits.iter().any(|h| h.starts_with("tag v1")));

        // A branch of its own is named, not passed over.
        repo.git(&["checkout", "-q", "other"]);
        repo.commit("third");
        let seen = look(&repo.0, &words, "HEAD^").unwrap();
        assert!(seen.unread.iter().any(|u| u.contains("only other has")));
    }
}
