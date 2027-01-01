//! Pins: the apps pinned to Windows' taskbar, read once when the VANTA bar
//! first comes on (`04` S1.3), the shortcuts that open them and those VANTA
//! keeps; and the apps Windows registers apart from the program that runs
//! them (a web app, a script a host runs), whose windows are apps of their
//! own on the bar.
//!
//! A port of Muelle 0.1.34's `crates/muelle-shell/src/pins.rs` (MIT).
//! Muelle's `watch` (Windows' pins as they change) and `unpin_from_taskbar`
//! are not ported: VANTA reads Windows' pins once and then keeps its own
//! list, leaving Windows' as it is.

// `allow(unsafe_code)`: shortcuts, shell items and the registry are read
// through COM and Win32, with no safe wrapper.
#![allow(unsafe_code)]

use std::{
    env,
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
};

use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Storage::{
            EnhancedStorage::{
                PKEY_AppUserModel_ID, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath,
            },
            FileSystem::GetDriveTypeW,
        },
        System::{
            Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ},
            Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY},
        },
        UI::Shell::{
            IShellItem, IShellItem2, IShellLinkW, PropertiesSystem::IPropertyStore,
            SHCreateItemFromIDList, SHCreateItemFromParsingName, ShellLink,
            SIGDN_DESKTOPABSOLUTEPARSING,
        },
    },
};

const TASKBAND: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");

use crate::tracker::{is_program, normalize_id, APPS_FOLDER};

/// The apps pinned to the Windows taskbar, in the taskbar's order: desktop
/// apps by the program their shortcut opens, Store apps (Media Player, Phone
/// Link, WhatsApp...) as `shell:AppsFolder\<AppUserModelID>`.
///
/// Desktop pins are the shortcuts in `User Pinned\TaskBar`. The order, and
/// the Store apps, which have no shortcut there, come from
/// `Taskband\Favorites`, an undocumented binary list. It is only searched
/// for those shortcut names and for AppUserModelIDs, so if its format
/// changes the desktop pins still come, in alphabetical order.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn taskbar_pins() -> Vec<String> {
    taskbar_pins_if_readable().unwrap_or_default()
}

/// Like [`taskbar_pins`], but `None` when Windows' pinned list cannot be
/// read at all, so a failed read is never mistaken for "everything was
/// unpinned".
#[must_use]
pub fn taskbar_pins_if_readable() -> Option<Vec<String>> {
    let appdata = env::var("APPDATA").ok()?;
    let folder = PathBuf::from(appdata)
        .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    let links = fs::read_dir(folder).map(|entries| {
        entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            })
            .collect::<Vec<PathBuf>>()
    });
    // Either source alone still gives pins: Windows 10 may have shortcuts
    // and no `Favorites` value yet, if the taskbar was never edited.
    let (favorites, mut links) = match (favorites(), links) {
        (None, Err(_)) => return None,
        (favorites, links) => (favorites.unwrap_or_default(), links.unwrap_or_default()),
    };
    links.sort();

    // (position in Favorites, id); shortcuts it does not mention go last.
    let mut found: Vec<(usize, String)> = Vec::new();
    for link in &links {
        let Some(id) = shortcut_id(link).or_else(|| file_explorer(link)) else {
            continue;
        };
        let position = link
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| find_utf16(&favorites, name))
            .unwrap_or(usize::MAX);
        found.push((position, id));
    }
    found.extend(
        app_user_model_ids(&favorites)
            .into_iter()
            .map(|(position, aumid)| (position, format!("shell:AppsFolder\\{aumid}"))),
    );
    // Stable: shortcuts with the same (unknown) position keep their alphabetical order.
    found.sort_by_key(|(position, _)| *position);

    let mut pins: Vec<String> = Vec::new();
    for (_, id) in found {
        if !pins.contains(&id) {
            pins.push(id);
        }
    }
    Some(pins)
}

/// File Explorer's own pin, a shortcut to no file with the identity Windows
/// gives File Explorer: its windows are Explorer's program's. VANTA's own:
/// Muelle's dock shows File Explorer apart from the pins.
fn file_explorer(link: &Path) -> Option<String> {
    if link_app_id(link)? != "Microsoft.Windows.Explorer" {
        return None;
    }
    let windir = env::var("WINDIR").ok()?;
    Some(normalize_id(&format!(r"{windir}\explorer.exe")))
}

/// The taskbar's pinned list as Explorer stores it.
fn favorites() -> Option<Vec<u8>> {
    let key = TASKBAND;
    let mut size = 0u32;
    // SAFETY: First call only asks for the size; the second fills a buffer of that size.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Favorites"),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut blob = vec![0u8; size as usize];
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Favorites"),
            RRF_RT_REG_BINARY,
            None,
            Some(blob.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        blob.truncate(size as usize);
        Some(blob)
    }
}

/// Byte offset of `text`, as UTF-16, inside `blob`, ignoring ASCII case.
fn find_utf16(blob: &[u8], text: &str) -> Option<usize> {
    let needle: Vec<u8> = text
        .to_ascii_lowercase()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    if needle.is_empty() {
        return None;
    }
    let lowered: Vec<u8> = blob.iter().map(u8::to_ascii_lowercase).collect();
    lowered
        .windows(needle.len())
        .position(|window| window == needle.as_slice())
}

/// AppUserModelIDs of Store apps (`Name_publisherid!App`) found in `blob`,
/// with their byte offsets, in order. Strings may start at any byte, so
/// both alignments are read.
fn app_user_model_ids(blob: &[u8]) -> Vec<(usize, String)> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for start in 0..2 {
        let units: Vec<u16> = blob[start.min(blob.len())..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        let allowed = |unit: u16| {
            char::from_u32(u32::from(unit))
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '!'))
        };
        let mut index = 0;
        while index < units.len() {
            if !allowed(units[index]) {
                index += 1;
                continue;
            }
            let begin = index;
            while index < units.len() && allowed(units[index]) {
                index += 1;
            }
            let word = String::from_utf16_lossy(&units[begin..index]);
            if is_app_user_model_id(&word) {
                found.push((start + begin * 2, word));
            }
        }
    }
    found.sort_by_key(|(position, _)| *position);
    found
}

/// `Package.Name_publisherid!AppId`, where the publisher id is 13 lowercase
/// letters and digits.
fn is_app_user_model_id(word: &str) -> bool {
    let Some((family, app)) = word.split_once('!') else {
        return false;
    };
    let Some((name, publisher)) = family.rsplit_once('_') else {
        return false;
    };
    !app.is_empty()
        && !app.contains('!')
        && !name.is_empty()
        && publisher.len() == 13
        && publisher
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// `false` only when `id` certainly no longer exists: a program removed from
/// a fixed drive, or a Store app that was uninstalled. Programs on removable
/// or network drives count as present; they may just be unplugged.
///
/// Requires COM on the calling thread.
#[must_use]
pub fn app_exists(id: &str) -> bool {
    if crate::browser_profiles::is_profile(id) {
        return crate::browser_profiles::Profile::parse(id)
            .is_some_and(|profile| app_exists(&profile.executable));
    }
    if id.starts_with("shell:AppsFolder\\") {
        // SAFETY: Only asks the shell whether it can resolve the item.
        return unsafe {
            SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(id), None)
        }
        .is_ok();
    }
    let path = Path::new(id);
    let Some(root) = id.get(..3).filter(|root| root.ends_with(":\\")) else {
        return true;
    };
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: Read-only query on a drive root.
    let fixed = unsafe { GetDriveTypeW(&HSTRING::from(root)) } == DRIVE_FIXED;
    !fixed || path.exists()
}

pub fn link_target(link: &Path) -> Option<String> {
    read_link(link)?.0
}

/// A shortcut that opens a program, as VANTA keeps it or Windows pins it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub path: String,
    /// The program, as [`normalize_id`] writes it.
    pub target: String,
    pub arguments: String,
}

/// The programs' shortcuts VANTA keeps and those pinned to the Windows
/// taskbar, each read once.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn shortcuts() -> Vec<Shortcut> {
    [kept_folder(), taskbar_folder()]
        .into_iter()
        .flatten()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|link| crate::tracker::is_shortcut(&link.to_string_lossy()))
        .filter_map(|link| {
            let (target, arguments) = read_link(&link)?;
            Some(Shortcut {
                path: link.to_string_lossy().into_owned(),
                target: normalize_id(&target?),
                arguments,
            })
        })
        .collect()
}

/// What the bar pins for the shortcut `link`, as the Windows taskbar does:
/// the program it opens, whatever its arguments, so the program's windows
/// gather under one icon (the arguments still apply when it is opened, see
/// [`launch_target`]); a web app's own identity, under which its windows
/// gather instead (see [`is_separate_app`]); or the shortcut itself when it
/// opens something that is not a program (a script, a document). `None` for
/// shortcuts to no file (File Explorer, Control Panel items) or to a file
/// that no longer exists.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn shortcut_id(link: &Path) -> Option<String> {
    let (target, arguments) = read_link(link)?;
    let target = target.filter(|target| Path::new(target).exists())?;
    let aumid = link_app_id(link);
    if let Some(id) = aumid
        .as_deref()
        .and_then(|aumid| crate::browser_profiles::shortcut_id(link, &target, &arguments, aumid))
    {
        return Some(id);
    }
    // A web app's shortcut opens a launcher (`msedge_proxy.exe`), but the
    // app's windows carry its own identity: pinned by it, they gather under
    // the pin, as on the taskbar.
    if let Some(app) = aumid
        .filter(|app| {
            crate::browser_profiles::web_app_arguments(&arguments) || is_separate_app(app, &target)
        })
        .filter(|app| app_exists(&format!("{APPS_FOLDER}{app}")))
    {
        return Some(format!("{APPS_FOLDER}{app}"));
    }
    Some(if is_program(&target) {
        normalize_id(&target)
    } else {
        normalize_id(&link.to_string_lossy())
    })
}

/// The app `link` opens, as the bar names apps: what [`shortcut_id`] gives,
/// File Explorer's for its pin, or for a shortcut to an app in Windows'
/// apps folder (a Store app's shortcut on the desktop) that app. VANTA's
/// own (`04` S1.4: the bar finds the look Apps gave an app through its
/// shortcuts).
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn link_app(link: &Path) -> Option<String> {
    shortcut_id(link)
        .or_else(|| file_explorer(link))
        .or_else(|| apps_folder_target(link))
}

/// `shell:AppsFolder\<app>` for a shortcut to an app in Windows' apps
/// folder: an item of that folder (its class id), which the shell names by
/// the app's identity alone.
fn apps_folder_target(link: &Path) -> Option<String> {
    const APPS_FOLDER_CLASS: &str = "::{4234D49B-0245-4DF3-B780-3893943456E1}";
    // SAFETY: The shortcut is loaded into an object that lives through the
    // reads; its item list and the names are freed here once read.
    let (folder, app) = unsafe {
        let shell_link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell_link
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let list = shell_link.GetIDList().ok()?;
        let item: windows::core::Result<IShellItem> = SHCreateItemFromIDList(list);
        CoTaskMemFree(Some(list.cast()));
        let item = item.ok()?;
        let parent = item.GetParent().ok()?;
        (
            take_string(parent.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?)?,
            take_string(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?)?,
        )
    };
    folder
        .eq_ignore_ascii_case(APPS_FOLDER_CLASS)
        .then(|| format!("{APPS_FOLDER}{app}"))
}

/// `true` when Windows lists `app_id` as an app of its own rather than as a
/// shortcut to `program`, the program that runs it: a web app inside a
/// browser. The browser's own identity (`MSEdge`, `Chrome`) is a shortcut to
/// the browser and stays with it.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn is_separate_app(app_id: &str, program: &str) -> bool {
    // SAFETY: Resolves only the registered app's existing shell item.
    let item = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItem2>(
            &HSTRING::from(format!("{APPS_FOLDER}{app_id}")),
            None,
        )
    };
    item.is_ok_and(|item| separate_item(&item, program))
}

fn separate_item(item: &IShellItem2, program: &str) -> bool {
    // SAFETY: Reads an existing shell item without resolving or launching it.
    let target = unsafe {
        item.GetString(&PKEY_Link_TargetParsingPath)
            .ok()
            .and_then(|target| take_string(target))
    };
    if target.is_none_or(|target| normalize_id(&target) != normalize_id(program)) {
        return true;
    }
    // Firefox web apps open firefox.exe itself too, with `-taskbar-tab`
    // (issue #72). Its own shortcut, private browsing's (a separate
    // `private_browsing.exe`) and its tabs keep their usual grouping.
    if crate::browser_profiles::is_gecko(program) {
        // SAFETY: Reads one property of an existing shell item.
        return unsafe {
            item.GetString(&PKEY_Link_Arguments)
                .ok()
                .and_then(|args| take_string(args))
        }
        .is_some_and(|args| crate::browser_profiles::taskbar_tab_arguments(&args));
    }
    // Chrome web apps can use chrome.exe itself, unlike proxy-based launchers.
    // Compare the registered shortcut's app argument as well as its executable.
    // Browser profiles and ordinary tabs must still group with the browser.
    crate::browser_profiles::browser_name(program).is_some()
        // SAFETY: Reads one property of an existing shell item.
        && unsafe {
            item.GetString(&PKEY_Link_Arguments)
                .ok()
                .and_then(|args| take_string(args))
        }
        .is_some_and(|args| crate::browser_profiles::web_app_arguments(&args))
}

/// The identity a shortcut gives the app it opens (`AppUserModelID`), when
/// it sets one.
fn link_app_id(link: &Path) -> Option<String> {
    // SAFETY: The shortcut is loaded into an object that lives through the read.
    let value = unsafe {
        let shell_link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell_link
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        shell_link
            .cast::<IPropertyStore>()
            .ok()?
            .GetValue(&PKEY_AppUserModel_ID)
            .ok()?
    };
    Some(value.to_string()).filter(|app_id| !app_id.is_empty())
}

/// `true` when `link` opens the bar's item `id`: the program it targets, or,
/// for a web app pinned by its identity, the app it names.
fn opens(link: &Path, id: &str) -> bool {
    match id.strip_prefix(APPS_FOLDER) {
        Some(app_id) => link_app_id(link).is_some_and(|linked| linked == app_id),
        None => read_link(link)
            .and_then(|(target, _)| target)
            .is_some_and(|target| normalize_id(&target) == id),
    }
}

/// Reads and frees a string the shell allocated.
///
/// # Safety
/// `text` must be null or a string allocated with `CoTaskMemAlloc`.
unsafe fn take_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: Guaranteed by the caller.
    unsafe {
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const c_void));
        value.filter(|value| !value.is_empty())
    }
}

/// The shortcut to open `id` with, when one carries more than the program:
/// `wscript.exe "script.vbs"`, a browser profile, a web app. Searched among
/// the shortcuts VANTA keeps and those pinned to the Windows taskbar, only
/// when the app is opened, never on the bar's thread.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn launch_target(id: &str) -> Option<String> {
    if crate::tracker::is_shortcut(id)
        || id.starts_with("shell:")
        || crate::browser_profiles::is_profile(id)
    {
        return None;
    }
    [kept_folder(), taskbar_folder()]
        .into_iter()
        .flatten()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|link| crate::tracker::is_shortcut(&link.to_string_lossy()))
        .find(|link| {
            read_link(link).is_some_and(|(target, arguments)| {
                !arguments.is_empty() && target.is_some_and(|target| normalize_id(&target) == id)
            })
        })
        .map(|link| link.to_string_lossy().into_owned())
}

/// Any shortcut, kept by VANTA or pinned to the Windows taskbar, that opens
/// the program `id`, with or without arguments. It carries the identity
/// Windows gives the program's jump list (`AppUserModelID`).
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn shortcut_for_program(id: &str) -> Option<String> {
    if crate::tracker::is_shortcut(id)
        || id.starts_with("shell:")
        || crate::browser_profiles::is_profile(id)
    {
        return None;
    }
    [kept_folder(), taskbar_folder()]
        .into_iter()
        .flatten()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|link| crate::tracker::is_shortcut(&link.to_string_lossy()))
        .find(|link| {
            read_link(link)
                .and_then(|(target, _)| target)
                .is_some_and(|target| normalize_id(&target) == id)
        })
        .map(|link| link.to_string_lossy().into_owned())
}

/// The shortcut VANTA keeps for the program `id` (see [`keep_shortcut`]),
/// which gives its pin its name and icon. Only VANTA's own folder, which
/// is usually empty: cheap enough for every icon lookup. A web app pinned by
/// its identity also takes its shortcut on the taskbar, which holds the name
/// and icon the user gave it.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn kept_shortcut_for(id: &str) -> Option<String> {
    if crate::tracker::is_shortcut(id) || crate::browser_profiles::is_profile(id) {
        return None;
    }
    let folders = if id.starts_with(APPS_FOLDER) {
        [kept_folder(), taskbar_folder()]
    } else if id.starts_with("shell:") {
        return None;
    } else {
        [kept_folder(), None]
    };
    folders
        .into_iter()
        .flatten()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|link| crate::tracker::is_shortcut(&link.to_string_lossy()))
        .find(|link| opens(link, id))
        .map(|link| link.to_string_lossy().into_owned())
}

/// The folder where VANTA keeps its own copy of shortcuts pinned from
/// elsewhere (the desktop, Downloads), as the taskbar keeps `User Pinned`:
/// the pin keeps working if the original is moved or deleted. `pins` in
/// VANTA's settings folder.
fn kept_folder() -> Option<PathBuf> {
    Some(vanta_core::paths::data_dir()?.join("pins"))
}

fn taskbar_folder() -> Option<PathBuf> {
    Some(
        PathBuf::from(env::var_os("APPDATA")?)
            .join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar"),
    )
}

/// Pins the shortcut `link`, dropped on the bar, and returns the pin id
/// ([`shortcut_id`]). When the shortcut is needed to open it (it is the pin
/// itself, or it carries arguments), VANTA keeps a copy: the pin keeps
/// working if the original is moved or deleted. One kept shortcut per
/// program, as on the taskbar: the newest replaces the older one.
#[must_use]
pub fn keep_shortcut(link: &Path) -> Option<String> {
    let id = shortcut_id(link)?;
    if crate::browser_profiles::is_profile(&id) {
        return Some(id);
    }
    let (_, arguments) = read_link(link)?;
    let is_link = crate::tracker::is_shortcut(&id);
    if !is_link && arguments.is_empty() {
        return Some(id);
    }
    let folder = kept_folder()?;
    let parent = link.parent()?;
    if [Some(&folder), taskbar_folder().as_ref()]
        .into_iter()
        .flatten()
        .any(|managed| same_path(parent, managed))
    {
        return Some(id);
    }
    let contents = fs::read(link).ok()?;
    fs::create_dir_all(&folder).ok()?;
    if !is_link {
        forget_shortcut(&id);
    }
    let stem = link.file_stem()?.to_string_lossy().into_owned();
    for attempt in 1..100 {
        let name = if attempt == 1 {
            format!("{stem}.lnk")
        } else {
            format!("{stem} ({attempt}).lnk")
        };
        let kept = folder.join(name);
        match fs::read(&kept) {
            Ok(existing) if existing == contents => {}
            Ok(_) => continue,
            Err(_) => fs::write(&kept, &contents).ok()?,
        }
        return Some(if is_link {
            normalize_id(&kept.to_string_lossy())
        } else {
            id
        });
    }
    None
}

/// Deletes what VANTA kept to open `id` once it is no longer pinned: the
/// kept shortcut itself, or the kept shortcuts that open that program. The
/// taskbar's and the user's own shortcuts are never touched.
///
/// Requires COM to be initialized on the calling thread.
pub fn forget_shortcut(id: &str) {
    let Some(folder) = kept_folder() else {
        return;
    };
    if crate::tracker::is_shortcut(id) {
        let path = Path::new(id);
        if path
            .parent()
            .is_some_and(|parent| same_path(parent, &folder))
        {
            let _ = fs::remove_file(path);
        }
        return;
    }
    for link in fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
    {
        if opens(&link, id) {
            let _ = fs::remove_file(link);
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// The program a shortcut opens (`None` when it points at no file, such as
/// a Control Panel item) and its arguments.
fn read_link(link: &Path) -> Option<(Option<String>, String)> {
    // SAFETY: COM calls use buffers and strings that remain alive for the duration of each call.
    unsafe {
        let shell_link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell_link
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let text = |buffer: &[u16]| {
            let len = buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
            String::from_utf16_lossy(&buffer[..len])
        };
        let mut path = [0u16; 1024];
        let target = shell_link
            .GetPath(&mut path, std::ptr::null_mut(), 0)
            .ok()
            .map(|()| text(&path))
            .filter(|target| !target.is_empty());
        // Up to 32 767 characters, the longest command line Windows takes.
        let mut arguments = vec![0u16; 32_768];
        let arguments = shell_link
            .GetArguments(&mut arguments)
            .map_or_else(|_| String::new(), |()| text(&arguments));
        Some((target, arguments.trim().to_owned()))
    }
}

#[cfg(test)]
#[path = "pins/web_app_tests.rs"]
mod web_app_tests;

#[cfg(test)]
#[path = "pins/firefox_web_app_tests.rs"]
mod firefox_web_app_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn favorites_should_give_store_apps_and_shortcuts_in_taskbar_order() {
        // Shaped like the real blob: binary noise around UTF-16 names, one of
        // them at an odd offset.
        let mut blob = vec![0x14, 0x00, 0x1f, 0x80];
        blob.extend(utf16("File Explorer.lnk"));
        blob.extend([0x00, 0x00, 0x07]);
        blob.extend(utf16(
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
        ));
        blob.extend([0x00, 0x00, 0x49]);
        blob.extend(utf16("Brave.lnk"));

        let explorer = find_utf16(&blob, "file explorer.lnk");
        let brave = find_utf16(&blob, "Brave.lnk");
        let store = app_user_model_ids(&blob);
        assert_eq!(store.len(), 1);
        assert_eq!(
            store[0].1,
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"
        );
        assert!(explorer < Some(store[0].0) && Some(store[0].0) < brave);
    }

    #[test]
    fn app_user_model_id_should_need_a_publisher_id_and_an_app() {
        assert!(is_app_user_model_id(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
        assert!(!is_app_user_model_id("Microsoft.Windows.Explorer"));
        assert!(!is_app_user_model_id(
            "Microsoft.ZuneMusic_11.2312.8.0_x64__8wekyb3d8bbwe"
        ));
        assert!(!is_app_user_model_id("Name_8wekyb3d8bbwe!"));
    }

    /// A shortcut to an app in Windows' apps folder (the Store's), as
    /// Start's "create shortcut" makes one, and one to a program.
    #[test]
    fn a_shortcut_names_the_app_it_opens() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{Common::ITEMIDLIST, SHParseDisplayName};
        // SAFETY: this test's thread; paired below.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let dir = std::env::temp_dir().join(format!("vanta-link-app-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let app = format!("{APPS_FOLDER}Microsoft.WindowsStore_8wekyb3d8bbwe!App");
        let to_app = dir.join("Control Panel.lnk");
        let windir = env::var("WINDIR").unwrap();
        let to_program = dir.join("Notepad.lnk");
        // SAFETY: COM objects and the item list are owned here; the strings
        // outlive each call.
        unsafe {
            let mut list: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(app.as_str()), None, &mut list, 0, None).is_err() {
                eprintln!("no Store on this Windows: nothing to open");
                CoUninitialize();
                return;
            }
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetIDList(list).unwrap();
            CoTaskMemFree(Some(list.cast()));
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&HSTRING::from(to_app.as_os_str()), true)
                .unwrap();
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(format!(r"{windir}\System32\notepad.exe")))
                .unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&HSTRING::from(to_program.as_os_str()), true)
                .unwrap();
        }
        let (got_app, got_program) = (link_app(&to_app), link_app(&to_program));
        let _ = fs::remove_dir_all(&dir);
        // SAFETY: pairs the CoInitializeEx above.
        unsafe { CoUninitialize() };
        assert_eq!(
            got_app.map(|id| id.to_lowercase()),
            Some(app.to_lowercase())
        );
        assert_eq!(
            got_program,
            Some(normalize_id(&format!(r"{windir}\System32\notepad.exe")))
        );
    }
}
