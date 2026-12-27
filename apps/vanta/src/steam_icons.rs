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

/// What Steam installs besides games: its runtimes and redistributables.
fn is_tool(id: u32, name: &str) -> bool {
    const TOOLS: [u32; 3] = [228_980, 1_070_560, 1_391_110];
    let n = name.to_lowercase();
    TOOLS.contains(&id)
        || n.contains("redistributable")
        || n.starts_with("proton ")
        || n.starts_with("steam linux runtime")
        || n.contains("steamvr")
}

/// The games installed in every library: (id, name, program), by id; the
/// program is `None` when none is found in the game's folder.
pub fn installed(steam: &Path) -> Vec<(u32, String, Option<PathBuf>)> {
    let mut out = Vec::new();
    for lib in libraries(steam) {
        let apps = lib.join("steamapps");
        let Ok(rd) = std::fs::read_dir(&apps) else {
            continue;
        };
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Some(id) = file
                .strip_prefix("appmanifest_")
                .and_then(|r| r.strip_suffix(".acf"))
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let name = vdf_values(&text, "name").next().unwrap_or_default();
            if name.is_empty() || is_tool(id, &name) || out.iter().any(|(i, _, _)| *i == id) {
                continue;
            }
            let program = vdf_values(&text, "installdir")
                .next()
                .map(|folder| apps.join("common").join(folder))
                .filter(|dir| dir.is_dir())
                .and_then(|dir| game_exe(&dir, &name));
            out.push((id, name, program));
        }
    }
    out.sort_by_key(|g| g.0);
    out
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
