//! Names for what the capture saves: the program it came from and the file.

use std::path::{Path, PathBuf};

/// Programs that are not a game: their clips go to "Desktop".
const NOT_GAMES: &[&str] = &[
    "explorer",
    "3zt-rig",
    "applicationframehost",
    "searchhost",
    "searchapp",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "lockapp",
    "taskmgr",
    "cmd",
    "conhost",
    "powershell",
    "pwsh",
    "windowsterminal",
];

/// The program's name from its path ("C:\\Games\\Sekiro\\sekiro.exe" →
/// "Sekiro"), or `None` for the desktop and Windows' own windows.
pub fn program_name(path: &str) -> Option<String> {
    // Either separator, whatever system this runs on.
    let file = path.trim().rsplit(['\\', '/']).next()?;
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_string();
    if stem.is_empty() || NOT_GAMES.contains(&stem.to_lowercase().as_str()) {
        return None;
    }
    let clean: String = stem
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        return None;
    }
    // "sekiro" → "Sekiro"; names with their own capitals stay as they are.
    let mut out = String::with_capacity(clean.len());
    let mut chars = clean.chars();
    if let Some(first) = chars.next() {
        out.extend(first.to_uppercase());
        out.extend(chars);
    }
    Some(out)
}

/// Product names that say nothing about the game.
const GENERIC: &[&str] = &[
    "microsoft",
    "windows",
    "unreal engine",
    "unity",
    "launcher",
    "bootstrapper",
    "game",
    "application",
];

/// True for a product name worth naming a folder after ("Elden Ring"),
/// false for an engine's or Windows' own name.
pub fn looks_like_a_name(text: &str) -> bool {
    let low = text.to_lowercase();
    !text.is_empty()
        && text.chars().count() <= 60
        && text.chars().any(char::is_alphanumeric)
        && !GENERIC
            .iter()
            .any(|g| low == *g || low.starts_with(&format!("{g} ")))
        && !low.contains("operating system")
}

/// The name made safe as a folder name; `None` when nothing is left.
pub fn folder_safe(name: &str) -> Option<String> {
    let clean: String = name
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '®' | '™' | '©'
            )
        })
        .filter(|c| !c.is_control())
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// A new file in `folder/<program>/`, named after the program and the
/// local time ("Sekiro 2026-11-30 07-20-31.mp4"), never over an old one.
pub fn new_file(folder: &Path, program: Option<&str>, stamp: &str, ext: &str) -> PathBuf {
    let program = program.unwrap_or("Desktop");
    let dir = folder.join(program);
    let base = format!("{program} {stamp}");
    let mut path = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base} ({n}).{ext}"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_names_make_folders() {
        assert!(looks_like_a_name("ELDEN RING"));
        assert!(!looks_like_a_name("Microsoft® Windows® Operating System"));
        assert!(!looks_like_a_name("Unreal Engine"));
        assert_eq!(
            folder_safe("Grand Theft Auto V™").as_deref(),
            Some("Grand Theft Auto V")
        );
        assert_eq!(folder_safe("A: B?").as_deref(), Some("A B"));
        assert_eq!(folder_safe("***"), None);
    }

    #[test]
    fn program_names() {
        assert_eq!(
            program_name(r"C:\Games\Sekiro\sekiro.exe").as_deref(),
            Some("Sekiro")
        );
        assert_eq!(
            program_name(r"C:\x\EldenRing.exe").as_deref(),
            Some("EldenRing")
        );
        assert_eq!(program_name(r"C:\x\cod_mw.exe").as_deref(), Some("Cod mw"));
        assert_eq!(program_name(r"C:\Windows\explorer.exe"), None);
        assert_eq!(program_name(r"C:\Program Files\3zT Rig\3zt-rig.exe"), None);
    }

    #[test]
    fn files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("names-{}", std::process::id()));
        let first = new_file(&dir, Some("Game"), "2026-11-30 07-20-31", "mp4");
        assert!(
            first.ends_with("Game/Game 2026-11-30 07-20-31.mp4")
                || first.ends_with(r"Game\Game 2026-11-30 07-20-31.mp4")
        );
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, b"x").unwrap();
        let second = new_file(&dir, Some("Game"), "2026-11-30 07-20-31", "mp4");
        assert!(second.to_string_lossy().ends_with("(2).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
