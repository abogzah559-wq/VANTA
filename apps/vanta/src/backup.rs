//! Backup and restore: every choice made in VANTA (the settings, the
//! taskbar and window looks, the bar's pins, the widgets panel, the to-do
//! list, the kits and themes taken from files, the app icons with their
//! pictures and shapes) in one file, to keep or to carry to another PC.
//!
//! The file is a zip with a manifest. What Windows had before VANTA is never
//! in it: that belongs to the PC. A restore is staged in a folder of its
//! own, VANTA starts again, and the fresh one moves the files in before
//! anything reads them, so the running app cannot write over them. What was
//! chosen before it is kept as a backup of its own ([`POINT`]), so a
//! restore can be undone.

use crate::desktop_icons::{Choice, Saved as AppLooks};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

/// The backup file's extension.
pub const EXTENSION: &str = "vanta";
const FORMAT: u32 = 1;
const APP: &str = "VANTA";

/// The files that hold choices. Only these names are ever written or read.
const FILES: &[&str] = &[
    "vanta-settings.json",
    "shell-mods.json",
    "kits.json",
    "taskbar-clock.json",
    "weather.json",
    "window-look.json",
    "window-snap.json",
    "accent.json",
    "apps-look.json",
    "dock.json",
    "app-icons.json",
    "bar-pins.json",
    "widgets.json",
    "island-todo.json",
    "microphone.json",
];
const SETTINGS: &str = "vanta-settings.json";
const APP_LOOKS: &str = "apps-look.json";
const APP_ICONS: &str = "app-icons.json";

/// A folder of files that belong to the choices, as VANTA keeps them:
/// only files of its extension, each at most so big.
struct Folder {
    name: &'static str,
    extension: &'static str,
    most_bytes: u64,
}

/// The pictures app icons are drawn from, and the kits and themes taken
/// from files.
const FOLDERS: &[Folder] = &[
    Folder {
        name: "app-images",
        extension: "png",
        most_bytes: MAX_PICTURE,
    },
    Folder {
        name: "kits",
        extension: "vantakit",
        most_bytes: vanta_core::kit::MOST_BYTES,
    },
    Folder {
        name: "themes",
        extension: vanta_core::theme::EXTENSION,
        // A theme's media and its manifest (`home::theme`).
        most_bytes: 516 << 20,
    },
];
/// The most files taken from one of them.
const MAX_FILES: usize = 600;

/// Inside the settings file, what is this PC's and no choice: what Windows
/// had before VANTA, whether VANTA starts with Windows (the task says so),
/// the icons drawn last, the version whose news were told. A restore keeps
/// this PC's own.
const THIS_PC: &[&str] = &[
    "desktopBackgroundBefore",
    "wallpaperEngineBefore",
    "gameProfileBefore",
    "autostartEnabled",
    "appLookDrawn",
    "lastSeenVersion",
];

/// In a staged restore, the files its backup would have held and did not:
/// nothing was chosen there, so nothing is after it.
const GONE: &str = "gone";

/// What was chosen before the last restore, as a backup.
const POINT: &str = "before-restore.vanta";

const PENDING: &str = "restore-pending";
const READY: &str = "ready";
const PICTURES: &str = "backup-pictures";
const MAX_JSON: u64 = 4 * 1024 * 1024;
const MAX_PICTURE: u64 = 24 * 1024 * 1024;
const MAX_PICTURES: usize = 300;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    app: String,
    format: u32,
    version: String,
    /// The day it was made, `2026-01-31`.
    made: String,
    /// The Windows profile folder it was made in (`C:\Users\name`): app
    /// icons are kept by shortcut path.
    profile: String,
    /// The files it holds when there are such choices: one it does not hold
    /// means nothing was chosen there (a backup from before this says
    /// nothing of the files it lacks).
    covers: Vec<String>,
    pictures: Vec<Picture>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Picture {
    /// Where it was on the PC the backup was made on.
    path: String,
    /// Its name in the zip's `pictures` folder.
    file: String,
}

/// What a backup holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub pictures: usize,
    /// The day it was made, `2026-01-31`.
    pub made: String,
    /// App icons wear looks, in it or on this PC: they are put on again.
    pub icons: bool,
}

/// A restore the last start took in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restored {
    /// The day its backup was made.
    pub made: String,
    /// 0.1.0's app looks came with it.
    pub looks: bool,
    /// App icons wear other looks with it.
    pub icons: bool,
    /// It can be undone: what was chosen before it is kept.
    pub undo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// Not a file VANTA made.
    NotABackup,
    /// Made by a newer VANTA.
    Newer,
    /// The disk said no.
    Disk,
}

impl Failed {
    pub fn text(self) -> &'static str {
        match self {
            Failed::NotABackup => "This file is not a VANTA backup.",
            Failed::Newer => "This backup was made by a newer VANTA. Update VANTA first.",
            Failed::Disk => "The file could not be read or written.",
        }
    }
}

fn disk<E>(_: E) -> Failed {
    Failed::Disk
}

/// Where the PC-specific parts of the work come from, so the packing can
/// be tried without a PC.
pub struct Env<'a> {
    /// VANTA's data folder.
    pub dir: &'a Path,
    /// This PC's profile folder.
    pub profile: &'a str,
    pub made: &'a str,
    /// A shape's SVG as kept here.
    pub shape: &'a dyn Fn(&str) -> Option<String>,
    /// Keeps a shape here.
    pub keep_shape: &'a dyn Fn(&str, &str) -> bool,
}

/// A safe extension for a picture's name in the zip.
fn extension(path: &Path) -> String {
    let e: String = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(5)
        .collect::<String>()
        .to_ascii_lowercase();
    if e.is_empty() {
        "png".to_owned()
    } else {
        e
    }
}

/// A picture's name as this module writes it: digits, a dot, a short
/// extension. Nothing else is taken out of a zip.
fn picture_name_ok(name: &str) -> bool {
    match name.split_once('.') {
        Some((n, e)) => {
            !n.is_empty()
                && n.len() <= 4
                && n.bytes().all(|b| b.is_ascii_digit())
                && (1..=5).contains(&e.len())
                && e.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        }
        None => false,
    }
}

/// A name of a file in one of [`FOLDERS`], as Windows takes one and
/// nothing that leads elsewhere: its folder's extension, no path.
fn file_name_ok(name: &str, extension: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let device = |s: &str| {
        let s = s.split('.').next().unwrap_or(s).trim_end();
        ["CON", "PRN", "AUX", "NUL"]
            .iter()
            .any(|d| s.eq_ignore_ascii_case(d))
            || (s.len() == 4
                && s.is_char_boundary(3)
                && ["COM", "LPT"]
                    .iter()
                    .any(|d| s[..3].eq_ignore_ascii_case(d)))
    };
    ext.eq_ignore_ascii_case(extension)
        && !stem.is_empty()
        && !stem.starts_with(['.', ' '])
        && name.chars().count() <= 200
        && !device(stem)
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

/// The files of `folder` under `dir`, by name.
fn files_of(dir: &Path, folder: &Folder) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir.join(folder.name)) else {
        return Vec::new();
    };
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            e.metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= folder.most_bytes)
        })
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| file_name_ok(name, folder.extension))
        .collect();
    files.sort();
    files.truncate(MAX_FILES);
    files
}

/// What app icons wear by the choices in `dir`, which is only read.
fn icons_in(dir: &Path) -> (vanta_core::app_look::AppLook, crate::app_choice::Choices) {
    let settings = std::fs::read(dir.join(SETTINGS))
        .ok()
        .and_then(|b| vanta_core::settings::read_settings(&b).ok())
        .unwrap_or_default();
    (
        settings.app_look.clamped(),
        crate::app_choice::Choices::load(dir),
    )
}

/// Whether the choice file `name`, read as `bytes`, dresses app icons.
fn dresses(name: &str, bytes: &[u8]) -> bool {
    use vanta_core::app_look::Look;
    match name {
        SETTINGS => vanta_core::settings::read_settings(bytes)
            .is_ok_and(|s| s.app_look.look != Look::Original),
        APP_ICONS => serde_json::from_slice::<crate::app_choice::Choices>(bytes)
            .is_ok_and(|c| !c.0.is_empty()),
        _ => false,
    }
}

/// The library shapes `icons` (`app-icons.json`) draws with.
fn shapes_of(icons: &[u8]) -> Vec<String> {
    use crate::app_choice::{Choice, Choices, Source};
    serde_json::from_slice::<Choices>(icons)
        .map(|c| c.0)
        .unwrap_or_default()
        .into_values()
        .filter_map(|c| match c {
            Choice::Styled(s) => match s.source {
                Source::Library(shape) => Some(shape.id),
                _ => None,
            },
            Choice::Own => None,
        })
        .collect()
}

/// Writes the backup.
pub fn pack<W: Write + Seek>(env: &Env, out: W) -> Result<Summary, Failed> {
    use zip::write::SimpleFileOptions;
    let small = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    // Pictures are packed already.
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(out);
    let mut summary = Summary {
        made: env.made.to_owned(),
        ..Summary::default()
    };
    let mut looks: Option<AppLooks> = None;
    let mut shapes: BTreeMap<String, String> = BTreeMap::new();
    let mut keep = |id: &str| {
        if !shapes.contains_key(id) {
            if let Some(svg) = (env.shape)(id) {
                shapes.insert(id.to_owned(), svg);
            }
        }
    };
    for name in FILES {
        let Ok(bytes) = std::fs::read(env.dir.join(name)) else {
            continue;
        };
        if serde_json::from_slice::<serde_json::Value>(&bytes).is_err() {
            continue;
        }
        if *name == APP_LOOKS {
            looks = serde_json::from_slice(&bytes).ok();
        }
        if *name == APP_ICONS {
            shapes_of(&bytes).iter().for_each(|id| keep(id));
        }
        summary.icons |= dresses(name, &bytes);
        zip.start_file(format!("settings/{name}"), small)
            .map_err(disk)?;
        zip.write_all(&bytes).map_err(disk)?;
        summary.files += 1;
    }
    let mut pictures: Vec<Picture> = Vec::new();
    for choice in looks.iter().flat_map(|l| l.apps.values()) {
        match choice {
            Choice::Picture(path) => {
                if pictures.len() >= MAX_PICTURES || pictures.iter().any(|p| &p.path == path) {
                    continue;
                }
                let from = Path::new(path);
                let fits =
                    std::fs::metadata(from).is_ok_and(|m| m.is_file() && m.len() <= MAX_PICTURE);
                let Some(bytes) = fits.then(|| std::fs::read(from).ok()).flatten() else {
                    continue;
                };
                let file = format!("{}.{}", pictures.len(), extension(from));
                zip.start_file(format!("pictures/{file}"), stored)
                    .map_err(disk)?;
                zip.write_all(&bytes).map_err(disk)?;
                pictures.push(Picture {
                    path: path.clone(),
                    file,
                });
            }
            Choice::Glyph(g) => keep(&g.icon),
            Choice::Follow | Choice::Look(_) => {}
        }
    }
    for folder in FOLDERS {
        for (name, path) in files_of(env.dir, folder) {
            let mut file = std::fs::File::open(path).map_err(disk)?;
            zip.start_file(format!("{}/{name}", folder.name), stored)
                .map_err(disk)?;
            std::io::copy(&mut file, &mut zip).map_err(disk)?;
        }
    }
    if !shapes.is_empty() {
        zip.start_file("shapes.json", small).map_err(disk)?;
        zip.write_all(&serde_json::to_vec(&shapes).map_err(disk)?)
            .map_err(disk)?;
    }
    summary.pictures = pictures.len();
    let manifest = Manifest {
        app: APP.to_owned(),
        format: FORMAT,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        made: env.made.to_owned(),
        profile: env.profile.to_owned(),
        covers: FILES.iter().map(|f| (*f).to_owned()).collect(),
        pictures,
    };
    zip.start_file("manifest.json", small).map_err(disk)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest).map_err(disk)?)
        .map_err(disk)?;
    zip.finish().map_err(disk)?;
    Ok(summary)
}

/// One entry of the zip, whole; `None` when it is not there or too big.
fn entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str, max: u64) -> Option<Vec<u8>> {
    let file = zip.by_name(name).ok()?;
    if file.size() > max {
        return None;
    }
    let mut bytes = Vec::new();
    // The size in a zip's index can lie: the read is capped too.
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

/// `key` with the profile folder it starts with swapped for this PC's.
fn rehome(key: &str, old: &str, new: &str) -> String {
    let old = old.trim_end_matches('\\');
    if old.is_empty() || key.len() <= old.len() || !key.is_char_boundary(old.len()) {
        return key.to_owned();
    }
    let (head, rest) = key.split_at(old.len());
    if head.eq_ignore_ascii_case(old) && rest.starts_with('\\') {
        format!("{}{rest}", new.trim_end_matches('\\'))
    } else {
        key.to_owned()
    }
}

/// A backup opened: its zip and what it says of itself.
fn opened<R: Read + Seek>(from: R) -> Result<(zip::ZipArchive<R>, Manifest), Failed> {
    let mut zip = zip::ZipArchive::new(from).map_err(|_| Failed::NotABackup)?;
    let manifest: Manifest = entry(&mut zip, "manifest.json", MAX_JSON)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or(Failed::NotABackup)?;
    if manifest.app != APP || manifest.format == 0 {
        return Err(Failed::NotABackup);
    }
    if manifest.format > FORMAT {
        return Err(Failed::Newer);
    }
    Ok((zip, manifest))
}

/// What the backup `from` holds, before it is restored; nothing is written.
pub fn look_into<R: Read + Seek>(from: R) -> Result<Summary, Failed> {
    let (mut zip, manifest) = opened(from)?;
    let mut summary = Summary {
        pictures: manifest.pictures.len().min(MAX_PICTURES),
        made: manifest.made,
        ..Summary::default()
    };
    for name in FILES {
        if let Some(bytes) = entry(&mut zip, &format!("settings/{name}"), MAX_JSON) {
            summary.files += 1;
            summary.icons |= dresses(name, &bytes);
        }
    }
    if summary.files == 0 {
        return Err(Failed::NotABackup);
    }
    Ok(summary)
}

/// Lays the files of `folder` out in `pending`.
fn lay_out<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    folder: &Folder,
    pending: &Path,
) -> Result<(), Failed> {
    let inside = format!("{}/", folder.name);
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| Some(n.ok()?.strip_prefix(&inside)?.to_owned()))
        .filter(|n| file_name_ok(n, folder.extension))
        .take(MAX_FILES)
        .collect();
    if names.is_empty() {
        return Ok(());
    }
    let to = pending.join(folder.name);
    std::fs::create_dir_all(&to).map_err(disk)?;
    for name in names {
        let Ok(file) = zip.by_name(&format!("{inside}{name}")) else {
            continue;
        };
        let to = to.join(&name);
        let mut out = std::fs::File::create(&to).map_err(disk)?;
        // The size in a zip's index can lie: the copy is capped.
        let copied = std::io::copy(&mut file.take(folder.most_bytes + 1), &mut out);
        drop(out);
        // Too big, or not what its index says: left out.
        if copied.is_ok_and(|n| n <= folder.most_bytes) {
            continue;
        }
        std::fs::remove_file(&to).map_err(disk)?;
    }
    Ok(())
}

/// Reads a backup and lays it out in the staging folder, ready for the
/// next start. Nothing VANTA uses is touched yet.
pub fn stage<R: Read + Seek>(env: &Env, from: R) -> Result<Summary, Failed> {
    let (mut zip, manifest) = opened(from)?;
    let pending = env.dir.join(PENDING);
    let _ = std::fs::remove_dir_all(&pending);
    std::fs::create_dir_all(pending.join("pictures")).map_err(disk)?;
    let mut summary = Summary {
        made: manifest.made.clone(),
        ..Summary::default()
    };
    // The pictures first: the app looks point at where they will be.
    let mut moved: BTreeMap<String, String> = BTreeMap::new();
    for p in manifest.pictures.iter().take(MAX_PICTURES) {
        if !picture_name_ok(&p.file) {
            continue;
        }
        let Some(bytes) = entry(&mut zip, &format!("pictures/{}", p.file), MAX_PICTURE) else {
            continue;
        };
        std::fs::write(pending.join("pictures").join(&p.file), bytes).map_err(disk)?;
        let home = env.dir.join(PICTURES).join(&p.file);
        moved.insert(p.path.clone(), home.display().to_string());
    }
    summary.pictures = moved.len();
    for name in FILES {
        let Some(bytes) = entry(&mut zip, &format!("settings/{name}"), MAX_JSON) else {
            continue;
        };
        let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let bytes = if *name == SETTINGS {
            let Some(map) = value.as_object_mut() else {
                continue;
            };
            let here: serde_json::Value = std::fs::read(env.dir.join(SETTINGS))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            for key in THIS_PC {
                match here.get(*key) {
                    Some(v) => map.insert((*key).to_owned(), v.clone()),
                    None => map.remove(*key),
                };
            }
            serde_json::to_vec_pretty(&value).map_err(disk)?
        } else if *name == APP_LOOKS {
            let Ok(mut looks) = serde_json::from_value::<AppLooks>(value) else {
                continue;
            };
            looks.apps = std::mem::take(&mut looks.apps)
                .into_iter()
                .map(|(key, choice)| {
                    let choice = match choice {
                        Choice::Picture(p) => Choice::Picture(moved.get(&p).cloned().unwrap_or(p)),
                        other => other,
                    };
                    (rehome(&key, &manifest.profile, env.profile), choice)
                })
                .collect();
            serde_json::to_vec_pretty(&looks).map_err(disk)?
        } else if *name == APP_ICONS {
            // An app of this account is known by its shortcut's path.
            let Some(map) = value.as_object_mut() else {
                continue;
            };
            let here: serde_json::Map<_, _> = std::mem::take(map)
                .into_iter()
                .map(|(key, v)| (rehome(&key, &manifest.profile, env.profile), v))
                .collect();
            serde_json::to_vec_pretty(&here).map_err(disk)?
        } else {
            bytes
        };
        summary.icons |= dresses(name, &bytes);
        std::fs::write(pending.join(name), bytes).map_err(disk)?;
        summary.files += 1;
    }
    for folder in FOLDERS {
        lay_out(&mut zip, folder, &pending)?;
    }
    for name in FILES {
        let covered = manifest.covers.iter().any(|c| c == name);
        if covered && zip.by_name(&format!("settings/{name}")).is_err() {
            let gone = pending.join(GONE);
            std::fs::create_dir_all(&gone)
                .and_then(|()| std::fs::write(gone.join(name), b""))
                .map_err(disk)?;
        }
    }
    if summary.files == 0 {
        let _ = std::fs::remove_dir_all(&pending);
        return Err(Failed::NotABackup);
    }
    if let Some(shapes) = entry(&mut zip, "shapes.json", MAX_JSON)
        .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
    {
        for (id, svg) in &shapes {
            (env.keep_shape)(id, svg);
        }
    }
    // Last: a folder without this was not finished and is never taken in.
    std::fs::write(pending.join(READY), &manifest.made).map_err(disk)?;
    Ok(summary)
}

/// Copies what a restore brought to its place and takes it out of what is
/// still to come in. What could not go in stays there for the next start.
fn take_in(from: &Path, to: &Path) -> bool {
    match std::fs::copy(from, to) {
        Ok(_) => {
            let _ = std::fs::remove_file(from);
            true
        }
        Err(e) => {
            crate::log::error("backup", &format!("{}: {e}", to.display()));
            false
        }
    }
}

/// At start, before anything reads its file: takes a staged restore in.
pub fn take_staged(dir: &Path) -> Option<Restored> {
    let pending = dir.join(PENDING);
    if !pending.join(READY).is_file() {
        // Half a restore (the PC went off in the middle): dropped.
        if pending.exists() {
            let _ = std::fs::remove_dir_all(&pending);
        }
        return None;
    }
    let mut restored = Restored {
        made: std::fs::read_to_string(pending.join(READY)).unwrap_or_default(),
        undo: dir.join(POINT).is_file(),
        ..Restored::default()
    };
    let icons = icons_in(dir);
    let mut all = true;
    for name in FILES {
        let from = pending.join(name);
        if from.is_file() {
            let came = take_in(&from, &dir.join(name));
            restored.looks |= came && *name == APP_LOOKS;
            all &= came;
        } else if pending.join(GONE).join(name).is_file() {
            let _ = std::fs::remove_file(dir.join(name));
            let _ = std::fs::remove_file(pending.join(GONE).join(name));
        }
    }
    restored.icons = icons_in(dir) != icons;
    for folder in FOLDERS {
        let home = dir.join(folder.name);
        for (name, from) in files_of(&pending, folder) {
            let _ = std::fs::create_dir_all(&home);
            // The same volume: a big theme is not copied twice.
            let to = home.join(name);
            if std::fs::rename(&from, &to).is_err() {
                all &= take_in(&from, &to);
            }
        }
    }
    if let Ok(pictures) = std::fs::read_dir(pending.join("pictures")) {
        let home = dir.join(PICTURES);
        let _ = std::fs::create_dir_all(&home);
        for p in pictures.flatten() {
            let name = p.file_name();
            if name.to_str().is_some_and(picture_name_ok) {
                all &= take_in(&p.path(), &home.join(name));
            }
        }
    }
    if all {
        let _ = std::fs::remove_dir_all(&pending);
    }
    Some(restored)
}

fn data_dir() -> Option<PathBuf> {
    vanta_core::paths::data_dir()
}

fn with_env<T>(dir: &Path, f: impl FnOnce(&Env) -> T) -> T {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let made = chrono::Local::now().format("%Y-%m-%d").to_string();
    f(&Env {
        dir,
        profile: &profile,
        made: &made,
        shape: &crate::iconify::kept_svg,
        keep_shape: &crate::iconify::keep_svg,
    })
}

/// The name a new backup is offered under.
pub fn file_name() -> String {
    format!(
        "VANTA-backup-{}.{EXTENSION}",
        chrono::Local::now().format("%Y-%m-%d")
    )
}

/// Writes this PC's backup to `to`; a file already there stays until the
/// new one is whole.
pub fn save_to(to: &Path) -> Result<Summary, Failed> {
    let dir = data_dir().ok_or(Failed::Disk)?;
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let file = std::fs::File::create(&part).map_err(disk)?;
    let done = with_env(&dir, |env| pack(env, file))
        .and_then(|made| std::fs::rename(&part, to).map(|()| made).map_err(disk));
    if done.is_err() {
        let _ = std::fs::remove_file(part);
    }
    done
}

/// Stages the backup at `from`; [`restart`] then takes it in.
pub fn stage_from(from: &Path) -> Result<Summary, Failed> {
    let dir = data_dir().ok_or(Failed::Disk)?;
    let file = std::fs::File::open(from).map_err(disk)?;
    with_env(&dir, |env| stage(env, std::io::BufReader::new(file)))
}

/// What the backup at `from` holds, before it is restored.
pub fn read_from(from: &Path) -> Result<Summary, Failed> {
    let file = std::fs::File::open(from).map_err(disk)?;
    let mut held = look_into(std::io::BufReader::new(file))?;
    if let Some(dir) = data_dir() {
        let (every, own) = icons_in(&dir);
        held.icons |= every.look != vanta_core::app_look::Look::Original || !own.0.is_empty();
    }
    Ok(held)
}

/// Stages the backup at `from`, which the next start takes in, and keeps
/// what is chosen now ([`POINT`]).
pub fn restore_from(from: &Path) -> Result<(), Failed> {
    let dir = data_dir().ok_or(Failed::Disk)?;
    // In this order: `from` may be the last one kept.
    stage_from(from)?;
    if let Err(e) = save_to(&dir.join(POINT)) {
        let _ = std::fs::remove_dir_all(dir.join(PENDING));
        return Err(e);
    }
    Ok(())
}

/// Stages what was chosen before the last restore: the next start takes it
/// in, and this cannot be undone in turn.
pub fn undo_restore() -> Result<(), Failed> {
    let dir = data_dir().ok_or(Failed::Disk)?;
    let point = dir.join(POINT);
    stage_from(&point)?;
    let _ = std::fs::remove_file(point);
    Ok(())
}

/// Starts this program again, once this one ends: what is staged goes in.
pub fn start_again() {
    start_after(&[]);
}

/// Starts this program with `args`, once this one ends.
pub fn start_after(args: &[String]) {
    let started = std::env::current_exe().and_then(|exe| {
        std::process::Command::new(exe)
            .args(args)
            .env(AFTER, std::process::id().to_string())
            .env_remove(TRY_RESTORE)
            .spawn()
    });
    if let Err(e) = started {
        crate::log::error("starting again", &e);
    }
}

/// A development build restores this file a few seconds after it starts,
/// and writes a backup to TZT_RIG_BACKUP_SAVE at start.
const TRY_RESTORE: &str = "TZT_RIG_BACKUP_RESTORE";

/// The variable a restarted VANTA finds the one before it in.
const AFTER: &str = "VANTA_AFTER";

/// At the very start: a VANTA started by [`restart`] waits for the one
/// before it to end, so it is the only one and reads what that one left.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn wait_for_the_one_before() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    let Some(pid) = std::env::var(AFTER)
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
    else {
        return;
    };
    std::env::remove_var(AFTER);
    // SAFETY: a process id; the handle is closed here. A process that has
    // already ended gives no handle, and there is nothing to wait for.
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, 15_000);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_for_the_one_before() {}

/// At start, right after VANTA knows it is the only one: a staged restore
/// goes in. What went in.
pub fn at_start() -> Option<Restored> {
    take_staged(&data_dir()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vanta-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn env<'a>(dir: &'a Path, profile: &'a str) -> Env<'a> {
        Env {
            dir,
            profile,
            made: "2026-12-05",
            shape: &|id| (id == "mdi:home").then(|| "<svg/>".to_owned()),
            keep_shape: &|_, _| true,
        }
    }

    fn looks(picture: &Path) -> AppLooks {
        let mut l = AppLooks::default();
        l.apps.insert(
            r"C:\Users\old\Desktop\Game.lnk".into(),
            Choice::Picture(picture.display().to_string()),
        );
        l.apps
            .insert(r"C:\Users\Public\Desktop\Shared.lnk".into(), Choice::Follow);
        l
    }

    #[test]
    fn a_backup_goes_round_to_another_pc() {
        let (a, b) = (folder("a"), folder("b"));
        let picture = a.join("mine.PNG");
        std::fs::write(&picture, b"picture").unwrap();
        std::fs::write(
            a.join(SETTINGS),
            br#"{"language":"ar","desktopBackgroundBefore":{"x":1}}"#,
        )
        .unwrap();
        std::fs::write(a.join("accent.json"), br#"{"mode":"Chosen"}"#).unwrap();
        std::fs::write(
            a.join(APP_LOOKS),
            serde_json::to_vec(&looks(&picture)).unwrap(),
        )
        .unwrap();
        // Never in a backup: it is the PC's.
        std::fs::write(a.join("accent-before.json"), b"{}").unwrap();
        std::fs::write(b.join(SETTINGS), br#"{"wallpaperEngineBefore":[]}"#).unwrap();

        let mut file = Cursor::new(Vec::new());
        let made = pack(&env(&a, r"C:\Users\old"), &mut file).unwrap();
        assert_eq!((made.files, made.pictures), (3, 1));

        file.set_position(0);
        let read = stage(&env(&b, r"C:\Users\new"), &mut file).unwrap();
        assert_eq!(read, made);
        // Staged only: nothing VANTA uses has changed yet.
        assert!(!b.join("accent.json").exists());
        assert_eq!(
            take_staged(&b),
            Some(Restored {
                made: "2026-12-05".into(),
                looks: true,
                ..Restored::default()
            })
        );
        assert!(!b.join(PENDING).exists());
        assert!(!b.join("accent-before.json").exists());
        assert_eq!(
            std::fs::read(b.join("accent.json")).unwrap(),
            br#"{"mode":"Chosen"}"#
        );
        let s: serde_json::Value =
            serde_json::from_slice(&std::fs::read(b.join(SETTINGS)).unwrap()).unwrap();
        assert_eq!(s["language"], "ar");
        // What Windows had before VANTA stays this PC's.
        assert!(s.get("desktopBackgroundBefore").is_none());
        assert!(s["wallpaperEngineBefore"].is_array());
        let l: AppLooks =
            serde_json::from_slice(&std::fs::read(b.join(APP_LOOKS)).unwrap()).unwrap();
        let home = b.join(PICTURES).join("0.png");
        assert_eq!(
            l.apps.get(r"C:\Users\new\Desktop\Game.lnk"),
            Some(&Choice::Picture(home.display().to_string()))
        );
        assert!(l.apps.contains_key(r"C:\Users\Public\Desktop\Shared.lnk"));
        assert_eq!(std::fs::read(home).unwrap(), b"picture");
        for d in [a, b] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// What is chosen in the new VANTA goes round too: the lists, the
    /// files taken in, the app icons' pictures and shapes.
    #[test]
    fn everything_chosen_since_goes_round() {
        let (a, b) = (folder("since-a"), folder("since-b"));
        let files = [
            ("bar-pins.json", "[\"x\"]"),
            ("widgets.json", "{\"notes\":\"milk\"}"),
            ("island-todo.json", "{\"rows\":[]}"),
            ("kits/My kit.vantakit", "{}"),
            ("kits/\u{637}\u{642}\u{645}.vantakit", "{}"),
            ("themes/waves.vantatheme", "theme"),
            ("app-images/00ff.png", "png"),
        ];
        std::fs::write(a.join(SETTINGS), "{\"autostartEnabled\":true}").unwrap();
        for (name, text) in files {
            let to = a.join(name);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, text).unwrap();
        }
        // Not VANTA's: left out.
        std::fs::write(a.join("kits").join("readme.txt"), "x").unwrap();
        let icons = r#"{"C:\\Users\\old\\Desktop\\Game.lnk":{"styled":{"source":{"library":{"id":"tabler:home"}}}},"shell:AppsFolder\\X!App":"own"}"#;
        std::fs::write(a.join(APP_ICONS), icons).unwrap();

        let kept = std::cell::RefCell::new(Vec::new());
        let mut file = Cursor::new(Vec::new());
        let made = pack(
            &Env {
                shape: &|id| Some(format!("<svg id='{id}'/>")),
                ..env(&a, r"C:\Users\old")
            },
            &mut file,
        )
        .unwrap();
        assert!(made.icons);
        file.set_position(0);
        assert_eq!(look_into(&mut file).unwrap(), made);
        file.set_position(0);
        let there = Env {
            keep_shape: &|id, _| {
                kept.borrow_mut().push(id.to_owned());
                true
            },
            ..env(&b, r"C:\Users\new")
        };
        assert_eq!(stage(&there, &mut file).unwrap(), made);
        assert_eq!(*kept.borrow(), ["tabler:home"]);
        std::fs::write(b.join(POINT), "before").unwrap();
        // Chosen here, and not there: nothing is chosen after it.
        std::fs::write(b.join("accent.json"), "{}").unwrap();
        let restored = take_staged(&b).unwrap();
        assert!(restored.icons && restored.undo && !restored.looks);
        for (name, text) in files {
            assert_eq!(
                std::fs::read_to_string(b.join(name)).unwrap(),
                text,
                "{name}"
            );
        }
        assert!(!b.join("kits").join("readme.txt").exists());
        assert!(!b.join("accent.json").exists());
        let icons = crate::app_choice::Choices::load(&b);
        assert!(icons.get(r"C:\Users\new\Desktop\Game.lnk").is_some());
        assert!(icons.get(r"shell:AppsFolder\X!App").is_some());
        // Whether VANTA starts with Windows is this PC's.
        let s = std::fs::read_to_string(b.join(SETTINGS)).unwrap();
        assert!(!s.contains("autostartEnabled"), "{s}");
        for d in [a, b] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_name_in_a_backup_leads_nowhere_else() {
        for good in [
            "a.vantakit",
            "My kit (2).VANTAKIT",
            "\u{637}\u{642}\u{645}.vantakit",
        ] {
            assert!(file_name_ok(good, "vantakit"), "{good}");
        }
        for bad in [
            "../a.vantakit",
            r"..\a.vantakit",
            r"C:\a.vantakit",
            "a:b.vantakit",
            ".vantakit",
            " a.vantakit",
            "..vantakit",
            "con.vantakit",
            "NUL.x.vantakit",
            "com1.vantakit",
            "a.exe",
            "a",
            "a.vantakit.exe",
            "a\nb.vantakit",
        ] {
            assert!(!file_name_ok(bad, "vantakit"), "{bad:?}");
        }
    }

    #[test]
    fn other_files_are_turned_away_and_change_nothing() {
        let d = folder("bad");
        let e = env(&d, r"C:\Users\me");
        assert_eq!(
            stage(&e, Cursor::new(b"not a zip".to_vec())),
            Err(Failed::NotABackup)
        );
        assert_eq!(
            look_into(Cursor::new(b"not a zip".to_vec())),
            Err(Failed::NotABackup)
        );
        let zip_with = |manifest: &str, files: &[(&str, &str)]| {
            let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("manifest.json", o).unwrap();
            z.write_all(manifest.as_bytes()).unwrap();
            for (name, text) in files {
                z.start_file(*name, o).unwrap();
                z.write_all(text.as_bytes()).unwrap();
            }
            let mut c = z.finish().unwrap();
            c.set_position(0);
            c
        };
        let ours = r#"{"app":"VANTA","format":1}"#;
        // Someone else's zip, a newer format, and one with nothing of ours.
        let other = zip_with(r#"{"app":"Other","format":1}"#, &[]);
        assert_eq!(stage(&e, other), Err(Failed::NotABackup));
        let newer = zip_with(r#"{"app":"VANTA","format":9}"#, &[]);
        assert_eq!(stage(&e, newer), Err(Failed::Newer));
        let stray = zip_with(
            ours,
            &[
                ("settings/../evil.json", "{}"),
                ("settings/tweaks-backup.json", "{}"),
                ("settings/accent.json", "not json"),
                ("kits/../evil.vantakit", "{}"),
                ("themes/evil.exe", "MZ"),
            ],
        );
        assert_eq!(stage(&e, stray), Err(Failed::NotABackup));
        assert!(!d.join(PENDING).exists());
        assert_eq!(take_staged(&d), None);
        // A restore that was never finished is dropped, not taken in.
        std::fs::create_dir_all(d.join(PENDING)).unwrap();
        std::fs::write(d.join(PENDING).join("accent.json"), b"{}").unwrap();
        assert_eq!(take_staged(&d), None);
        assert!(!d.join("accent.json").exists());
        assert!(!d.join(PENDING).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    /// A file another program holds: the rest comes in, and it is brought
    /// at the next start.
    #[test]
    fn what_could_not_come_in_waits_for_the_next_start() {
        let d = std::env::temp_dir().join(format!("vanta-backup-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let pending = d.join(PENDING);
        std::fs::create_dir_all(&pending).unwrap();
        let (one, other) = (FILES[0], FILES[1]);
        for name in [one, other, READY] {
            std::fs::write(pending.join(name), b"{}").unwrap();
        }
        // A folder in the place of the first.
        std::fs::create_dir_all(d.join(one)).unwrap();
        assert!(take_staged(&d).is_some());
        assert!(d.join(other).is_file());
        assert!(pending.join(one).is_file() && !pending.join(other).exists());
        std::fs::remove_dir_all(d.join(one)).unwrap();
        assert!(take_staged(&d).is_some());
        assert!(d.join(one).is_file() && !pending.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_the_profile_folder_at_the_start_is_swapped() {
        let (old, new) = (r"C:\Users\old", r"D:\Home\new\");
        assert_eq!(
            rehome(r"c:\users\OLD\Desktop\A.lnk", old, new),
            r"D:\Home\new\Desktop\A.lnk"
        );
        assert_eq!(
            rehome(r"C:\Users\older\A.lnk", old, new),
            r"C:\Users\older\A.lnk"
        );
        assert_eq!(rehome(r"C:\Users\old", old, new), r"C:\Users\old");
        assert_eq!(rehome(r"E:\A.lnk", "", new), r"E:\A.lnk");
    }

    #[test]
    fn picture_names_from_a_zip_are_ours_or_nothing() {
        assert!(picture_name_ok("0.png"));
        assert!(picture_name_ok("12.ico"));
        for bad in [
            "a.png",
            "1.PNG",
            "1",
            "..\\1.png",
            "1.png.exe",
            "1.",
            "12345.png",
        ] {
            assert!(!picture_name_ok(bad), "{bad}");
        }
        assert_eq!(extension(Path::new(r"C:\x\a.JPeG")), "jpeg");
        assert_eq!(extension(Path::new(r"C:\x\a")), "png");
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Whatever a file is called, the name its picture gets in the zip
        /// is one the reading side takes.
        #[test]
        fn every_name_written_is_a_name_read(n in 0usize..MAX_PICTURES, path in "\\PC{0,24}") {
            let name = format!("{n}.{}", extension(Path::new(&path)));
            proptest::prop_assert!(picture_name_ok(&name), "{name}");
        }

        /// No text makes the profile swap fail, and a path outside the old
        /// profile comes back as it was.
        #[test]
        fn the_profile_swap_takes_any_text(key in "\\PC{0,40}", old in "\\PC{0,20}", new in "\\PC{0,20}") {
            let out = rehome(&key, &old, &new);
            let under = old.trim_end_matches('\\');
            let inside = !under.is_empty()
                && key.len() > under.len()
                && key.is_char_boundary(under.len())
                && key[..under.len()].eq_ignore_ascii_case(under)
                && key[under.len()..].starts_with('\\');
            if inside {
                proptest::prop_assert!(out.starts_with(new.trim_end_matches('\\')));
                proptest::prop_assert!(out.ends_with(&key[under.len()..]));
            } else {
                proptest::prop_assert_eq!(out, key);
            }
        }

        /// A shortcut under the old profile lands under the new one and
        /// goes back to where it was.
        #[test]
        fn a_shortcut_goes_to_the_new_profile_and_back(
            old in "[A-Z]:\\\\Users\\\\[a-z]{1,8}",
            new in "[A-Z]:\\\\Home\\\\[a-z]{1,8}",
            rest in "(\\\\[A-Za-z0-9 ]{1,8}){1,3}\\.lnk",
        ) {
            let key = format!("{old}{rest}");
            let there = rehome(&key, &old, &new);
            proptest::prop_assert_eq!(&there, &format!("{new}{rest}"));
            proptest::prop_assert_eq!(rehome(&there, &new, &old), key);
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

        /// Any choices kept in the plain files come out of a backup exactly
        /// as they went in.
        #[test]
        fn plain_files_come_back_byte_for_byte(
            texts in proptest::collection::btree_map(0usize..FILES.len(), "[ -~\\PC]{0,40}", 1..5),
            case in 0u32..u32::MAX,
        ) {
            let (a, b) = (folder(&format!("pa{case}")), folder(&format!("pb{case}")));
            let mut wrote = Vec::new();
            for (i, text) in &texts {
                let name = FILES[*i];
                if [SETTINGS, APP_LOOKS, APP_ICONS].contains(&name) {
                    continue;
                }
                let bytes = serde_json::to_vec(&serde_json::json!({ "text": text, "n": i })).unwrap();
                std::fs::write(a.join(name), &bytes).unwrap();
                wrote.push((name, bytes));
            }
            let mut file = Cursor::new(Vec::new());
            let made = pack(&env(&a, r"C:\Users\old"), &mut file).unwrap();
            proptest::prop_assert_eq!(made.files, wrote.len());
            file.set_position(0);
            let read = stage(&env(&b, r"C:\Users\new"), &mut file);
            if wrote.is_empty() {
                proptest::prop_assert_eq!(read, Err(Failed::NotABackup));
                proptest::prop_assert!(!b.join(PENDING).exists());
            } else {
                proptest::prop_assert_eq!(read, Ok(made));
                proptest::prop_assert!(take_staged(&b).is_some_and(|r| !r.looks && !r.icons));
                for (name, bytes) in &wrote {
                    proptest::prop_assert_eq!(&std::fs::read(b.join(name)).unwrap(), bytes);
                }
            }
            for d in [a, b] {
                let _ = std::fs::remove_dir_all(d);
            }
        }
    }
}
