//! Wallpaper Engine per profile (#306, step 2): a profile can show chosen
//! Wallpaper Engine wallpapers — one per screen — or pause Wallpaper Engine
//! (to free the graphics card while gaming), or leave it alone.
//!
//! VANTA doesn't draw live wallpapers itself; it drives Wallpaper Engine
//! through its documented command line
//! (<https://help.wallpaperengine.io/en/functionality/cli.html>):
//! `wallpaper64.exe -control openWallpaper -file <project.json> -monitor N`,
//! `-control pause` / `play`. Commands go to the running instance, so
//! nothing is sent while Wallpaper Engine isn't running.
//!
//! Screens: Wallpaper Engine numbers them itself; its `config.json` keeps a
//! `monitormap` from Windows' monitor id (the same id
//! `desktop_background::screens` reports, with `/` for `\`) to that number.
//!
//! Like the Windows background, Wallpaper Engine's own wallpapers are kept
//! the first time a profile changes them (`Settings::wallpaper_engine_before`)
//! and put back — and Wallpaper Engine resumed — in a profile that leaves it
//! alone.
//!
//! The library (`07` P3.2) is read without starting Wallpaper Engine:
//! every Steam library Steam lists (`steamapps\libraryfolders.vdf`) has its
//! Workshop wallpapers in `steamapps\workshop\content\431960\<id>`, and
//! Wallpaper Engine keeps the user's own in `projects\myprojects`; each
//! folder's `project.json` gives the title, kind, file, preview and tags.
//!
//! `#![allow(unsafe_code)]`: the process list (`CreateToolhelp32Snapshot`)
//! has no safe wrapper.
#![allow(unsafe_code)]

use crate::desktop_background::ScreenPicture;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a profile does with Wallpaper Engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum WeChoice {
    /// Pause every wallpaper (frees the graphics card; the paused frame
    /// stays on the desktop).
    Pause,
    /// Stop its wallpapers: the Windows background (the profile's own
    /// picture, if it has one) shows, and Wallpaper Engine waits in the tray
    /// for a profile that uses it.
    Off,
    /// Show these wallpapers: `path` is a wallpaper's `project.json`, per
    /// Windows monitor id.
    Show {
        #[serde(default)]
        screens: Vec<ScreenPicture>,
    },
}

/// One of Wallpaper Engine's screens and the wallpaper on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WeSlot {
    pub monitor: u32,
    pub file: String,
}

/// A command for Wallpaper Engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WeCommand {
    Pause,
    Play,
    /// Stops every wallpaper: the Windows background shows, Wallpaper
    /// Engine keeps running in the tray, and `Play` brings them back.
    Stop,
    Open {
        monitor: u32,
        file: String,
    },
    /// Closes the wallpaper on a monitor (`None`: on every one).
    Close(Option<u32>),
}

impl WeCommand {
    /// The arguments after `wallpaper64.exe`.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["-control".to_owned()];
        match self {
            WeCommand::Pause => a.push("pause".into()),
            WeCommand::Play => a.push("play".into()),
            WeCommand::Stop => a.push("stop".into()),
            WeCommand::Open { monitor, file } => a.extend([
                "openWallpaper".into(),
                "-file".into(),
                file.clone(),
                "-monitor".into(),
                monitor.to_string(),
            ]),
            WeCommand::Close(monitor) => {
                a.push("closeWallpaper".into());
                if let Some(m) = monitor {
                    a.extend(["-monitor".into(), m.to_string()]);
                }
            }
        }
        a
    }
}

/// Whether Wallpaper Engine's wallpapers play, are paused (frozen on the
/// desktop) or stopped (the Windows background shows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
}

impl Playback {
    /// What `command` leaves it in.
    pub fn after(self, command: &WeCommand) -> Self {
        match command {
            WeCommand::Play => Playback::Playing,
            WeCommand::Pause => Playback::Paused,
            WeCommand::Stop => Playback::Stopped,
            WeCommand::Open { .. } | WeCommand::Close(_) => self,
        }
    }
}

/// Whether two of its paths are the same wallpaper: the same folder
/// (`config.json` names a scene's `scene.pkg` where its `project.json` was
/// opened), `/` or `\` and case aside.
fn same_wallpaper(a: &str, b: &str) -> bool {
    let folder = |p: &str| {
        let p = p.replace('/', "\\").to_lowercase();
        match p.rsplit_once('\\') {
            Some((dir, _)) => dir.to_owned(),
            None => p,
        }
    };
    folder(a) == folder(b)
}

/// Fits the commands to what Wallpaper Engine does now, going through them
/// in order: drops what would change nothing, so a screen whose wallpaper
/// stays isn't reloaded (it would flash) — an `Open` for what `shown`
/// already has on that screen (Wallpaper Engine writes its `config.json` on
/// every change, so that is current) and a `Play`/`Pause`/`Stop` it is
/// already in — and plays stopped wallpapers before pausing them, as a
/// paused frame needs one to show. `state` is `None` when not known (just
/// after Wallpaper Engine started).
pub fn prune(
    commands: Vec<WeCommand>,
    shown: &[WeSlot],
    state: Option<Playback>,
) -> Vec<WeCommand> {
    let mut state = state;
    let mut out = Vec::new();
    for c in commands {
        let keep = match &c {
            WeCommand::Play => state != Some(Playback::Playing),
            WeCommand::Pause => {
                if state == Some(Playback::Stopped) {
                    out.push(WeCommand::Play);
                }
                state != Some(Playback::Paused)
            }
            WeCommand::Stop => state != Some(Playback::Stopped),
            WeCommand::Open { monitor, file } => !shown
                .iter()
                .any(|s| s.monitor == *monitor && same_wallpaper(&s.file, file)),
            // Only where a wallpaper shows.
            WeCommand::Close(monitor) => {
                shown.iter().any(|s| monitor.is_none_or(|m| s.monitor == m))
            }
        };
        state = Some(state.unwrap_or(Playback::Playing).after(&c));
        if keep {
            out.push(c);
        }
    }
    out
}

/// Wallpaper Engine's four kinds of wallpaper, as `project.json` names
/// them (lower case).
pub const KINDS: [&str; 4] = ["video", "scene", "web", "application"];

/// A wallpaper in the user's Wallpaper Engine library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallpaper {
    /// Its `project.json` — what `openWallpaper -file` takes.
    pub file: String,
    /// Its folder's name: the Workshop item's number, or the name of one
    /// made in Wallpaper Engine. What VANTA keeps it by.
    pub id: String,
    pub title: String,
    /// "scene", "video", "web", "application" (lower case; may be empty).
    pub kind: String,
    /// Its preview picture (jpg or gif), if it has one.
    pub preview: Option<String>,
    /// Its tags, as the Workshop lists them.
    pub tags: Vec<String>,
    /// A video one's video file, when it is there: VANTA's own player
    /// plays it.
    pub media: Option<String>,
}

#[derive(Deserialize)]
struct Project {
    #[serde(default)]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    preview: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    tags: serde_json::Value,
}

/// JSON text without the byte-order mark some editors write first.
fn unmarked(json: &str) -> &str {
    json.strip_prefix('\u{feff}').unwrap_or(json)
}

/// A wallpaper from its folder and the text of its `project.json`.
pub fn parse_project(folder: &Path, json: &str) -> Option<Wallpaper> {
    let p: Project = serde_json::from_str(unmarked(json)).ok()?;
    let title = p.title.trim();
    let title = if title.is_empty() {
        folder.file_name()?.to_string_lossy().into_owned()
    } else {
        title.to_owned()
    };
    // A name in there is anybody's who made a wallpaper: only what is in its
    // folder is looked at. Another PC's share would be asked for it.
    let at = |name: &str| {
        use std::path::Component::{CurDir, Normal};
        let own = Path::new(name).components();
        (!name.is_empty() && own.into_iter().all(|c| matches!(c, Normal(_) | CurDir)))
            .then(|| folder.join(name))
            .filter(|f| f.is_file())
            .map(|f| f.to_string_lossy().into_owned())
    };
    let kind = p.kind.to_ascii_lowercase();
    let tags = p
        .tags
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    Some(Wallpaper {
        file: folder.join("project.json").to_string_lossy().into_owned(),
        id: folder.file_name()?.to_string_lossy().into_owned(),
        title,
        media: if kind == "video" { at(&p.file) } else { None },
        kind,
        preview: at(&p.preview),
        tags,
    })
}

/// The Steam libraries in the text of Steam's `libraryfolders.vdf`: each
/// `"path"` value, its escaped backslashes read as one.
pub fn library_folders(vdf: &str) -> Vec<PathBuf> {
    let mut words = Vec::new();
    let mut chars = vdf.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut word = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => word.extend(chars.next()),
                '"' => break,
                c => word.push(c),
            }
        }
        words.push(word);
    }
    words
        .windows(2)
        .filter(|w| w[0].eq_ignore_ascii_case("path"))
        .map(|w| PathBuf::from(&w[1]))
        .collect()
}

/// Where the wallpapers are: each Steam library's Workshop folder for
/// Wallpaper Engine (431960) and, with it installed, the one of the library
/// it is in and its own projects. Each once, as Windows compares paths.
pub fn library_roots(install: Option<&Install>, steam: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let workshop = |library: &Path| library.join(r"steamapps\workshop\content\431960");
    let mut add = |root: PathBuf| {
        let key = root.to_string_lossy().replace('/', "\\").to_lowercase();
        if !roots
            .iter()
            .any(|r| r.to_string_lossy().replace('/', "\\").to_lowercase() == key)
        {
            roots.push(root);
        }
    };
    for library in steam {
        add(workshop(library));
    }
    if let Some(install) = install {
        // <library>\steamapps\common\wallpaper_engine → <library>
        if let Some(library) = install
            .dir()
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
        {
            add(workshop(library));
        }
        add(install.dir().join(r"projects\myprojects"));
    }
    roots
}

/// The wallpapers under `roots` (each folder with a `project.json`), each
/// once, sorted by title.
pub fn read_library(roots: &[PathBuf]) -> Vec<Wallpaper> {
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<Wallpaper> = roots
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let folder = entry.path();
            let json = std::fs::read_to_string(folder.join("project.json")).ok()?;
            parse_project(&folder, &json)
        })
        .filter(|w| seen.insert(w.file.to_lowercase()))
        .collect();
    list.sort_by_key(|w| w.title.to_lowercase());
    list
}

/// The user's whole library, read without starting Wallpaper Engine; the
/// Workshop's wallpapers are found even when it is not installed.
pub fn library() -> Vec<Wallpaper> {
    read_library(&library_roots(find().as_ref(), &steam_libraries()))
}

/// The Steam libraries: Steam's own folder (`HKCU\Software\Valve\Steam`,
/// `SteamPath`) and those its `libraryfolders.vdf` lists.
#[cfg(windows)]
pub fn steam_libraries() -> Vec<PathBuf> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .and_then(|k| k.get_value::<String, _>("SteamPath"))
    else {
        return Vec::new();
    };
    steam_libraries_at(&PathBuf::from(root.replace('/', "\\")))
}

/// The Steam libraries of the Steam folder `root`: itself and those its
/// `steamapps\libraryfolders.vdf` lists.
pub fn steam_libraries_at(root: &Path) -> Vec<PathBuf> {
    let listed = std::fs::read_to_string(root.join(r"steamapps\libraryfolders.vdf"))
        .map(|text| library_folders(&text))
        .unwrap_or_default();
    std::iter::once(root.to_path_buf()).chain(listed).collect()
}

#[cfg(not(windows))]
pub fn steam_libraries() -> Vec<PathBuf> {
    Vec::new()
}

/// What VANTA reads from Wallpaper Engine's `config.json`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Windows monitor id (normalized, see [`normalize_id`]) → its number.
    pub monitors: Vec<(String, u32)>,
    /// The wallpapers shown now, per number.
    pub selected: Vec<WeSlot>,
}

impl Config {
    /// Wallpaper Engine's number for the screen with Windows monitor id `id`.
    pub fn monitor_of(&self, id: &str) -> Option<u32> {
        let id = normalize_id(id);
        self.monitors
            .iter()
            .find(|(m, _)| *m == id)
            .map(|(_, n)| *n)
    }
}

/// Monitor ids compared without regard to `/` vs `\` or case:
/// Wallpaper Engine writes `//?/DISPLAY#…`, Windows reports `\\?\DISPLAY#…`.
pub fn normalize_id(id: &str) -> String {
    id.replace('\\', "/").to_ascii_lowercase()
}

/// Reads `config.json`'s text: `user`'s section, else the first with a
/// monitor map. The file holds one section per Windows user name, plus
/// `?installdirectory`.
pub fn parse_config(json: &str, user: &str) -> Config {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(unmarked(json)) else {
        return Config::default();
    };
    let sections = root.as_object().into_iter().flatten();
    let mut sections: Vec<_> = sections
        .filter_map(|(name, section)| Some((name, section.get("general")?)))
        .filter(|(_, g)| g.pointer("/user/monitormap").is_some())
        .collect();
    sections.sort_by_key(|(name, _)| name.to_lowercase() != user.to_lowercase());
    let Some((_, general)) = sections.first() else {
        return Config::default();
    };
    let monitors = general
        .pointer("/user/monitormap")
        .and_then(|m| m.as_object())
        .map(|m| {
            m.iter()
                .filter_map(|(id, v)| Some((normalize_id(id), v.get("location")?.as_u64()? as u32)))
                .collect()
        })
        .unwrap_or_default();
    let selected = general
        .pointer("/wallpaperconfig/selectedwallpapers")
        .and_then(|s| s.as_object())
        .map(|s| {
            let mut v: Vec<WeSlot> = s
                .iter()
                .filter_map(|(key, w)| {
                    let monitor = key.strip_prefix("Monitor")?.parse().ok()?;
                    let file = w.get("file")?.as_str()?.replace('/', "\\");
                    Some(WeSlot {
                        monitor,
                        file: project_of(&file),
                    })
                })
                .collect();
            v.sort_by_key(|s| s.monitor);
            v
        })
        .unwrap_or_default();
    Config { monitors, selected }
}

/// `openWallpaper` takes a `project.json`; the config can name the scene
/// file (`scene.pkg`) instead, so use the project next to it when there is
/// one.
fn project_of(file: &str) -> String {
    let path = Path::new(file);
    match path.parent().map(|d| d.join("project.json")) {
        Some(p) if path.file_name().is_some_and(|n| n != "project.json") && p.is_file() => {
            p.to_string_lossy().into_owned()
        }
        _ => file.to_owned(),
    }
}

/// Where Wallpaper Engine is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    /// `wallpaper64.exe` (or `wallpaper32.exe`).
    pub exe: PathBuf,
}

impl Install {
    fn dir(&self) -> &Path {
        self.exe.parent().unwrap_or(Path::new("."))
    }

    /// Its settings: the screen map and the wallpapers shown now.
    pub fn config(&self) -> Option<Config> {
        let text = std::fs::read_to_string(self.dir().join("config.json")).ok()?;
        let user = std::env::var("USERNAME").unwrap_or_default();
        Some(parse_config(&text, &user))
    }

    /// Starts Wallpaper Engine (it opens in the tray with its own
    /// wallpapers). Doesn't wait for it.
    pub fn launch(&self) -> Result<(), String> {
        std::process::Command::new(&self.exe)
            .current_dir(self.dir())
            .spawn()
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// Sends `command` to the running Wallpaper Engine. Waits up to a few
    /// seconds for it to be handed over.
    pub fn send(&self, command: &WeCommand) -> Result<(), String> {
        let mut cmd = std::process::Command::new(&self.exe);
        cmd.args(command.args());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        for _ in 0..50 {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("exited with {status}")),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("no answer within 5 s".into())
    }
}

/// Where to get Wallpaper Engine: its page in the Steam client when Steam
/// is installed, else the store page in the browser.
pub fn store_link() -> &'static str {
    if steam_installed() {
        "steam://store/431960"
    } else {
        "https://store.steampowered.com/app/431960/Wallpaper_Engine/"
    }
}

#[cfg(windows)]
fn steam_installed() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .and_then(|k| k.get_value::<String, _>("SteamExe"))
        .is_ok_and(|exe| Path::new(&exe).is_file())
}

#[cfg(not(windows))]
fn steam_installed() -> bool {
    false
}

/// Wallpaper Engine's install, from the path it registers for itself.
#[cfg(windows)]
pub fn find() -> Option<Install> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let path: String = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\WallpaperEngine")
        .ok()?
        .get_value("installPath")
        .ok()?;
    let exe = PathBuf::from(path);
    exe.is_file().then_some(Install { exe })
}

#[cfg(not(windows))]
pub fn find() -> Option<Install> {
    None
}

/// Whether Wallpaper Engine is running.
#[cfg(windows)]
pub fn is_running() -> bool {
    process_running(&["wallpaper64.exe", "wallpaper32.exe"])
}

/// Wallpaper Engine's processes (their ids): the smart pause leaves their
/// share of the load out while VANTA's wallpapers show in it.
#[cfg(windows)]
pub fn processes() -> Vec<u32> {
    process_ids(&["wallpaper64.exe", "wallpaper32.exe"])
}

#[cfg(not(windows))]
pub fn processes() -> Vec<u32> {
    Vec::new()
}

/// Whether a process with one of these file names (lower case) runs — a
/// seam so the process list can be tested against the test's own process
/// (#702).
#[cfg(windows)]
fn process_running(names: &[&str]) -> bool {
    !process_ids(names).is_empty()
}

/// The ids of the processes with one of these file names (lower case).
#[cfg(windows)]
fn process_ids(names: &[&str]) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a process snapshot, walked with a correctly sized entry and
    // closed before returning.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return Vec::new();
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = Vec::new();
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
            if names.contains(&name.as_str()) {
                found.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn is_running() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #702: the process list, against the test's own process.
    #[cfg(windows)]
    #[test]
    fn the_process_list_finds_the_test_itself_and_not_a_made_up_name() {
        let exe = std::env::current_exe().unwrap();
        let own = exe
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(process_running(&[own.as_str()]), "{own} runs this test");
        assert!(!process_running(&["vanta-no-such-process-702.exe"]));
    }

    fn pic(screen: &str, path: &str) -> ScreenPicture {
        ScreenPicture {
            screen: screen.into(),
            path: path.into(),
        }
    }

    fn slot(monitor: u32, file: &str) -> WeSlot {
        WeSlot {
            monitor,
            file: file.into(),
        }
    }

    #[test]
    fn commands_that_change_nothing_are_dropped() {
        let open = |m: u32, f: &str| WeCommand::Open {
            monitor: m,
            file: f.into(),
        };
        let shown = [slot(0, r"D:\A\project.json"), slot(1, "b.json")];
        let cmds = vec![
            WeCommand::Play,
            open(0, r"d:\a\PROJECT.json"),
            open(1, "c.json"),
        ];
        // Playing already, screen 0 shows A already: only screen 1 changes.
        assert_eq!(
            prune(cmds.clone(), &shown, Some(Playback::Playing)),
            vec![open(1, "c.json")]
        );
        // Not known whether it plays: Play is sent.
        assert_eq!(
            prune(cmds, &shown, None),
            vec![WeCommand::Play, open(1, "c.json")]
        );
        assert!(prune(vec![WeCommand::Pause], &[], Some(Playback::Paused)).is_empty());
        // Stopping wallpapers that play: sent.
        assert_eq!(
            prune(vec![WeCommand::Stop], &[], Some(Playback::Playing)),
            vec![WeCommand::Stop]
        );
        assert_eq!(
            prune(vec![WeCommand::Pause], &[], Some(Playback::Playing)),
            vec![WeCommand::Pause]
        );
        assert!(prune(vec![WeCommand::Stop], &[], Some(Playback::Stopped)).is_empty());
    }

    #[test]
    fn from_off_to_paused_plays_first_so_a_frame_shows() {
        assert_eq!(
            prune(vec![WeCommand::Pause], &[], Some(Playback::Stopped)),
            vec![WeCommand::Play, WeCommand::Pause]
        );
    }

    #[test]
    fn the_state_follows_each_command_in_turn() {
        // Not known, then Stop, then Play: both sent; a second Play isn't.
        assert_eq!(
            prune(
                vec![WeCommand::Stop, WeCommand::Play, WeCommand::Play],
                &[],
                None
            ),
            vec![WeCommand::Stop, WeCommand::Play]
        );
        assert_eq!(Playback::Paused.after(&WeCommand::Stop), Playback::Stopped);
    }

    #[test]
    fn commands_are_the_documented_arguments() {
        assert_eq!(WeCommand::Pause.args(), ["-control", "pause"]);
        assert_eq!(WeCommand::Play.args(), ["-control", "play"]);
        assert_eq!(WeCommand::Stop.args(), ["-control", "stop"]);
        assert_eq!(
            WeCommand::Open {
                monitor: 2,
                file: r"D:\w\project.json".into()
            }
            .args(),
            [
                "-control",
                "openWallpaper",
                "-file",
                r"D:\w\project.json",
                "-monitor",
                "2"
            ]
        );
        assert_eq!(
            WeCommand::Close(Some(1)).args(),
            ["-control", "closeWallpaper", "-monitor", "1"]
        );
        assert_eq!(
            WeCommand::Close(None).args(),
            ["-control", "closeWallpaper"]
        );
    }

    #[test]
    fn a_close_is_sent_only_where_a_wallpaper_shows() {
        let shown = [WeSlot {
            monitor: 0,
            file: "a".into(),
        }];
        let playing = Some(Playback::Playing);
        assert_eq!(
            prune(vec![WeCommand::Close(Some(0))], &shown, playing),
            [WeCommand::Close(Some(0))]
        );
        assert!(prune(vec![WeCommand::Close(Some(1))], &shown, playing).is_empty());
        assert!(prune(vec![WeCommand::Close(None)], &[], playing).is_empty());
        assert_eq!(
            Playback::Paused.after(&WeCommand::Close(None)),
            Playback::Paused
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_process_ids_include_the_test_itself() {
        let exe = std::env::current_exe().unwrap();
        let own = exe
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(process_ids(&[own.as_str()]).contains(&std::process::id()));
    }

    #[test]
    fn a_choice_is_stored_with_its_mode() {
        let show = WeChoice::Show {
            screens: vec![pic("main", "a.json")],
        };
        let json = serde_json::to_string(&show).unwrap();
        assert_eq!(
            json,
            r#"{"mode":"show","screens":[{"screen":"main","path":"a.json"}]}"#
        );
        assert_eq!(serde_json::from_str::<WeChoice>(&json).unwrap(), show);
        assert_eq!(
            serde_json::from_str::<WeChoice>(r#"{"mode":"pause"}"#).unwrap(),
            WeChoice::Pause
        );
    }

    /// The shape of the owner's config.json (other keys trimmed).
    const CONFIG: &str = r#"{
        "?installdirectory": "D:/SteamGames/steamapps/common/wallpaper_engine",
        "tester": {
            "general": {
                "user": {
                    "monitormap": {
                        "//?/DISPLAY#AUS27F2#7&1d43af03&0&UID256#{e6f07b5f}": { "location": 0 },
                        "//?/DISPLAY#AUS27F2#7&1d43af03&0&UID260#{e6f07b5f}": { "location": 1 },
                        "//?/DISPLAY#BOE0599#5&1ad3dd84&0&UID516#{e6f07b5f}": { "location": 2 }
                    }
                },
                "wallpaperconfig": {
                    "selectedwallpapers": {
                        "Monitor1": { "file": "D:/no/such/2229371846/scene.pkg" },
                        "Monitor0": { "file": "D:/no/such/2229371846/scene.pkg" },
                        "Monitor2": { "file": "D:/no/such/3102345696/project.json" }
                    }
                }
            }
        }
    }"#;

    #[test]
    fn the_config_maps_windows_monitor_ids_to_its_numbers() {
        let c = parse_config(CONFIG, "tester");
        assert_eq!(
            c.monitor_of(r"\\?\DISPLAY#AUS27F2#7&1d43af03&0&UID260#{e6f07b5f}"),
            Some(1),
            "Windows' backslashes match its forward slashes"
        );
        assert_eq!(
            c.monitor_of(r"\\?\DISPLAY#BOE0599#5&1ad3dd84&0&UID516#{e6f07b5f}"),
            Some(2)
        );
        assert_eq!(c.monitor_of(r"\\?\DISPLAY#OTHER"), None);
        assert!(c
            .monitors
            .iter()
            .any(|(id, n)| *n == 0 && id.contains("uid256")));
    }

    #[test]
    fn the_config_lists_the_wallpapers_shown_in_screen_order() {
        let c = parse_config(CONFIG, "tester");
        let monitors: Vec<u32> = c.selected.iter().map(|s| s.monitor).collect();
        assert_eq!(monitors, [0, 1, 2]);
        // No project.json next to the missing scene.pkg: kept as it is.
        assert_eq!(c.selected[0].file, r"D:\no\such\2229371846\scene.pkg");
        assert_eq!(c.selected[2].file, r"D:\no\such\3102345696\project.json");
    }

    #[test]
    fn the_store_link_is_steam_or_the_web() {
        let link = store_link();
        assert!(
            link == "steam://store/431960"
                || link.starts_with("https://store.steampowered.com/app/431960"),
            "{link}"
        );
    }

    #[test]
    fn a_broken_config_gives_nothing() {
        // Two people of one PC: the one who is asking.
        let two = r#"{
            "First": {"general": {"user": {"monitormap": {"a": {"location": 1}}}}},
            "Second": {"general": {"user": {"monitormap": {"a": {"location": 2}}}}}
        }"#;
        assert_eq!(parse_config(two, "second").monitor_of("a"), Some(2));
        assert_eq!(parse_config(two, "nobody").monitor_of("a"), Some(1));
        assert_eq!(parse_config("not json", ""), Config::default());
        assert_eq!(parse_config(r#"{"x":{}}"#, ""), Config::default());
    }

    #[test]
    fn a_project_gives_its_title_kind_and_preview() {
        let dir = std::env::temp_dir().join("vanta-we-project-test");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("preview.gif"), b"GIF89a").unwrap();
        let w = parse_project(
            &dir,
            r#"{"title":" Space Storm [4K] ","type":"Scene","preview":"preview.gif","file":"scene.json","tags":["Sci-Fi"," ",3]}"#,
        )
        .unwrap();
        assert_eq!(w.title, "Space Storm [4K]");
        assert_eq!(w.kind, "scene");
        assert_eq!(w.id, "vanta-we-project-test");
        assert_eq!(w.tags, ["Sci-Fi"]);
        assert_eq!(w.media, None, "not a video");
        assert!(w
            .preview
            .as_deref()
            .is_some_and(|p| p.ends_with("preview.gif")));
        assert!(w.file.ends_with("project.json"));
        // No title: the folder's name; a missing preview file: none.
        let w = parse_project(&dir, r#"{"preview":"missing.jpg"}"#).unwrap();
        assert_eq!(w.title, "vanta-we-project-test");
        assert_eq!(w.preview, None);
        let _ = std::fs::remove_dir_all(&dir);
        // A name that leads out of its folder is not followed.
        std::fs::write(dir.with_extension("jpg"), b"x").unwrap();
        let out = format!("../{}.jpg", dir.file_name().unwrap().to_string_lossy());
        assert!(dir.join(&out).is_file());
        for name in [out.as_str(), "//server/share/a.jpg", "C:/Windows/win.ini"] {
            let w = parse_project(&dir, &format!(r#"{{"preview":"{name}"}}"#)).unwrap();
            assert_eq!(w.preview, None, "{name}");
        }
        std::fs::remove_file(dir.with_extension("jpg")).unwrap();
        assert_eq!(parse_project(&dir, "{"), None);
    }

    #[test]
    fn steam_lists_its_libraries_with_their_backslashes() {
        let vdf = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps"		{ "228980"		"0" }
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
		"label"		"games \"fast\""
		"apps"		{ "431960"		"4096" }
	}
}"#;
        assert_eq!(
            library_folders(vdf),
            [
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\SteamLibrary")
            ]
        );
        assert!(library_folders("").is_empty());
    }

    #[test]
    fn the_library_reads_every_root_once_and_a_video_names_its_file() {
        let root = std::env::temp_dir().join(format!("vanta-we-library-{}", std::process::id()));
        let steam = root.join("Steam");
        let other = root.join("Other");
        let workshop = |lib: &Path, id: &str| {
            let d = lib.join(r"steamapps\workshop\content\431960").join(id);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let sea = workshop(&steam, "100");
        std::fs::write(sea.join("sea.mp4"), b"video").unwrap();
        std::fs::write(
            sea.join("project.json"),
            r#"{"title":"Sea","type":"Video","file":"sea.mp4","tags":["Nature"]}"#,
        )
        .unwrap();
        let city = workshop(&other, "200");
        std::fs::write(
            city.join("project.json"),
            r#"{"title":"city","type":"web"}"#,
        )
        .unwrap();
        // A folder without a project and a video whose file is gone.
        workshop(&other, "300");
        let gone = workshop(&other, "400");
        std::fs::write(
            gone.join("project.json"),
            r#"{"title":"Gone","type":"video","file":"gone.mp4"}"#,
        )
        .unwrap();
        // Wallpaper Engine in the first library: its folder is listed once.
        let install = Install {
            exe: steam.join(r"steamapps\common\wallpaper_engine\wallpaper64.exe"),
        };
        let roots = library_roots(Some(&install), &[steam.clone(), other.clone()]);
        assert_eq!(roots.len(), 3, "{roots:?}");
        assert!(roots[2].ends_with(r"projects\myprojects"));
        let list = read_library(&roots);
        let titles: Vec<&str> = list.iter().map(|w| w.title.as_str()).collect();
        assert_eq!(titles, ["city", "Gone", "Sea"]);
        let sea = &list[2];
        assert_eq!((sea.id.as_str(), sea.kind.as_str()), ("100", "video"));
        assert!(sea.media.as_deref().is_some_and(|m| m.ends_with("sea.mp4")));
        assert_eq!(sea.tags, ["Nature"]);
        assert_eq!(list[1].media, None, "its file is gone");

        // Steam's own folder lists the other library (as Steam writes it:
        // its own included); a project saved with a byte-order mark.
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            steam.display().to_string().replace('\\', "\\\\"),
            other.display().to_string().replace('\\', "\\\\"),
        );
        std::fs::write(steam.join(r"steamapps\libraryfolders.vdf"), vdf).unwrap();
        std::fs::write(
            city.join("project.json"),
            "\u{feff}{\"title\":\"city\",\"type\":\"web\"}",
        )
        .unwrap();
        let libraries = steam_libraries_at(&steam);
        assert_eq!(libraries.len(), 3, "{libraries:?}");
        let list = read_library(&library_roots(None, &libraries));
        let titles: Vec<&str> = list.iter().map(|w| w.title.as_str()).collect();
        assert_eq!(titles, ["city", "Gone", "Sea"], "each once");
        assert_eq!(
            parse_config(&format!("\u{feff}{CONFIG}"), "tester"),
            parse_config(CONFIG, "tester"),
            "a marked config reads"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
