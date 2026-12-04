//! A Steam game's icon when its desktop shortcut has lost it.
//!
//! Steam's shortcuts are internet shortcuts (`steam://rungameid/<id>`)
//! whose icon is a file Steam keeps under `steam\games`. Steam deletes
//! those files freely (a cache clean, a reinstall), and the shortcut then
//! shows Windows' blank page. The game's picture is still on the PC in two
//! places, read here without asking Steam or the internet for anything:
//!
//! 1. the game's own program (`steamapps\common\<folder>`), whose icon is
//!    the sharp one;
//! 2. Steam's library cache (`appcache\librarycache\<id>`), which keeps a
//!    small icon for every game in the library, installed or not.

use std::path::{Path, PathBuf};

/// The game a shortcut starts: the id in `steam://rungameid/<id>` (the
/// `URL=` line of the shortcut's text). Shortcuts to programs that aren't
/// Steam's own have ids too big for a game and are left out.
pub fn app_id(shortcut_text: &str) -> Option<u32> {
    let url = shortcut_text
        .lines()
        .find_map(|l| l.trim().strip_prefix("URL="))?
        .trim();
    let rest = url
        .strip_prefix("steam://rungameid/")
        .or_else(|| url.strip_prefix("steam://run/"))
        .or_else(|| url.strip_prefix("steam://launch/"))?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok().filter(|id| *id != 0)
}

/// The value of `"key"  "value"` in one of Steam's text files (VDF), with
/// its escaped backslashes put back.
fn vdf_values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |line| {
        let mut parts = line.trim().split('"');
        // "key" <tabs> "value": the pieces between the quotes.
        let (_, k, _, v) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        k.eq_ignore_ascii_case(key).then(|| v.replace("\\\\", "\\"))
    })
}

/// Every Steam library on the PC: Steam's own folder, then the ones the
/// user added (`steamapps\libraryfolders.vdf`).
fn libraries(steam: &Path) -> Vec<PathBuf> {
    let mut out = vec![steam.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")) {
        for path in vdf_values(&text, "path") {
            let path = PathBuf::from(path);
            if !out.iter().any(|p| same_path(p, &path)) {
                out.push(path);
            }
        }
    }
    out
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// The folder game `id` is installed in, and its name, from its manifest
/// (`steamapps\appmanifest_<id>.acf`); `None` when it isn't installed.
fn install_dir(steam: &Path, id: u32) -> Option<(PathBuf, String)> {
    libraries(steam).into_iter().find_map(|lib| {
        let apps = lib.join("steamapps");
        let text = std::fs::read_to_string(apps.join(format!("appmanifest_{id}.acf"))).ok()?;
        let folder = vdf_values(&text, "installdir").next()?;
        let name = vdf_values(&text, "name").next().unwrap_or_default();
        let dir = apps.join("common").join(folder);
        dir.is_dir().then_some((dir, name))
    })
}

/// Letters and digits only, lower case: how names are compared.
fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Programs that come with a game but aren't it.
fn is_helper(file_stem: &str) -> bool {
    let n = plain(file_stem);
    [
        "unins",
        "crash",
        "redist",
        "vcredist",
        "dxsetup",
        "dotnet",
        "setup",
        "install",
        "prereq",
        "easyanticheat",
        "battleye",
        "beservice",
        "report",
        "handler",
        "helper",
        "updater",
        "benchmark",
        "cefprocess",
        "subprocess",
        "webview",
    ]
    .iter()
    .any(|h| n.contains(h))
}

/// How likely `exe` (with its size, and how deep under the game's folder
/// it sits) is the game itself: its name matching the game's or the
/// folder's counts most, then being near the top, then being big.
fn exe_score(stem: &str, size: u64, depth: usize, names: &[String]) -> i64 {
    let n = plain(stem);
    let mut score = 0i64;
    if names.iter().any(|g| !g.is_empty() && *g == n) {
        score += 1000;
    } else if names
        .iter()
        .any(|g| g.len() >= 4 && n.len() >= 4 && (g.contains(&n) || n.contains(g.as_str())))
    {
        score += 600;
    }
    if n.contains("launcher") {
        score -= 150;
    }
    score -= depth as i64 * 80;
    // Up to 300 for size: a game is rarely the smallest program in its folder.
    score += (size / (1024 * 1024)).min(300) as i64;
    score
}

/// The game's program in its folder: the best-scored `.exe` up to three
/// folders deep (helpers left out).
fn game_exe(dir: &Path, game_name: &str) -> Option<PathBuf> {
    let names = [plain(game_name), plain(&dir.file_name()?.to_string_lossy())];
    let mut best: Option<(i64, PathBuf)> = None;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    while let Some((folder, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in rd.flatten() {
            // A game can hold a hundred thousand files: look at a fair
            // share and stop.
            seen += 1;
            if seen > 20_000 {
                return best.map(|(_, p)| p);
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 3 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if is_helper(&stem) {
                continue;
            }
            let size = entry.metadata().map_or(0, |m| m.len());
            let score = exe_score(&stem, size, depth, &names);
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The small icon Steam's library keeps for game `id`: the picture named by
/// a 40-letter hash at the top of `appcache\librarycache\<id>`.
fn cache_icon(steam: &Path, id: u32) -> Option<PathBuf> {
    let dir = steam
        .join("appcache")
        .join("librarycache")
        .join(id.to_string());
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("png"))
                && p.file_stem().is_some_and(|s| {
                    let s = s.to_string_lossy();
                    s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())
                })
        })
}

/// Where Steam is installed (`HKCU\Software\Valve\Steam\SteamPath`).
#[cfg(windows)]
pub fn steam_dir() -> Option<PathBuf> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let path: String = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .ok()?
        .get_value("SteamPath")
        .ok()?;
    let dir = PathBuf::from(path.replace('/', "\\"));
    dir.is_dir().then_some(dir)
}

#[cfg(not(windows))]
pub fn steam_dir() -> Option<PathBuf> {
    None
}

/// Where game `id`'s picture can be read from on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The game's own program: its icon.
    Program(PathBuf),
    /// A small picture from Steam's library cache.
    Picture(PathBuf),
}

/// The places to try for game `id`'s icon, best first.
pub fn sources(steam: &Path, id: u32) -> Vec<Source> {
    let mut out = Vec::new();
    if let Some(exe) = install_dir(steam, id).and_then(|(dir, name)| game_exe(&dir, &name)) {
        out.push(Source::Program(exe));
    }
    if let Some(pic) = cache_icon(steam, id) {
        out.push(Source::Picture(pic));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_is_read_from_the_shortcut() {
        let text = "[{000214A0-0000-0000-C000-000000000046}]\r\nProp3=19,0\r\n[InternetShortcut]\r\nIDList=\r\nIconIndex=0\r\nURL=steam://rungameid/374320\r\nIconFile=C:\\Steam\\steam\\games\\e9bb.ico\r\n";
        assert_eq!(app_id(text), Some(374_320));
        assert_eq!(app_id("URL=steam://run/244210//"), Some(244_210));
        // Another store's shortcut, and a program added to Steam by hand
        // (its id doesn't fit a game's).
        assert_eq!(app_id("URL=com.epicgames.launcher://apps/x"), None);
        assert_eq!(app_id("URL=steam://rungameid/12345678901234567890"), None);
        assert_eq!(app_id("URL=steam://rungameid/"), None);
    }

    #[test]
    fn steam_text_files_give_their_values() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\"\n\t}\n}\n";
        let paths: Vec<String> = vdf_values(text, "path").collect();
        assert_eq!(paths, ["C:\\Program Files (x86)\\Steam", "D:\\Games"]);
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"374320\"\n\t\"name\"\t\t\"DARK SOULS™ III\"\n\t\"installdir\"\t\t\"DARK SOULS III\"\n}\n";
        assert_eq!(
            vdf_values(acf, "installdir").next().as_deref(),
            Some("DARK SOULS III")
        );
    }

    #[test]
    fn the_game_wins_over_what_comes_with_it() {
        let names = [plain("DARK SOULS™ III"), plain("DARK SOULS III")];
        let game = exe_score("DarkSoulsIII", 100 << 20, 1, &names);
        let tool = exe_score("ModEngine", 2 << 20, 1, &names);
        assert!(game > tool);
        // A launcher beside the game loses to the game.
        let names = [plain("Assetto Corsa"), plain("assettocorsa")];
        assert!(
            exe_score("AssettoCorsa", 20 << 20, 0, &names)
                > exe_score("acs_launcher", 30 << 20, 0, &names)
        );
        assert!(is_helper("UnityCrashHandler64"));
        assert!(is_helper("unins000"));
        assert!(is_helper("vc_redist.x64"));
        assert!(!is_helper("eldenring"));
    }

    #[test]
    fn a_game_is_found_in_its_library() {
        let steam = std::env::temp_dir().join(format!("vanta-steam-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&steam);
        let apps = steam.join("steamapps");
        let game = apps.join("common").join("My Game").join("bin");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("MyGame.exe"), vec![0u8; 4096]).unwrap();
        std::fs::write(game.join("UnityCrashHandler64.exe"), vec![0u8; 8192]).unwrap();
        std::fs::write(
            apps.join("appmanifest_42.acf"),
            "\"AppState\"\n{\n\t\"name\"\t\t\"My Game\"\n\t\"installdir\"\t\t\"My Game\"\n}\n",
        )
        .unwrap();
        let cache = steam.join("appcache").join("librarycache");
        std::fs::create_dir_all(cache.join("42")).unwrap();
        std::fs::create_dir_all(cache.join("43")).unwrap();
        let hash = "c35922c480816b55f18b2843c6d838ccbc8ff825.jpg";
        std::fs::write(cache.join("42").join(hash), b"x").unwrap();
        std::fs::write(cache.join("42").join("library_600x900.jpg"), b"x").unwrap();
        std::fs::write(cache.join("43").join(hash), b"x").unwrap();

        // Installed: its program first, then the library's small picture.
        assert_eq!(
            sources(&steam, 42),
            [
                Source::Program(game.join("MyGame.exe")),
                Source::Picture(cache.join("42").join(hash)),
            ]
        );
        // In the library but not installed: the small picture only.
        assert_eq!(
            sources(&steam, 43),
            [Source::Picture(cache.join("43").join(hash))]
        );
        // Unknown to this Steam: nothing.
        assert!(sources(&steam, 44).is_empty());
        let _ = std::fs::remove_dir_all(&steam);
    }
}
