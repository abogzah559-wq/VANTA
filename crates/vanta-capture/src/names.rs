//! Names for what the capture saves: the program it came from and the file.

use std::path::{Path, PathBuf};

/// Programs that are not a game: their clips go to "Desktop".
const NOT_GAMES: &[&str] = &[
    "explorer",
    "vanta",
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

/// What a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Clip,
    Recording,
    Screenshot,
}

impl What {
    /// Its word in a file's name and in the list of what was saved.
    pub fn word(self) -> &'static str {
        match self {
            Self::Clip => "Clip",
            Self::Recording => "Recording",
            Self::Screenshot => "Screenshot",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [Self::Clip, Self::Recording, Self::Screenshot]
            .into_iter()
            .find(|w| w.word() == word)
    }
}

/// How files are named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Naming {
    /// The date and time first, then the program.
    pub date_first: bool,
    /// Whether it is a clip, a recording or a screenshot, at the end.
    pub what: bool,
    /// Each program's in a folder of its own.
    pub folders: bool,
}

impl Default for Naming {
    fn default() -> Self {
        Self {
            date_first: false,
            what: true,
            folders: true,
        }
    }
}

impl Naming {
    /// As the recorder's command line has it.
    pub fn word(self) -> String {
        let first = if self.date_first { "date" } else { "app" };
        let what = if self.what { " what" } else { "" };
        let folders = if self.folders { " folders" } else { "" };
        format!("{first}{what}{folders}")
    }

    pub fn parse(word: &str) -> Self {
        let has = |w: &str| word.split(' ').any(|one| one == w);
        Self {
            date_first: has("date"),
            what: has("what"),
            folders: has("folders"),
        }
    }

    /// A file's name without its ending ("Sekiro 2026-11-30 07-20-31 Clip").
    pub fn name(self, program: &str, stamp: &str, what: What) -> String {
        let mut name = if self.date_first {
            format!("{stamp} {program}")
        } else {
            format!("{program} {stamp}")
        };
        if self.what {
            name.push(' ');
            name.push_str(what.word());
        }
        name
    }
}

/// The program in the name of a file VANTA made, whichever comes first in
/// it ([`Naming`]).
pub fn program_in(name: &str) -> Option<&str> {
    let stamp = |at: usize| {
        let s = name.as_bytes().get(at..at + STAMP.len())?;
        let fits = s.iter().zip(STAMP).all(|(c, of)| match of {
            b'0' => c.is_ascii_digit(),
            of => c == of,
        });
        fits.then_some(at)
    };
    let at = (0..name.len()).find_map(stamp)?;
    // The stamp is plain ASCII, so these are ends of characters.
    let (before, after) = (name[..at].trim(), name[at + STAMP.len()..].trim());
    if !before.is_empty() {
        return Some(before);
    }
    let after = after.rsplit_once('.').map_or(after, |(name, _)| name);
    let after = match after.rsplit_once(" (") {
        Some((name, n)) if is_count(n) => name,
        _ => after,
    };
    let kinds = [What::Clip, What::Recording, What::Screenshot];
    let kind = kinds.iter().find_map(|k| after.strip_suffix(k.word()));
    let program = kind.unwrap_or(after).trim_end();
    (!program.is_empty()).then_some(program)
}

/// A new file beside `file`, of the same name with the next number that is
/// free: a part cut out of it.
pub fn beside(file: &Path) -> PathBuf {
    let text = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = (text(file.file_stem()), text(file.extension()));
    let base = match stem.rsplit_once(" (") {
        Some((base, n)) if is_count(n) => base,
        _ => stem.as_str(),
    };
    let named = |n: u32| file.with_file_name(format!("{base} ({n}).{ext}"));
    let free = (2..).map(named).find(|p| !p.exists());
    free.unwrap_or_else(|| file.to_path_buf())
}

/// Deletes a file that was made in `folder` only to try something, and the
/// folder of its game when nothing else is in it.
pub fn unmake(file: &Path, folder: &Path) {
    let _ = std::fs::remove_file(file);
    if let Some(game) = file.parent().filter(|dir| *dir != folder) {
        // Windows deletes no folder that holds something.
        let _ = std::fs::remove_dir(game);
    }
}

/// "2)", of " (2)" at the end of a name.
fn is_count(s: &str) -> bool {
    let n = s.strip_suffix(')');
    n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// How a file's date and time are written, a 0 for each digit.
const STAMP: &[u8] = b"0000-00-00 00-00-00";

/// A new file in `folder`, named after the program and the local time, never
/// over an old one.
pub fn new_file(
    folder: &Path,
    program: Option<&str>,
    stamp: &str,
    (what, ext): (What, &str),
    naming: Naming,
) -> PathBuf {
    let program = program.unwrap_or("Desktop");
    let dir = if naming.folders {
        folder.join(program)
    } else {
        folder.to_path_buf()
    };
    let base = naming.name(program, stamp, what);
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
        assert_eq!(program_name(r"C:\Program Files\VANTA\vanta.exe"), None);
    }

    #[test]
    fn a_file_s_name_says_its_program() {
        let stamp = "2026-11-30 07-20-31";
        for program in ["Sekiro", "ELDEN RING", "Desktop", "Counter-Strike 2"] {
            for what in [What::Clip, What::Recording, What::Screenshot] {
                for (date_first, kind) in [(false, true), (false, false), (true, true)] {
                    let naming = Naming {
                        date_first,
                        what: kind,
                        folders: true,
                    };
                    let name = naming.name(program, stamp, what);
                    for end in [".mp4", " (2).mp4", " (13).mkv"] {
                        let file = format!("{name}{end}");
                        assert_eq!(program_in(&file), Some(program), "{file}");
                    }
                }
            }
        }
        assert_eq!(program_in("2026-11-30 07-20-31.mp4"), None);
        assert_eq!(program_in("holiday.mp4"), None);
        assert_eq!(program_in("لعبة 2026-11-30 07-20-31.mp4"), Some("لعبة"));
    }

    #[test]
    fn a_part_is_named_after_its_video_with_the_next_number() {
        let dir = std::env::temp_dir().join(format!("parts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ride = dir.join("Ride 2026-11-30 07-20-31 Clip.mp4");
        let part = beside(&ride);
        assert_eq!(part, dir.join("Ride 2026-11-30 07-20-31 Clip (2).mp4"));
        std::fs::write(&part, "x").unwrap();
        // A part of a part is one more of the same video.
        let next = dir.join("Ride 2026-11-30 07-20-31 Clip (3).mp4");
        assert_eq!((beside(&ride), beside(&part)), (next.clone(), next));
        assert_eq!(
            beside(&dir.join("best (of all).mkv")),
            dir.join("best (of all) (2).mkv")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_was_only_tried_leaves_no_folder_behind() {
        let dir = std::env::temp_dir().join(format!("tried-{}", std::process::id()));
        let game = dir.join("Ride");
        std::fs::create_dir_all(&game).unwrap();
        let [tried, kept] = ["a.mp4", "b.mp4"].map(|n| game.join(n));
        std::fs::write(&tried, "x").unwrap();
        std::fs::write(&kept, "x").unwrap();
        // A clip of the game was there before.
        unmake(&tried, &dir);
        assert!(!tried.exists() && kept.exists());
        unmake(&kept, &dir);
        assert!(!game.exists() && dir.exists());
        // The folder for all of them stays, empty as it may be.
        let loose = dir.join("c.mp4");
        std::fs::write(&loose, "x").unwrap();
        unmake(&loose, &dir);
        assert!(!loose.exists() && dir.exists());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("names-{}", std::process::id()));
        let new = |naming| {
            let what = (What::Clip, "mp4");
            new_file(&dir, Some("Game"), "2026-11-30 07-20-31", what, naming)
        };
        let first = new(Naming::default());
        let name = "Game 2026-11-30 07-20-31 Clip.mp4";
        assert_eq!(first, dir.join("Game").join(name));
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, b"x").unwrap();
        assert!(new(Naming::default())
            .to_string_lossy()
            .ends_with("(2).mp4"));
        let other = new(Naming {
            date_first: true,
            what: false,
            folders: false,
        });
        assert_eq!(other, dir.join("2026-11-30 07-20-31 Game.mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
