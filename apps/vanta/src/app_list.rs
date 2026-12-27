//! The apps the user sees (`07` P1.1): on the desktop (theirs and
//! everyone's, and the desktop's own icons such as the Recycle Bin),
//! pinned to the taskbar, in the Start menu (its shortcuts and the Store's
//! apps), and the games Steam and Epic installed. Each app once, with
//! every shortcut that shows it; named as the VANTA bar names it, so a
//! look given here is the look the bar draws (`04` S1.4).
//!
//! An app whose icon cannot be changed says why ([`Fixed`]); none is left
//! out.

use std::path::{Path, PathBuf};

/// Where an app is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub desktop: bool,
    pub taskbar: bool,
    pub start: bool,
}

/// A place a shortcut lies in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Desktop,
    Taskbar,
    Start,
}

/// What an app is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program, started by a shortcut or lying on the desktop.
    Program,
    /// An app from the Store or another package.
    Packaged,
    /// A shortcut to an address, a document or a folder.
    Link,
    Game(Launcher),
    /// One of the desktop's own icons: This PC, the Recycle Bin…
    Desktop,
}

/// The launcher a game came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launcher {
    Steam,
    Epic,
}

/// Why an app's icon cannot be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// A program file lying on the desktop shows the icon inside it; only
    /// a shortcut's icon can change.
    ProgramFile,
}

/// A file that shows an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub path: PathBuf,
    pub place: Place,
    /// Everyone's: changing it asks for the rights to.
    pub shared: bool,
}

/// One app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// As the VANTA bar names it: a program's path in lower case,
    /// `shell:AppsFolder\<id>` for a packaged app; `steam:<id>` and
    /// `epic:<name>` for games; `desktop:{class}` for the desktop's own
    /// icons; otherwise its address or its shortcut's path, lower case.
    pub id: String,
    /// As the user sees it: its shortcut's name, else the name Windows or
    /// the launcher gives it.
    pub name: String,
    pub kind: Kind,
    pub seen: Seen,
    pub shortcuts: Vec<Shortcut>,
    /// The program that runs it, lower case, when known: the bar knows a
    /// running game by it.
    pub program: Option<String>,
    /// The address its launcher starts it with (a game).
    pub launch: Option<String>,
    pub fixed: Option<Fixed>,
}

/// The parsing name of what shows `app`, for its icon as Windows shows
/// it now: its first shortcut, else the app itself.
pub fn icon_source(app: &App) -> Option<String> {
    if let Some(s) = app.shortcuts.first() {
        return Some(s.path.to_string_lossy().into_owned());
    }
    match app.kind {
        Kind::Packaged => Some(app.id.clone()),
        Kind::Desktop => app.id.strip_prefix("desktop:").map(|c| format!("::{c}")),
        _ => app.program.clone(),
    }
}

/// The folders and lists read.
#[derive(Clone, Debug, Default)]
pub struct Folders {
    /// Desktops, each with whether it is everyone's.
    pub desktops: Vec<(PathBuf, bool)>,
    /// Where the taskbar's pins are kept.
    pub taskbar: Option<PathBuf>,
    /// Start menus, read with their folders, each with whether it is
    /// everyone's.
    pub starts: Vec<(PathBuf, bool)>,
    /// Steam's folder.
    pub steam: Option<PathBuf>,
    /// Where Epic keeps its games' manifests.
    pub epic: Option<PathBuf>,
    /// Windows' list of apps: its packaged apps are in Start.
    pub packaged: bool,
    /// The desktop's own icons that show.
    pub desktop_icons: bool,
}

/// Start menu entries that are not apps: what removes, explains or links
/// (0.1.0's list).
fn start_menu_noise(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "uninstall",
        "remove ",
        "readme",
        "read me",
        "help",
        "manual",
        "license",
        "website",
        "web site",
        "documentation",
        "release notes",
        "changelog",
        "report a ",
        "support",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// A file's extension, lower case.
fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// The shortcuts (and, with `programs`, program files) in `dir`, with
/// `deep` in its folders too, in name order; hidden files left out.
fn files_in(dir: &Path, deep: bool, programs: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut here: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| !hidden(&e.path()))
        .map(|e| e.path())
        .collect();
    here.sort();
    for p in here {
        if p.is_dir() {
            if deep {
                files_in(&p, deep, programs, out);
            }
            continue;
        }
        let ext = extension(&p);
        if ext == "lnk" || ext == "url" || (programs && ext == "exe") {
            out.push(p);
        }
    }
}

/// Whether Windows hides `path` (hidden or system, as `desktop.ini`).
#[cfg(windows)]
fn hidden(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & (HIDDEN | SYSTEM) != 0)
}

#[cfg(not(windows))]
fn hidden(_path: &Path) -> bool {
    false
}

/// A file's name without its extension.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The value of `key=` in an internet shortcut's text.
fn url_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().to_owned())
    })
}

/// The game an address starts: `steam://rungameid/<id>` (or
/// `steam://run/<id>`), or Epic's `com.epicgames.launcher://apps/…:<name>`.
#[must_use]
pub fn game_of(url: &str) -> Option<(Launcher, String)> {
    let lower = url.to_lowercase();
    for prefix in ["steam://rungameid/", "steam://run/"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
            // Ids too big for a game are Steam's shortcuts to other programs.
            return id
                .parse::<u32>()
                .ok()
                .map(|n| (Launcher::Steam, n.to_string()));
        }
    }
    let rest = url.strip_prefix("com.epicgames.launcher://apps/")?;
    let rest = rest.split(['?', '&']).next()?;
    let rest = rest.replace("%3A", ":").replace("%3a", ":");
    let name = rest.rsplit(':').next()?.trim();
    (!name.is_empty()).then(|| (Launcher::Epic, name.to_owned()))
}

/// The id of a game.
fn game_id(launcher: Launcher, name: &str) -> String {
    match launcher {
        Launcher::Steam => format!("steam:{name}"),
        Launcher::Epic => format!("epic:{}", name.to_lowercase()),
    }
}

/// What `path` shows: its id, kind and program. COM is initialized.
fn identify(path: &Path) -> (String, Kind, Option<String>, Option<Fixed>) {
    let lower = path.to_string_lossy().to_lowercase();
    match extension(path).as_str() {
        "exe" => (
            lower.clone(),
            Kind::Program,
            Some(lower),
            Some(Fixed::ProgramFile),
        ),
        "url" => {
            let bytes = std::fs::read(path).unwrap_or_default();
            let text = vanta_core::ledger::windows::url::text(&bytes);
            match url_value(&text, "URL") {
                Some(url) => match game_of(&url) {
                    Some((launcher, name)) => {
                        (game_id(launcher, &name), Kind::Game(launcher), None, None)
                    }
                    None => (url.to_lowercase(), Kind::Link, None, None),
                },
                None => (lower, Kind::Link, None, None),
            }
        }
        _ => link_identity(path, lower),
    }
}

#[cfg(windows)]
fn link_identity(path: &Path, lower: String) -> (String, Kind, Option<String>, Option<Fixed>) {
    let Some(id) = vanta_shell::pins::link_app(path) else {
        return (lower, Kind::Link, None, None);
    };
    if id.to_lowercase().starts_with("shell:appsfolder\\") {
        return (id, Kind::Packaged, None, None);
    }
    if id.ends_with(".exe") {
        return (id.clone(), Kind::Program, Some(id), None);
    }
    (id, Kind::Link, None, None)
}

#[cfg(not(windows))]
fn link_identity(_path: &Path, lower: String) -> (String, Kind, Option<String>, Option<Fixed>) {
    (lower, Kind::Link, None, None)
}

/// The apps `folders` show, each once, by name.
#[must_use]
pub fn scan(folders: &Folders) -> Vec<App> {
    #[cfg(windows)]
    let _com = crate::desktop_icons::Com::new();
    let mut apps: Vec<App> = Vec::new();
    let add = |apps: &mut Vec<App>, path: PathBuf, place: Place, shared: bool| {
        let (id, kind, program, fixed) = identify(&path);
        let shortcut = Shortcut {
            path: path.clone(),
            place,
            shared,
        };
        match apps.iter_mut().find(|a| a.id == id) {
            Some(app) => {
                see(&mut app.seen, place);
                if app.program.is_none() {
                    app.program = program;
                }
                app.shortcuts.push(shortcut);
            }
            None => {
                let mut seen = Seen::default();
                see(&mut seen, place);
                apps.push(App {
                    id,
                    name: stem(&path),
                    kind,
                    seen,
                    shortcuts: vec![shortcut],
                    program,
                    launch: None,
                    fixed,
                });
            }
        }
    };
    for (dir, shared) in &folders.desktops {
        let mut files = Vec::new();
        files_in(dir, false, true, &mut files);
        for f in files {
            add(&mut apps, f, Place::Desktop, *shared);
        }
    }
    if let Some(dir) = &folders.taskbar {
        let mut files = Vec::new();
        files_in(dir, false, false, &mut files);
        for f in files {
            add(&mut apps, f, Place::Taskbar, false);
        }
    }
    for (dir, shared) in &folders.starts {
        let mut files = Vec::new();
        files_in(dir, true, false, &mut files);
        for f in files.into_iter().filter(|f| !start_menu_noise(&stem(f))) {
            add(&mut apps, f, Place::Start, *shared);
        }
    }
    if folders.packaged {
        for p in packaged() {
            let id = format!("shell:AppsFolder\\{}", p.id);
            match apps.iter_mut().find(|a| a.id.eq_ignore_ascii_case(&id)) {
                Some(app) => app.seen.start = true,
                None => apps.push(App {
                    id,
                    name: p.name,
                    kind: Kind::Packaged,
                    seen: Seen {
                        start: true,
                        ..Seen::default()
                    },
                    shortcuts: Vec::new(),
                    program: None,
                    launch: None,
                    fixed: None,
                }),
            }
        }
    }
    if let Some(steam) = &folders.steam {
        for (id, name, program) in crate::steam_icons::installed(steam) {
            game(&mut apps, Launcher::Steam, &id.to_string(), name, program);
        }
    }
    if let Some(dir) = &folders.epic {
        for (name, shown, program) in epic_games(dir) {
            game(&mut apps, Launcher::Epic, &name, shown, program);
        }
    }
    if folders.desktop_icons {
        for (class, name) in desktop_icons() {
            apps.push(App {
                id: format!("desktop:{class}"),
                name,
                kind: Kind::Desktop,
                seen: Seen {
                    desktop: true,
                    ..Seen::default()
                },
                shortcuts: Vec::new(),
                program: None,
                launch: None,
                fixed: None,
            });
        }
    }
    apps.sort_by_cached_key(|a| (a.name.to_lowercase(), a.id.clone()));
    apps
}

/// `place` added to where an app is seen.
fn see(seen: &mut Seen, place: Place) {
    match place {
        Place::Desktop => seen.desktop = true,
        Place::Taskbar => seen.taskbar = true,
        Place::Start => seen.start = true,
    }
}

/// An installed game merged into `apps`: its shortcuts (found by their
/// address) keep their names; it gains its launcher's name and program.
fn game(
    apps: &mut Vec<App>,
    launcher: Launcher,
    name: &str,
    shown: String,
    program: Option<PathBuf>,
) {
    let id = game_id(launcher, name);
    let program = program.map(|p| p.to_string_lossy().to_lowercase());
    let launch = match launcher {
        Launcher::Steam => format!("steam://rungameid/{name}"),
        Launcher::Epic => {
            format!("com.epicgames.launcher://apps/{name}?action=launch&silent=true")
        }
    };
    match apps.iter_mut().find(|a| a.id == id) {
        Some(app) => {
            if app.program.is_none() {
                app.program = program;
            }
            if app.launch.is_none() {
                app.launch = Some(launch);
            }
        }
        None => apps.push(App {
            id,
            name: shown,
            kind: Kind::Game(launcher),
            seen: Seen::default(),
            shortcuts: Vec::new(),
            program,
            launch: Some(launch),
            fixed: None,
        }),
    }
}

/// The games Epic installed: (its name, the name shown, its program),
/// from the manifests (`*.item`, JSON) in `dir`.
#[must_use]
pub fn epic_games(dir: &Path) -> Vec<(String, String, Option<PathBuf>)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if extension(&p) != "item" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let text_of = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
        let (Some(name), Some(shown)) = (text_of("AppName"), text_of("DisplayName")) else {
            continue;
        };
        let program = text_of("InstallLocation")
            .zip(text_of("LaunchExecutable"))
            .map(|(dir, exe)| Path::new(&dir).join(exe));
        out.push((name, shown, program));
    }
    out.sort();
    out
}

/// The Store's (and other packages') apps in Windows' list of apps.
#[cfg(windows)]
fn packaged() -> Vec<crate::store_apps::Packaged> {
    crate::store_apps::list()
        .into_iter()
        .filter(|p| crate::store_apps::is_packaged(&p.id))
        .collect()
}

#[cfg(not(windows))]
fn packaged() -> Vec<crate::store_apps::Packaged> {
    Vec::new()
}

/// The desktop's own icons (class, Windows' name for it), in Windows'
/// order: This PC, the user's files, Network, the Recycle Bin, Control
/// Panel.
pub const DESKTOP_ICONS: [&str; 5] = [
    "{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
    "{59031a47-3f72-44a7-89c5-5595fe6b30ee}",
    "{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}",
    "{645FF040-5081-101B-9F08-00AA002F954E}",
    "{5399E694-6CE5-4D6C-8FCE-1D8870FDCBA0}",
];

/// The Recycle Bin, the one shown when nothing says otherwise.
pub const RECYCLE_BIN: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";

/// Whether the desktop shows icon `class`: `HideDesktopIcons` says 0, or
/// it says nothing and it is the Recycle Bin.
#[must_use]
pub fn desktop_icon_shown(hide: Option<u32>, class: &str) -> bool {
    match hide {
        Some(v) => v == 0,
        None => class.eq_ignore_ascii_case(RECYCLE_BIN),
    }
}

/// The desktop's own icons that show, with Windows' names for them.
#[cfg(windows)]
fn desktop_icons() -> Vec<(String, String)> {
    const KEY: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
    let hide = |class: &str| hkcu_dword(KEY, class);
    DESKTOP_ICONS
        .iter()
        .filter(|c| desktop_icon_shown(hide(c), c))
        .filter_map(|c| Some(((*c).to_owned(), desktop_icon_name(c)?)))
        .collect()
}

/// Windows' name for desktop icon `class` (`{…}`), in its language. COM
/// is initialized.
// `allow(unsafe_code)`: the shell's names are read with COM calls.
#[cfg(windows)]
#[allow(unsafe_code)]
#[must_use]
pub fn desktop_icon_name(class: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    // SAFETY: the name lives through the call; the item's display name is
    // freed once read.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(format!("::{class}")), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// A number in the user's registry, read only.
// `allow(unsafe_code)`: a Win32 call with no safe wrapper.
#[cfg(windows)]
#[allow(unsafe_code)]
fn hkcu_dword(key: &str, value: &str) -> Option<u32> {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` and `size` live for the call and match the type asked.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(data)
}

#[cfg(not(windows))]
fn desktop_icons() -> Vec<(String, String)> {
    Vec::new()
}

impl Folders {
    /// This PC's: both desktops, the taskbar's pins, both Start menus,
    /// Windows' apps, Steam, Epic and the desktop's own icons.
    #[cfg(windows)]
    #[must_use]
    pub fn this_pc() -> Self {
        use crate::desktop_icons::known_folder;
        use windows::Win32::UI::Shell::{
            FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop,
        };
        let mut desktops = Vec::new();
        let mut starts = Vec::new();
        if let Some(d) = known_folder(&FOLDERID_Desktop) {
            desktops.push((d, false));
        }
        if let Some(d) = known_folder(&FOLDERID_PublicDesktop) {
            desktops.push((d, true));
        }
        if let Some(d) = known_folder(&FOLDERID_Programs) {
            starts.push((d, false));
        }
        if let Some(d) = known_folder(&FOLDERID_CommonPrograms) {
            starts.push((d, true));
        }
        let taskbar = std::env::var_os("APPDATA").map(|a| {
            Path::new(&a).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
        });
        let epic = std::env::var_os("ProgramData")
            .map(|p| Path::new(&p).join(r"Epic\EpicGamesLauncher\Data\Manifests"));
        Self {
            desktops,
            taskbar,
            starts,
            steam: crate::steam_icons::steam_dir(),
            epic,
            packaged: true,
            desktop_icons: true,
        }
    }
}

#[cfg(test)]
#[path = "app_list/tests.rs"]
mod tests;
