//! Giving an app its look (`07` P1.7).
//!
//! The look's icon is written once to `%LOCALAPPDATA%\VANTA\icons`, under
//! a name made from the app and the look ([`icon_file`]): the same app
//! with the same look always has the same file, another look another
//! file. Every shortcut that shows the app (on the desktops, in Start,
//! pinned to the taskbar, kept by the VANTA bar) then points at it through
//! the ledger (`01` §7), which keeps where each pointed before: restoring
//! puts each back. A made icon is deleted only once no shortcut and no
//! record of the ledger points at it ([`sweep`]), so a shortcut never
//! points at a deleted file. Windows draws such a shortcut, and the
//! taskbar button of the app it opened, as a blank page: 0.1.0's white
//! document, which wrote a new file at each change and deleted the one
//! before at once, while shortcuts it had not rewritten still pointed at
//! it.
//!
//! An app given a look of its own with no shortcut of its own on the
//! desktop gets one there, made and taken back through the ledger (a look
//! for every app makes none, [`apply_all`]): a packaged app's goes to
//! `shell:AppsFolder\<id>`, a game's to its launcher's address. The
//! desktop's own icons (This PC, the Recycle Bin…) take theirs from the
//! user's `CLSID\{class}\DefaultIcon` values, where Windows keeps the icon
//! its Desktop Icon Settings choose.
//!
//! Once changed, each item is drawn again (`SHChangeNotify` on its item),
//! and Windows' taskbar and Start are told (`icons_shown`); Explorer is not
//! restarted. The VANTA bar draws the look itself
//! (`home::bar_looks`).
#![allow(unsafe_code)] // Win32 COM below.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vanta_core::ledger::{self, Change, Hive, Ledger, System, Target, Value};

use crate::app_list::{App, Folders, Kind, RECYCLE_BIN};
use crate::desktop_icons::{wide, Com};

/// Where giving looks reads and writes.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// VANTA's data folder: the ledger's.
    pub data: PathBuf,
    /// Where the looks' icons are written.
    pub icons: PathBuf,
    /// The shortcuts the VANTA bar keeps for its pins.
    pub kept: PathBuf,
    /// The user's desktop, for an app's own shortcut when it has none.
    pub desktop: PathBuf,
}

impl Dirs {
    /// This PC's: `%APPDATA%\com.vanta.app`, `%LOCALAPPDATA%\VANTA\icons`,
    /// its `pins`, the user's desktop.
    #[must_use]
    pub fn this_pc() -> Option<Dirs> {
        use windows::Win32::UI::Shell::FOLDERID_Desktop;
        let data = vanta_core::paths::data_dir()?;
        Some(Dirs {
            icons: vanta_core::paths::local_dir()?.join("icons"),
            kept: data.join("pins"),
            desktop: crate::desktop_icons::known_folder(&FOLDERID_Desktop)?,
            data,
        })
    }
}

/// The ledger's source for `app`'s look on its own shortcuts.
#[must_use]
pub fn source(app: &App) -> String {
    format!("app-icon:{}", app.id)
}

/// The ledger's source for `app`'s look on the shortcuts every user
/// shares, which need an administrator's rights: kept apart, so that the
/// user's own take the look when those rights are not given.
#[must_use]
pub fn shared_source(app: &App) -> String {
    format!("app-icon-shared:{}", app.id)
}

/// Whether `source` is an app's look: `Some(true)` on the shortcuts every
/// user shares.
#[must_use]
pub fn is_look(source: &str) -> Option<bool> {
    if source.starts_with("app-icon-shared:") {
        Some(true)
    } else if source.starts_with("app-icon:") {
        Some(false)
    } else {
        None
    }
}

/// The name, as the user sees it, of the app whose look changed `target`:
/// its shortcut's, or Windows' name for a desktop icon. COM is
/// initialized.
#[must_use]
pub fn app_name(target: &Target) -> Option<String> {
    match target {
        Target::ShortcutIcon { path } | Target::File { path } => {
            path.file_stem().map(|s| s.to_string_lossy().into_owned())
        }
        Target::Registry { key, .. } => crate::app_list::desktop_icon_name(class_of(key)?),
        _ => None,
    }
}

/// The desktop icon whose picture `key` holds.
fn class_of(key: &str) -> Option<&str> {
    key.strip_prefix(CLSID_ICONS)?
        .strip_prefix('\\')?
        .split('\\')
        .next()
}

/// After the ledger took looks back ("What VANTA changed"): has each of
/// `targets` drawn again and deletes the icons nothing points at any more.
/// The caller holds the ledger's lock. Blocks.
pub fn taken_back(data: &Path, targets: &[Target]) {
    if targets.is_empty() {
        return;
    }
    refresh(targets);
    if let (Some(dirs), Ok(book)) = (
        Dirs::this_pc(),
        Ledger::open(data, &vanta_core::ledger::windows::Windows),
    ) {
        sweep_after(&dirs, &Folders::this_pc(), &book, targets);
    }
}

/// What giving an app a look changes.
#[derive(Debug, Default)]
pub struct Changes {
    /// The user's own: their shortcuts, the shortcut made for the app,
    /// their registry values.
    pub own: Vec<Change>,
    /// The shortcuts every user shares.
    pub shared: Vec<Change>,
}

/// What [`apply`] did.
#[derive(Debug)]
pub struct Applied {
    /// The look's icon.
    pub icon: PathBuf,
    /// Why the shortcuts every user shares kept their icons, when they
    /// did (the rights to change them were not given).
    pub shared_kept: Option<String>,
}

/// The hexadecimal digits of a made icon's name.
const NAME: usize = 16;

/// The file of `app`'s icon with `look` (a text that names the look and
/// everything it is made from): the same for the same two, in `icons`.
#[must_use]
pub fn icon_file(icons: &Path, app: &App, look: &str) -> PathBuf {
    let hash = crate::elevated::sha256(format!("{}\n{look}", app.id).as_bytes());
    let name: String = hash[..NAME / 2]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    icons.join(format!("{name}.ico"))
}

/// Whether `path` is named as [`icon_file`] names them. 0.1.0's files in
/// the same folder (`<16 digits>-<time>.ico`) are not.
#[must_use]
pub fn is_made(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower
        .strip_suffix(".ico")
        .is_some_and(|stem| stem.len() == NAME && stem.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Where the user's choice of a desktop icon's picture is kept.
const CLSID_ICONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID";

/// The values that hold the picture of desktop icon `class`. The Recycle
/// Bin's has one for empty and one for full, which Explorer copies into
/// the first as the bin fills and empties.
fn desktop_values(class: &str) -> Vec<Target> {
    let names: &[&str] = if class.eq_ignore_ascii_case(RECYCLE_BIN) {
        &["", "empty", "full"]
    } else {
        &[""]
    };
    names
        .iter()
        .map(|name| Target::Registry {
            hive: Hive::User,
            key: format!(r"{CLSID_ICONS}\{class}\DefaultIcon"),
            name: (*name).to_owned(),
        })
        .collect()
}

/// Where `app` shows its icon, as the ledger names those places: its
/// shortcuts' icons, or a desktop icon's values.
pub fn targets_of(app: &App) -> Vec<Target> {
    if let Some(class) = app.id.strip_prefix("desktop:") {
        return desktop_values(class);
    }
    app.shortcuts
        .iter()
        .map(|s| Target::ShortcutIcon {
            path: s.path.clone(),
        })
        .collect()
}

/// Whether a look for every app has somewhere to show `app` (`07` P1.6,
/// which makes no shortcut): a desktop icon, a shortcut, or one the VANTA
/// bar keeps.
#[must_use]
pub fn has_place(app: &App, dirs: &Dirs) -> bool {
    app.fixed.is_none()
        && (app.id.starts_with("desktop:")
            || app.shortcuts.iter().any(|s| is_shortcut(&s.path))
            || !kept_for(app, &dirs.kept).is_empty())
}

/// Whether `path` is a shortcut whose icon a look can change.
fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}

/// The shortcuts the VANTA bar keeps (`kept`) that open `app`.
fn kept_for(app: &App, kept: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(kept) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_shortcut(p))
        .filter(|p| {
            vanta_shell::pins::link_app(p).is_some_and(|id| id.eq_ignore_ascii_case(&app.id))
        })
        .collect();
    out.sort();
    out
}

/// The shortcut `source` made on the desktop, as the ledger has it.
fn made_shortcut(ledger: &Ledger, source: &str) -> Option<PathBuf> {
    ledger
        .entries()
        .iter()
        .filter(|e| e.source == source)
        .find_map(|e| match &e.target {
            Target::File { path } => Some(path.clone()),
            _ => None,
        })
}

/// What giving `app` the icon `ico` changes. `made`: the shortcut an
/// earlier look made for it on the desktop.
pub fn changes(
    app: &App,
    ico: &Path,
    dirs: &Dirs,
    made: Option<&Path>,
    make: bool,
) -> Result<Changes, String> {
    if app.fixed.is_some() {
        return Err(format!("{}: its icon cannot change", app.name));
    }
    let _com = Com::new();
    let file = ico.to_string_lossy().into_owned();
    if let Some(class) = app.id.strip_prefix("desktop:") {
        return Ok(Changes {
            own: desktop_values(class)
                .into_iter()
                .map(|target| Change {
                    target,
                    value: Value::sz(&format!("{file},0")),
                })
                .collect(),
            shared: Vec::new(),
        });
    }
    let mut paths: Vec<(PathBuf, bool)> = app
        .shortcuts
        .iter()
        .map(|s| (s.path.clone(), s.shared))
        .collect();
    paths.extend(kept_for(app, &dirs.kept).into_iter().map(|p| (p, false)));
    let mut seen = HashSet::new();
    let mut out = Changes::default();
    for (path, shared) in paths {
        let key = path.to_string_lossy().to_lowercase();
        let is_made = made.is_some_and(|m| m.to_string_lossy().to_lowercase() == key);
        if is_made || !is_shortcut(&path) || !seen.insert(key) {
            continue;
        }
        let change = Change {
            target: Target::ShortcutIcon { path },
            value: Value::Icon {
                path: file.clone(),
                index: 0,
            },
        };
        if shared {
            out.shared.push(change);
        } else {
            out.own.push(change);
        }
    }
    let needs_one = matches!(app.kind, Kind::Packaged | Kind::Game(_));
    let on_desktop = app
        .shortcuts
        .iter()
        .any(|s| s.place == crate::app_list::Place::Desktop);
    match made {
        Some(path) => out.own.push(Change {
            value: Value::Bytes {
                bytes: shortcut_bytes(app, ico, path, &dirs.icons)?,
            },
            target: Target::File {
                path: path.to_owned(),
            },
        }),
        None if make && needs_one && !on_desktop => {
            let path = free_name(&dirs.desktop, &app.name, app.launch.is_some())?;
            out.own.push(Change {
                value: Value::Bytes {
                    bytes: shortcut_bytes(app, ico, &path, &dirs.icons)?,
                },
                target: Target::File { path },
            });
        }
        None => {}
    }
    Ok(out)
}

/// A name for `name`'s new shortcut in `dir` that nothing has, as Explorer
/// numbers copies: `Name.lnk`, `Name (2).lnk`…; `.url` for an address.
fn free_name(dir: &Path, name: &str, address: bool) -> Result<PathBuf, String> {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        .filter(|c| !c.is_control())
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim();
    let clean = if clean.is_empty() { "App" } else { clean };
    let ext = if address { "url" } else { "lnk" };
    (1..100)
        .map(|n| {
            dir.join(if n == 1 {
                format!("{clean}.{ext}")
            } else {
                format!("{clean} ({n}).{ext}")
            })
        })
        .find(|p| !p.exists())
        .ok_or_else(|| format!("{}: no free name", dir.display()))
}

/// The bytes of `app`'s own desktop shortcut (at `path`), with the icon
/// `ico`: an Internet shortcut to a game's address, else a shortcut to the
/// packaged app. `scratch`: a folder of VANTA's to make it in.
fn shortcut_bytes(app: &App, ico: &Path, path: &Path, scratch: &Path) -> Result<Vec<u8>, String> {
    let address = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("url"));
    if address {
        let url = app
            .launch
            .as_deref()
            .ok_or_else(|| format!("{}: no address", app.name))?;
        let plain = format!("[InternetShortcut]\r\nURL={url}\r\n");
        let plain = vanta_core::ledger::windows::url::file(&plain);
        let icon = ico.to_string_lossy();
        return Ok(vanta_core::ledger::windows::url::with_icon(
            &plain, &icon, 0,
        ));
    }
    if app.kind != Kind::Packaged {
        return Err(format!("{}: no shortcut can be made", app.name));
    }
    std::fs::create_dir_all(scratch).map_err(|e| e.to_string())?;
    let temp = scratch.join(format!(
        "new-{}.lnk",
        icon_file(scratch, app, "shortcut")
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    let made = save_apps_folder_link(&app.id, &app.name, ico, &temp)
        .and_then(|()| std::fs::read(&temp).map_err(|e| e.to_string()));
    let _ = std::fs::remove_file(&temp);
    made
}

/// Saves at `path` a shortcut to `id` (`shell:AppsFolder\<id>`) named
/// `name`, with the icon `ico`.
fn save_apps_folder_link(id: &str, name: &str, ico: &Path, path: &Path) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILFree, IShellLinkW, SHParseDisplayName, ShellLink};
    let _com = Com::new();
    let target = wide(id);
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `target` is NUL-terminated; `pidl` is a live out-param, freed
    // below.
    unsafe { SHParseDisplayName(PCWSTR(target.as_ptr()), None, &mut pidl, 0, None) }
        .map_err(|e| format!("{id}: {e}"))?;
    if pidl.is_null() {
        return Err(format!("{id}: not found"));
    }
    let saved = (|| {
        // SAFETY: plain COM creation on a thread with COM set up (`Com`).
        let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| e.to_string())?;
        let name = wide(name);
        let icon = wide(&ico.to_string_lossy());
        // SAFETY: `pidl` is the live list from above; the texts are
        // NUL-terminated and outlive the calls.
        unsafe {
            link.SetIDList(pidl).map_err(|e| e.to_string())?;
            let _ = link.SetDescription(PCWSTR(name.as_ptr()));
            link.SetIconLocation(PCWSTR(icon.as_ptr()), 0)
                .map_err(|e| e.to_string())?;
        }
        let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        let w = wide(&path.to_string_lossy());
        // SAFETY: `w` is NUL-terminated and outlives the call.
        unsafe { file.Save(PCWSTR(w.as_ptr()), true) }.map_err(|e| e.to_string())
    })();
    // SAFETY: from SHParseDisplayName above, freed once.
    unsafe { ILFree(Some(pidl)) };
    saved
}

/// One app's look to put on: its icon, and the look's name for its file.
pub struct Wear<'a> {
    pub app: &'a App,
    pub look: String,
    pub ico: Vec<u8>,
}

/// Gives `app` the look named `look`, whose icon is `ico` (an `.ico`'s
/// bytes): writes the icon's file, points the app's shortcuts at it
/// through the ledger in `dirs.data` (made through `sys`, in one step: one
/// administrator prompt for the shortcuts every user shares), has each
/// drawn again and deletes the icons nothing points at any more. The
/// user's own shortcuts take the look even when the shared ones cannot.
/// Blocks: call it off the UI thread.
pub fn apply(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    app: &App,
    look: &str,
    ico: &[u8],
) -> Result<Applied, String> {
    let wear = Wear {
        app,
        look: look.to_owned(),
        ico: ico.to_vec(),
    };
    apply_all(sys, dirs, folders, &[wear], true)
        .pop()
        .map_or_else(
            || Err(format!("{}: nothing to change", app.name)),
            |(_, r)| r,
        )
}

/// [`apply`] for each of `wears`, all in one step: one administrator
/// prompt for the shortcuts every user shares. `make`: an app with no
/// shortcut on the desktop gets one (a look for one app; a look for every
/// app makes none). An app with nothing that can show its look is left
/// out of the result. Blocks.
pub fn apply_all(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    wears: &[Wear],
    make: bool,
) -> Vec<(String, Result<Applied, String>)> {
    let _held = ledger::lock();
    let mut book = match Ledger::open(&dirs.data, sys) {
        Ok(b) => b,
        Err(e) => {
            return wears
                .iter()
                .map(|w| (w.app.id.clone(), Err(e.clone())))
                .collect()
        }
    };
    let mut out = Vec::new();
    let mut edits = Vec::new();
    let mut targets = Vec::new();
    let mut asked = Vec::new();
    for w in wears {
        let file = icon_file(&dirs.icons, w.app, &w.look);
        let written = if std::fs::read(&file).ok().as_deref() == Some(&w.ico[..]) {
            Ok(())
        } else {
            std::fs::create_dir_all(&dirs.icons)
                .and_then(|()| vanta_core::settings::write_whole(&file, &w.ico))
                .map_err(|e| format!("{}: {e}", file.display()))
        };
        let source = source(w.app);
        let made = made_shortcut(&book, &source);
        match written.and_then(|()| changes(w.app, &file, dirs, made.as_deref(), make)) {
            Err(why) => out.push((w.app.id.clone(), Err(why))),
            Ok(c) if c.own.is_empty() && c.shared.is_empty() => {}
            Ok(c) => {
                targets.extend(c.own.iter().chain(&c.shared).map(|c| c.target.clone()));
                let shared = shared_source(w.app);
                if !c.own.is_empty() {
                    edits.push(ledger::Edit::Apply {
                        source: source.clone(),
                        changes: c.own,
                    });
                }
                if !c.shared.is_empty() {
                    edits.push(ledger::Edit::Apply {
                        source: shared.clone(),
                        changes: c.shared,
                    });
                }
                asked.push((w.app.id.clone(), file, source, shared));
            }
        }
    }
    let failures = book.edit(sys, &edits);
    refresh(&targets);
    let why = |s: &str| {
        failures
            .iter()
            .find(|f| f.source == s)
            .map(|f| f.why.clone())
    };
    for (id, icon, own, shared) in asked {
        out.push((
            id,
            match why(&own) {
                Some(why) => Err(why),
                None => Ok(Applied {
                    icon,
                    shared_kept: why(&shared),
                }),
            },
        ));
    }
    sweep_after(dirs, folders, &book, &targets);
    out
}

/// Puts back what [`apply`] changed for `app`, in one step: each shortcut
/// points where it pointed before, the shortcut made for it is deleted.
/// Blocks.
pub fn restore(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    app: &App,
) -> Result<(), String> {
    let sources = [source(app), shared_source(app)];
    restore_where(sys, dirs, folders, |s| sources.iter().any(|o| o == s))
}

/// Puts back every app's own icon, in one step: what [`apply`] and
/// [`apply_all`] changed, but for the apps of `keep` (their ids), which
/// keep a look of their own. Blocks.
pub fn restore_all(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    keep: &HashSet<String>,
) -> Result<(), String> {
    restore_where(sys, dirs, folders, |s| {
        is_look(s).is_some() && app_of(s).is_none_or(|id| !keep.contains(id))
    })
}

/// The id of the app whose look `source` is.
fn app_of(source: &str) -> Option<&str> {
    source
        .strip_prefix("app-icon-shared:")
        .or_else(|| source.strip_prefix("app-icon:"))
}

fn restore_where(
    sys: &mut dyn System,
    dirs: &Dirs,
    folders: &Folders,
    taken: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let _held = ledger::lock();
    let mut book = Ledger::open(&dirs.data, sys)?;
    let targets: Vec<Target> = book
        .entries()
        .iter()
        .filter(|e| taken(&e.source))
        .map(|e| e.target.clone())
        .collect();
    let edits: Vec<ledger::Edit> = book
        .sources()
        .into_iter()
        .filter(|s| taken(s))
        .map(|s| ledger::Edit::Undo {
            source: s.to_owned(),
        })
        .collect();
    let failures = book.edit(sys, &edits);
    refresh(&targets);
    sweep_after(dirs, folders, &book, &targets);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures
            .into_iter()
            .map(|f| f.why)
            .collect::<Vec<_>>()
            .join("; "))
    }
}

/// The made icons a value points at, in small letters.
fn icon_in(value: &Value) -> Option<String> {
    let text = match value {
        Value::Icon { path, .. } => path.clone(),
        Value::Registry { bytes, .. } => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .take_while(|&u| u != 0)
                .collect();
            let s = String::from_utf16_lossy(&units);
            match s.rsplit_once(',') {
                Some((file, n)) if n.trim().parse::<i32>().is_ok() => file.to_owned(),
                _ => s,
            }
        }
        _ => return None,
    };
    Some(text.trim().trim_matches('"').to_lowercase())
}

/// How long Windows' shell keeps what an internet shortcut said after it
/// first read it, measured in the lab VM (`_dev/decisions.md`
/// 2026-12-21): a `.url` file changed within that time is drawn from what
/// it said before, and Explorer reads it again only when the file changes
/// again.
pub const URL_KEPT: std::time::Duration = std::time::Duration::from_secs(61);

/// Internet shortcuts changed less than [`URL_KEPT`] ago: when to change
/// them again (only their time) and the places to sweep after.
struct Later {
    at: std::time::Instant,
    urls: Vec<PathBuf>,
    dirs: Dirs,
    folders: Folders,
}

static LATER: std::sync::Mutex<Vec<Later>> = std::sync::Mutex::new(Vec::new());
static WAITER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// [`sweep`] after `targets` changed, unless an internet shortcut among
/// them (or one changed before, with the same icons folder) may still be
/// drawn from what it said before: then the sweep waits until Explorer
/// has read it again ([`URL_KEPT`]), so no shortcut is drawn from a
/// deleted icon (Windows' blank page). The caller holds the ledger's lock.
fn sweep_after(dirs: &Dirs, folders: &Folders, book: &Ledger, targets: &[Target]) {
    let urls: Vec<PathBuf> = targets
        .iter()
        .filter_map(|t| match t {
            // One that went (a shortcut made for an app) is not drawn.
            Target::ShortcutIcon { path } | Target::File { path }
                if is_url(path) && path.is_file() =>
            {
                Some(path.clone())
            }
            _ => None,
        })
        .collect();
    let mut later = LATER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let waiting = later.iter().any(|l| l.dirs.icons == dirs.icons);
    if urls.is_empty() && !waiting {
        drop(later);
        sweep(dirs, folders, book);
        return;
    }
    if !urls.is_empty() {
        later.push(Later {
            at: std::time::Instant::now() + URL_KEPT,
            urls,
            dirs: dirs.clone(),
            folders: folders.clone(),
        });
    }
    drop(later);
    if !WAITER.swap(true, std::sync::atomic::Ordering::AcqRel) {
        std::thread::spawn(|| loop {
            let next = LATER
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|l| l.at)
                .min();
            let Some(at) = next else {
                WAITER.store(false, std::sync::atomic::Ordering::Release);
                // One added between the look and the flag goes on here.
                if LATER
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_empty()
                    || WAITER.swap(true, std::sync::atomic::Ordering::AcqRel)
                {
                    return;
                }
                continue;
            };
            std::thread::sleep(at.saturating_duration_since(std::time::Instant::now()));
            settle(None);
        });
    }
}

/// Has Explorer read again each internet shortcut whose time came (every
/// one with icons in `icons`, when given): its time changed, then
/// [`refresh`]; then sweeps each icons folder nothing waits on any more.
/// Blocks.
fn settle(icons: Option<&Path>) {
    let now = std::time::Instant::now();
    let due: Vec<Later> = {
        let mut later = LATER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (due, rest) = later.drain(..).partition(|l| match icons {
            Some(icons) => l.dirs.icons == icons,
            None => l.at <= now,
        });
        *later = rest;
        due
    };
    if due.is_empty() {
        return;
    }
    let touched: Vec<Target> = due
        .iter()
        .flat_map(|l| &l.urls)
        .filter(|url| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(url)
                .and_then(|f| f.set_modified(std::time::SystemTime::now()))
                .is_ok()
        })
        .map(|url| Target::ShortcutIcon { path: url.clone() })
        .collect();
    refresh(&touched);
    let _held = ledger::lock();
    let later = LATER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut swept: Vec<&Path> = Vec::new();
    for l in &due {
        if later.iter().any(|w| w.dirs.icons == l.dirs.icons) || swept.contains(&&*l.dirs.icons) {
            continue;
        }
        swept.push(&l.dirs.icons);
        if let Ok(book) = Ledger::open(&l.dirs.data, &vanta_core::ledger::windows::Windows) {
            sweep(&l.dirs, &l.folders, &book);
        }
    }
}

/// Everything that waits on internet shortcuts with icons in
/// `dirs.icons` done now (tests; the shell may still draw one from what
/// it said before). Blocks.
pub fn settle_now(dirs: &Dirs) {
    settle(Some(&dirs.icons));
}

fn is_url(path: &Path) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("url"))
}

/// Deletes the icons in `dirs.icons` (made by [`apply`], see
/// [`is_made`]) that no record of the ledger and no shortcut in `folders`,
/// on the desktop or kept by the VANTA bar points at. Returns how many.
pub fn sweep(dirs: &Dirs, folders: &Folders, book: &Ledger) -> usize {
    let Ok(rd) = std::fs::read_dir(&dirs.icons) else {
        return 0;
    };
    let made: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_made(p))
        .collect();
    if made.is_empty() {
        return 0;
    }
    let mut used: HashSet<String> = book
        .entries()
        .iter()
        .flat_map(|e| [icon_in(&e.before), icon_in(&e.after)])
        .flatten()
        .collect();
    let _com = Com::new();
    let windows = vanta_core::ledger::windows::Windows;
    for link in shortcuts_in(folders, dirs) {
        if let Ok(value) = windows.read(&Target::ShortcutIcon { path: link }) {
            used.extend(icon_in(&value));
        }
    }
    let mut gone = 0;
    for file in made {
        if !used.contains(&file.to_string_lossy().to_lowercase())
            && std::fs::remove_file(&file).is_ok()
        {
            gone += 1;
        }
    }
    gone
}

/// Every shortcut in the places Windows shows apps and in VANTA's.
fn shortcuts_in(folders: &Folders, dirs: &Dirs) -> Vec<PathBuf> {
    let mut dirs_deep: Vec<(PathBuf, bool)> = folders
        .desktops
        .iter()
        .map(|(d, _)| (d.clone(), false))
        .collect();
    dirs_deep.extend(folders.taskbar.iter().map(|d| (d.clone(), false)));
    dirs_deep.extend(folders.starts.iter().map(|(d, _)| (d.clone(), true)));
    dirs_deep.push((dirs.kept.clone(), false));
    dirs_deep.push((dirs.desktop.clone(), false));
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (dir, deep) in dirs_deep {
        if seen.insert(dir.to_string_lossy().to_lowercase()) {
            links_under(&dir, deep, &mut out);
        }
    }
    out
}

fn links_under(dir: &Path, deep: bool, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for path in rd.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if deep {
                links_under(&path, deep, out);
            }
        } else if is_shortcut(&path) {
            out.push(path);
        }
    }
}

/// Has Explorer draw each changed item again: a shortcut by its path, a
/// desktop icon by its class (`SHChangeNotify(SHCNE_UPDATEITEM)` on the
/// item's ID list).
pub fn refresh(targets: &[Target]) {
    let mut items: Vec<String> = Vec::new();
    for t in targets {
        let item = match t {
            Target::ShortcutIcon { path } | Target::File { path } => {
                path.to_string_lossy().into_owned()
            }
            Target::Registry { key, .. } => match class_of(key) {
                Some(class) => format!("::{class}"),
                None => continue,
            },
            _ => continue,
        };
        if !items.contains(&item) {
            items.push(item);
        }
    }
    {
        let _com = Com::new();
        for item in &items {
            update_item(item);
        }
    }
    let shortcuts: Vec<PathBuf> = targets.iter().filter_map(shortcut_of).collect();
    if !shortcuts.is_empty() {
        crate::icons_shown::changed(&Folders::this_pc(), &shortcuts);
    }
}

/// The shortcut `target` is the icon of, or the file of.
fn shortcut_of(target: &Target) -> Option<PathBuf> {
    match target {
        Target::ShortcutIcon { path } | Target::File { path } => Some(path.clone()),
        _ => None,
    }
}

/// `SHChangeNotify(SHCNE_UPDATEITEM)` on the item `name` parses to.
fn update_item(name: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        ILFree, SHChangeNotify, SHParseDisplayName, SHCNE_UPDATEITEM, SHCNF_IDLIST,
    };
    let w = wide(name);
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `w` is NUL-terminated; `pidl` is a live out-param, freed
    // below.
    if unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None) }.is_err()
        || pidl.is_null()
    {
        return;
    }
    // SAFETY: `pidl` is the live ID list from above, freed once after.
    unsafe {
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_IDLIST, Some(pidl as *const _), None);
        ILFree(Some(pidl));
    }
}

#[cfg(test)]
pub(crate) mod tests;
