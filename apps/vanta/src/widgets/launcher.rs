//! The search box: finds an app by its name and opens it.
//!
//! The apps are the Start menu's: its shortcuts (for everyone and for this
//! user) and the Store's apps. The list is read once when the panel is
//! first opened, on a thread of its own, and again only when asked after
//! ten minutes; typing searches the list in memory and asks Windows
//! nothing.

use crate::lock_ext::LockSafe;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Something the search can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// A shortcut's path, or `shell:AppsFolder\…` for a Store app.
    pub target: String,
}

impl App {
    /// The file whose icon is shown, when it is a file.
    pub fn file(&self) -> Option<&str> {
        (!self.target.starts_with("shell:")).then_some(self.target.as_str())
    }
}

/// How well a name answers what was typed: lower is better; `None` when it
/// doesn't. The start of the name beats the start of a later word, which
/// beats the middle of one; a shorter name beats a longer.
pub fn score(name: &str, typed: &str) -> Option<u32> {
    let name = name.to_lowercase();
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return None;
    }
    let at = name.find(&typed)?;
    let rank = if at == 0 {
        0
    } else if name[..at].ends_with([' ', '-', '_', '.', '(']) {
        1
    } else {
        2
    };
    Some(rank * 1000 + (name.chars().count() as u32).min(999))
}

/// The apps that answer `typed`, best first, at most `most`.
pub fn search<'a>(apps: &'a [App], typed: &str, most: usize) -> Vec<&'a App> {
    let mut found: Vec<(u32, &App)> = apps
        .iter()
        .filter_map(|a| score(&a.name, typed).map(|s| (s, a)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found.into_iter().take(most).map(|(_, a)| a).collect()
}

/// Shortcuts that are in the Start menu but are no app to open: removers,
/// read-mes, links to web pages.
pub fn is_noise(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "uninstall",
        "readme",
        "read me",
        "license",
        "website",
        "help",
        "release notes",
        "documentation",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// The apps named by the shortcut files under `folders`, each name once.
pub fn from_folders(folders: &[PathBuf]) -> Vec<App> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<App>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, out);
                }
                continue;
            }
            let is_link = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_link && !is_noise(name) && out.len() < 2000 {
                out.push(App {
                    name: name.to_owned(),
                    target: path.display().to_string(),
                });
            }
        }
    }
    let mut out = Vec::new();
    for folder in folders {
        walk(folder, 0, &mut out);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

pub(crate) fn start_menus() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(r"Microsoft\Windows\Start Menu\Programs"))
        .collect()
}

struct Kept {
    apps: Option<std::sync::Arc<Vec<App>>>,
    read_at: Option<Instant>,
    reading: bool,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    apps: None,
    read_at: None,
    reading: false,
});

const FRESH_FOR: Duration = Duration::from_secs(600);

/// The apps as last read. Reads them (again) on a thread when they were
/// never read or are stale; `then` is called when that is done.
pub fn apps(then: impl FnOnce() + Send + 'static) -> std::sync::Arc<Vec<App>> {
    let mut kept = KEPT.lock_safe();
    let stale = kept.read_at.is_none_or(|at| at.elapsed() > FRESH_FOR);
    if stale && !kept.reading {
        kept.reading = true;
        let started = std::thread::Builder::new()
            .name("apps-list".into())
            .spawn(move || {
                let mut list = from_folders(&start_menus());
                let have: std::collections::HashSet<String> =
                    list.iter().map(|a| a.name.to_lowercase()).collect();
                for app in crate::store_apps::list() {
                    if !have.contains(&app.name.to_lowercase()) && !app.name.trim().is_empty() {
                        list.push(App {
                            name: app.name,
                            target: format!(r"shell:AppsFolder\{}", app.id),
                        });
                    }
                }
                let mut kept = KEPT.lock_safe();
                kept.apps = Some(std::sync::Arc::new(list));
                kept.read_at = Some(Instant::now());
                kept.reading = false;
                drop(kept);
                then();
            });
        if started.is_err() {
            kept.reading = false;
        }
    }
    kept.apps.clone().unwrap_or_default()
}

/// Forgets the list (the panel was turned off).
pub fn forget() {
    let mut kept = KEPT.lock_safe();
    kept.apps = None;
    kept.read_at = None;
}

/// Opens an app found by the search. Explorer opens it, as a click in the
/// Start menu would: a shortcut by its path, a Store app by its name in the
/// apps folder.
pub fn open(app: &App) -> bool {
    // Only what the list itself holds is ever opened.
    let ours = app.target.starts_with(r"shell:AppsFolder\")
        || Path::new(&app.target)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
    ours && std::process::Command::new("explorer.exe")
        .arg(&app.target)
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App {
        App {
            name: name.into(),
            target: format!(r"C:\x\{name}.lnk"),
        }
    }

    #[test]
    fn the_best_answer_comes_first() {
        let apps: Vec<App> = [
            "Visual Studio Code",
            "Code Compare",
            "Barcode Reader",
            "Notepad",
            "Codex",
        ]
        .map(app)
        .into();
        let names: Vec<&str> = search(&apps, " cod", 10)
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        // Starts with it (shorter first), then a later word, then inside one.
        assert_eq!(
            names,
            [
                "Codex",
                "Code Compare",
                "Visual Studio Code",
                "Barcode Reader"
            ]
        );
        assert_eq!(search(&apps, "cod", 2).len(), 2);
        assert!(search(&apps, "", 10).is_empty());
        assert!(search(&apps, "zzz", 10).is_empty());
        // Arabic names are found as they are.
        let ar = [app("الآلة الحاسبة")];
        assert_eq!(search(&ar, "الحاسبة", 5).len(), 1);
    }

    #[test]
    fn removers_and_read_mes_are_not_apps() {
        assert!(is_noise("Uninstall Foo"));
        assert!(is_noise("Foo README"));
        assert!(!is_noise("Notepad"));
    }

    #[test]
    fn shortcuts_are_read_from_folders_each_name_once() {
        let dir = std::env::temp_dir().join(format!("vanta-launcher-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a").join("Sub")).unwrap();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        for f in [
            r"a\Paint.lnk",
            r"a\Sub\Notes.LNK",
            r"a\Sub\Uninstall Notes.lnk",
            r"a\note.txt",
            r"b\paint.lnk",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let apps = from_folders(&[dir.join("a"), dir.join("b"), dir.join("missing")]);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Notes", "Paint"]);
        assert!(apps[0].file().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_what_the_list_holds_is_opened() {
        // A program's path, a command, a web address: never run from here.
        for target in [
            r"C:\Windows\System32\cmd.exe",
            "cmd /c calc",
            "https://example.com",
            "",
        ] {
            assert!(!open(&App {
                name: "x".into(),
                target: target.into()
            }));
        }
    }
}
