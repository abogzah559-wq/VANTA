//! `cargo xtask verify-clean`: whether VANTA left Windows as it found it
//! (`03` F5).
//!
//! `snapshot <file>` writes down, before VANTA is installed, everything
//! VANTA may change or leave: its folders, its entries in the Start menu and
//! on the desktop, the registry values its tweaks and pages set, what its
//! tweaks change by a command, the names under the desktop's icons, the
//! tray icons' switches, the microphones' effects, services, scheduled
//! tasks, trace sessions and the power plan; one fact a line.
//! `compare <file>` looks again once VANTA is gone and lists what is
//! different, and fails when anything is; what it could not look at it
//! names. With `--kept`, the user's own settings of VANTA may have stayed.
//!
//! A shortcut is written down by what it says, not by its bytes: Windows
//! writes one in its own way each time its icon is set, so one that got its
//! icon back has other bytes than before. `shortcut <file>` prints that.
//!
//! For a virtual machine: on a PC in use, other programs change some of the
//! same places meanwhile.

use std::collections::BTreeMap;
use std::path::Path;

/// What is there: where, and what.
type Facts = BTreeMap<String, String>;

pub fn task_verify_clean(args: &[String]) -> Result<(), String> {
    let kept = args.iter().any(|a| a == "--kept");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with("--"))
        .collect();
    match words[..] {
        ["snapshot", file] => {
            let facts = look()?;
            std::fs::write(file, written(&facts)).map_err(|e| format!("{file}: {e}"))?;
            println!("verify-clean: {} facts written down", facts.len());
            Ok(())
        }
        ["shortcut", file] => {
            println!("{}", shortcut(Path::new(file))?);
            Ok(())
        }
        ["compare", file] => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
            let before = read(&text);
            let now = look()?;
            let other = differences(&before, &now, kept);
            for line in &other {
                println!("  {line}");
            }
            let blind = unread(&before, &now);
            for line in &blind {
                println!("  not looked at: {line}");
            }
            println!("  not looked at: {TRAY_OF_OURS}");
            println!("  not looked at: Windows Update's own tasks ({UPDATE_TASKS})");
            if other.is_empty() {
                println!(
                    "verify-clean: {} facts, none changed ({} could not be read).",
                    before.len(),
                    blind.len()
                );
                Ok(())
            } else {
                Err(format!("verify-clean: {} difference(s)", other.len()))
            }
        }
        _ => Err("verify-clean snapshot <file> | verify-clean compare <file> [--kept]".to_owned()),
    }
}

/// What a place that could not be read is written down as: before and
/// after alike, it is no difference, and nothing is known of it.
const UNREAD: &str = "not read: ";

/// Passed over on purpose: Windows Update turns its own tasks on and off
/// all day, and nothing in VANTA touches one.
const UPDATE_TASKS: &str = r"\Microsoft\Windows\UpdateOrchestrator\";

/// Passed over on purpose too.
const TRAY_OF_OURS: &str =
    "the entry Windows itself keeps for VANTA's own tray icon, as for every program that had one";

/// The places not read before or `now`, and why.
fn unread(before: &Facts, now: &Facts) -> std::collections::BTreeSet<String> {
    let now = now.iter().map(|(p, w)| (plain(p), plain(w)));
    before
        .iter()
        .map(|(p, w)| (p.clone(), w.clone()))
        .chain(now)
        .filter_map(|(p, w)| Some(format!("{p}: {}", w.strip_prefix(UNREAD)?)))
        .collect()
}

/// `facts` as text: one a line, `where<tab>what`.
fn written(facts: &Facts) -> String {
    let mut out = String::new();
    for (place, what) in facts {
        out.push_str(&plain(place));
        out.push('\t');
        out.push_str(&plain(what));
        out.push('\n');
    }
    out
}

/// `s` on one line, without the tab between a place and what is there.
fn plain(s: &str) -> String {
    s.replace('\\', r"\\")
        .replace('\t', r"\t")
        .replace('\r', r"\r")
        .replace('\n', r"\n")
}

fn read(text: &str) -> Facts {
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(place, what)| (place.to_owned(), what.to_owned()))
        .collect()
}

/// The user's settings of VANTA, which stay when they are wanted.
const KEPT: &str = "file %APPDATA%/com.vanta.app";

/// What is different `now`, in words.
fn differences(before: &Facts, now: &Facts, kept: bool) -> Vec<String> {
    let now: Facts = now
        .iter()
        .map(|(place, what)| (plain(place), plain(what)))
        .collect();
    let mut out = Vec::new();
    for (place, was) in before {
        match now.get(place) {
            None => out.push(format!("gone: {place} (was {was})")),
            Some(is) if is != was => out.push(format!("changed: {place}: {was} -> {is}")),
            Some(_) => {}
        }
    }
    for (place, is) in &now {
        if !before.contains_key(place) && !(kept && place.starts_with(KEPT)) {
            out.push(format!("new: {place} = {is}"));
        }
    }
    out
}

/// Adds the file or folder at `path`, and everything in it, as `name`.
fn add_files(facts: &mut Facts, path: &Path, name: &str) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_dir() {
        let what = if in_the_cloud(&meta) {
            // Reading it would fetch it.
            format!("{UNREAD}{} bytes (only in the cloud)", meta.len())
        } else {
            content(path).unwrap_or_else(|e| format!("{UNREAD}{} bytes ({e})", meta.len()))
        };
        facts.insert(format!("file {name}"), what);
        return;
    }
    facts.insert(format!("file {name}"), "folder".to_owned());
    if meta.file_type().is_symlink() {
        return;
    }
    match std::fs::read_dir(path) {
        Ok(all) => {
            for e in all.flatten() {
                let entry = e.file_name().to_string_lossy().into_owned();
                add_files(facts, &e.path(), &format!("{name}/{entry}"));
            }
        }
        Err(e) => {
            facts.insert(format!("file {name}"), format!("{UNREAD}{e}"));
        }
    }
}

/// What the file at `path` holds; a shortcut: what it says.
fn content(path: &Path) -> std::io::Result<String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        if let Ok(says) = shortcut(path) {
            return Ok(says);
        }
    }
    sum(path)
}

/// What the shortcut at `path` says: what it opens and how, its icon, its
/// words, and under which name its windows are on the taskbar.
#[cfg(windows)]
#[allow(unsafe_code)]
fn shortcut(path: &Path) -> Result<String, String> {
    use windows::core::{Interface, GUID, HSTRING, PWSTR};
    use windows::Win32::Foundation::{PROPERTYKEY, S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        ILGetSize, IShellLinkDataList, IShellLinkW, ShellLink, SLGP_RAWPATH,
    };

    /// `System.AppUserModel.ID`.
    const APP: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };
    let words = |text: &[u16]| {
        let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
        String::from_utf16_lossy(&text[..end])
    };
    let said = |e: windows::core::Error| format!("{}: {}", path.display(), e.message());
    // SAFETY: COM on this thread, never ended as the program is a short one;
    // every buffer is given with its size and outlives its call; the item
    // list is read within its own size and freed once, as COM's memory is.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if com != S_OK && com != S_FALSE {
            return Err(format!("COM: {com}"));
        }
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(said)?;
        let file: IPersistFile = link.cast().map_err(said)?;
        file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .map_err(said)?;
        let mut text = vec![0u16; 1 << 15];
        let mut all = Vec::new();
        // What Windows cannot say of one, it could not say before either.
        let path = link.GetPath(&mut text, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32);
        all.push(format!(
            "opens {}",
            path.map_or_else(|_| "?".to_owned(), |()| words(&text))
        ));
        // What is not a file (an app from the Store, a page of Settings) is
        // only a list of items.
        if let Some(items) = link.GetIDList().ok().filter(|i| !i.is_null()) {
            let bytes =
                std::slice::from_raw_parts(items.cast::<u8>(), ILGetSize(Some(items)) as usize);
            let sum = ring::digest::digest(&ring::digest::SHA256, bytes);
            let hex: String = sum.as_ref()[..8]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            CoTaskMemFree(Some(items.cast_const().cast()));
            all.push(format!("item {hex}"));
        }
        type Text = fn(&IShellLinkW, &mut [u16]) -> windows::core::Result<()>;
        let texts: [(&str, Text); 3] = [
            ("with", |l, t| l.GetArguments(t)),
            ("in", |l, t| l.GetWorkingDirectory(t)),
            ("words", |l, t| l.GetDescription(t)),
        ];
        for (name, get) in texts {
            text[0] = 0;
            let got = get(&link, &mut text);
            all.push(format!(
                "{name} {}",
                got.map_or_else(|_| "?".to_owned(), |()| words(&text))
            ));
        }
        let mut index = 0;
        text[0] = 0;
        let got = link.GetIconLocation(&mut text, &mut index);
        let icon = got.map_or_else(|_| "?".to_owned(), |()| words(&text));
        all.push(format!("icon {icon},{index}"));
        let flags = link.cast::<IShellLinkDataList>().and_then(|d| d.GetFlags());
        all.push(format!(
            "key {:?} window {:?} flags {:x?}",
            link.GetHotkey().ok(),
            link.GetShowCmd().ok().map(|s| s.0),
            flags.ok().map(|f| f & MEANT)
        ));
        let store = link.cast::<IPropertyStore>();
        if let Ok(id) = store.and_then(|s| s.GetValue(&APP)) {
            let mut name = PWSTR::null();
            if windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&id)
                .map(|n| name = n)
                .is_ok()
            {
                all.push(format!("app {}", name.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(name.0.cast_const().cast()));
            }
        }
        Ok(all.join(" | "))
    }
}

/// The flags of a shortcut (`SHELL_LINK_DATA_FLAGS`) that say what it does:
/// run by an installer (`SLDF_HAS_DARWINID`), in a memory of its own, as
/// another user (`SLDF_RUNAS_USER`). The others say how it is written.
#[cfg(windows)]
const MEANT: u32 = 0x1000 | 0x400 | 0x2000;

#[cfg(not(windows))]
fn shortcut(_path: &Path) -> Result<String, String> {
    Err("only on Windows".to_owned())
}

/// How long the file at `path` is and what it holds (SHA-256), read in
/// parts: a desktop may have large ones.
fn sum(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut all = ring::digest::Context::new(&ring::digest::SHA256);
    let mut part = vec![0u8; 1 << 20];
    let mut long = 0u64;
    loop {
        let n = file.read(&mut part)?;
        if n == 0 {
            break;
        }
        all.update(&part[..n]);
        long += n as u64;
    }
    let all = all.finish();
    let hex: String = all.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{long} bytes, {hex}"))
}

/// Whether a file's content is not on this PC (OneDrive keeps it).
#[cfg(windows)]
fn in_the_cloud(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    /// `FILE_ATTRIBUTE_OFFLINE`, `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
    const AWAY: u32 = 0x1000 | 0x40_0000;
    meta.file_attributes() & AWAY != 0
}

#[cfg(not(windows))]
fn in_the_cloud(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Whether a file is VANTA's by its name, a former name of it included.
fn ours(name: &str) -> bool {
    let name = name.to_lowercase();
    ["vanta", "tztrig", "tzt-rig", "tzt_rig", "3zt"]
        .iter()
        .any(|w| name.contains(w))
}

/// VANTA's among the trace sessions `logman` lists, one a line: its name,
/// then its kind and its state, in Windows' language.
fn sessions(list: &str) -> Vec<&str> {
    list.lines()
        .filter_map(|line| line.split_once("  "))
        .map(|(name, _)| name)
        .filter(|name| ours(name))
        .collect()
}

#[cfg(not(windows))]
fn look() -> Result<Facts, String> {
    Err("only on Windows".to_owned())
}

#[cfg(windows)]
fn look() -> Result<Facts, String> {
    let mut facts = Facts::new();
    windows_side::files(&mut facts);
    windows_side::registry(&mut facts);
    windows_side::by_command(&mut facts);
    windows_side::icon_names(&mut facts);
    windows_side::tray_icons(&mut facts);
    windows_side::services(&mut facts);
    windows_side::tasks(&mut facts)?;
    windows_side::traces(&mut facts);
    let plan = vanta_core::tweaks::active_plan().unwrap_or_default();
    facts.insert("power plan".to_owned(), plan);
    Ok(facts)
}

#[cfg(windows)]
mod windows_side {
    use super::{add_files, ours, Facts, UNREAD};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use vanta_core::ledger::migrate::NOTIFY_ICONS;
    use vanta_core::ledger::windows::Windows;
    use vanta_core::ledger::{System, Target, Value};
    use vanta_core::tweaks::{catalog, Hive, Op};
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, HKEY_USERS, KEY_READ, KEY_WOW64_64KEY,
    };
    use winreg::RegKey;

    /// Where VANTA's files and folders are, or were in an earlier version:
    /// a folder others use too, of which only what is VANTA's counts.
    const SHARED: [&str; 10] = [
        "%ProgramFiles%",
        "%ProgramFiles(x86)%",
        "%ProgramData%",
        "%LOCALAPPDATA%",
        "%LOCALAPPDATA%/Programs",
        "%APPDATA%",
        "%TEMP%",
        "%SystemRoot%/Temp",
        // The screens' colour profiles.
        "%SystemRoot%/System32/spool/drivers/color",
        "%SystemDrive%",
    ];

    /// Folders whose whole content counts: the Start menu's lists, what
    /// starts with Windows, the pictures of tiles, and the desktops, where
    /// VANTA's icon looks change other programs' shortcuts.
    const WHOLE: [&str; 6] = [
        "%PUBLIC%/Desktop",
        "%USERPROFILE%/Desktop",
        "%OneDrive%/Desktop",
        "%APPDATA%/Microsoft/Windows/Start Menu/Programs",
        "%ProgramData%/Microsoft/Windows/Start Menu/Programs",
        "%APPDATA%/Microsoft/Internet Explorer/Quick Launch/User Pinned/TaskBar",
    ];

    /// Keys whose every value counts, those under them too.
    const KEYS: [(Hive, &str); 36] = [
        (Hive::User, r"SOFTWARE\VANTA"),
        (Hive::Machine, r"SOFTWARE\VANTA"),
        (Hive::User, r"Control Panel\Colors"),
        (Hive::User, r"Control Panel\Cursors"),
        (Hive::User, r"Control Panel\Desktop"),
        (Hive::User, r"Control Panel\Keyboard"),
        (Hive::User, r"Control Panel\Mouse"),
        (Hive::User, r"Control Panel\Accessibility"),
        (Hive::User, r"Software\Classes\AppUserModelId"),
        (Hive::User, r"Software\Classes\Drive\shell"),
        (Hive::User, r"Software\Classes\Directory\shell"),
        (
            Hive::User,
            r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}",
        ),
        (
            Hive::User,
            r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}",
        ),
        (Hive::User, r"Software\Microsoft\Windows\DWM"),
        // Which colour profile each screen has.
        (
            Hive::User,
            r"Software\Microsoft\Windows NT\CurrentVersion\ICM",
        ),
        (Hive::User, r"Software\Microsoft\Windows\CurrentVersion\Run"),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\DesktopSpotlight\Settings",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\App Paths",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3",
        ),
        (
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects",
        ),
        (
            Hive::Machine,
            r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps",
        ),
        (
            Hive::Machine,
            r"SYSTEM\CurrentControlSet\Services\EventLog\Application\VANTA",
        ),
    ];

    /// Every microphone, and under each its effects.
    const MICROPHONES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";
    const EFFECTS: &str = "FxProperties";

    /// `%NAME%/rest` as a path, when Windows has the variable.
    fn place(written: &str) -> Option<PathBuf> {
        let (name, rest) = written.strip_prefix('%')?.split_once('%')?;
        let base = std::env::var_os(name)?;
        let mut path = PathBuf::from(base);
        if path.as_os_str().to_string_lossy().ends_with(':') {
            path.push("\\");
        }
        for part in rest.split('/').filter(|p| !p.is_empty()) {
            path.push(part);
        }
        Some(path)
    }

    pub fn files(facts: &mut Facts) {
        let leaving = leaving();
        for written in SHARED {
            let Some(folder) = place(written) else {
                continue;
            };
            for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if ours(&name) && !goes(&leaving, &e.path()) {
                    add_files(facts, &e.path(), &format!("{written}/{name}"));
                }
            }
        }
        for written in WHOLE {
            if let Some(folder) = place(written) {
                add_files(facts, &folder, written);
            }
        }
    }

    /// What Windows deletes when it starts again: the running uninstaller,
    /// a library a program still has open. Pairs: a file, and nothing for
    /// its new name. Or when the person signs in, which needs no
    /// administrator: a command that runs once.
    fn leaving() -> Vec<String> {
        let all: Vec<String> = open(
            Hive::Machine,
            r"SYSTEM\CurrentControlSet\Control\Session Manager",
        )
        .and_then(|k| k.get_raw_value("PendingFileRenameOperations").ok())
        .map(|v| {
            let wide: Vec<u16> = v
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            wide.split(|&c| c == 0)
                .map(String::from_utf16_lossy)
                .collect()
        })
        .unwrap_or_default();
        let once = open(
            Hive::User,
            r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
        );
        let once = once.iter().flat_map(|k| {
            k.enum_values()
                .flatten()
                .filter_map(|(name, _)| deletes(&name, &k.get_value::<String, _>(&name).ok()?))
                .collect::<Vec<_>>()
        });
        deleted(&all).into_iter().chain(once).collect()
    }

    /// What VANTA's `command` that runs once deletes.
    pub fn deletes(name: &str, command: &str) -> Option<String> {
        let how = command
            .strip_prefix("cmd.exe /d /q /c ")
            .filter(|_| name.starts_with("VANTA "))?;
        let path = how
            .strip_prefix("del /q \"")
            .or_else(|| how.strip_prefix("rd \""))?;
        path.strip_suffix('"').map(str::to_owned)
    }

    /// Of Windows' pairs, the files that are deleted, not renamed.
    pub fn deleted(pairs: &[String]) -> Vec<String> {
        pairs
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|p| !p[0].is_empty() && p[1].is_empty())
            .filter_map(|p| p[0].split_once(r"\??\").map(|(_, path)| path.to_owned()))
            .collect()
    }

    fn goes(leaving: &[String], path: &Path) -> bool {
        leaving
            .iter()
            .any(|l| Path::new(l).as_os_str().eq_ignore_ascii_case(path))
    }

    fn hive(h: Hive) -> (RegKey, &'static str) {
        match h {
            Hive::User => (RegKey::predef(HKEY_CURRENT_USER), "HKCU"),
            Hive::Machine => (RegKey::predef(HKEY_LOCAL_MACHINE), "HKLM"),
            Hive::DefaultUser => (RegKey::predef(HKEY_USERS), "HKU"),
        }
    }

    fn open(h: Hive, path: &str) -> Option<RegKey> {
        opened(h, path).ok()
    }

    fn opened(h: Hive, path: &str) -> std::io::Result<RegKey> {
        let path = match h {
            Hive::DefaultUser => format!(r".DEFAULT\{path}"),
            _ => path.to_owned(),
        };
        hive(h)
            .0
            .open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
    }

    /// Adds every value of `key`, and of the keys under it.
    fn add_key(facts: &mut Facts, key: &RegKey, name: &str) {
        facts.insert(format!("key {name}"), String::new());
        for (value, data) in key.enum_values().flatten() {
            facts.insert(
                format!("value {name}|{value}"),
                format!("{:?} {}", data.vtype, hex(&data.bytes)),
            );
        }
        for sub in key.enum_keys().flatten() {
            let name = format!(r"{name}\{sub}");
            match key.open_subkey_with_flags(&sub, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => add_key(facts, &k, &name),
                Err(e) => {
                    facts.insert(format!("key {name}"), format!("{UNREAD}{e}"));
                }
            }
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn registry(facts: &mut Facts) {
        for (h, path) in KEYS {
            let name = format!(r"{}\{path}", hive(h).1);
            match opened(h, path) {
                Ok(key) => add_key(facts, &key, &name),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    facts.insert(format!("key {name}"), format!("{UNREAD}{e}"));
                }
            }
        }
        for tweak in catalog::all() {
            for op in &tweak.ops {
                // What 0.1.0 changed and this version does not counts too.
                let op: &Op = match op {
                    Op::Dropped(op) => op,
                    op => op,
                };
                let Op::Reg {
                    hive: h,
                    path,
                    name,
                    ..
                } = op
                else {
                    continue;
                };
                let value = open(*h, path)
                    .and_then(|k| k.get_raw_value(name).ok())
                    .map_or_else(
                        || "none".to_owned(),
                        |v| format!("{:?} {}", v.vtype, hex(&v.bytes)),
                    );
                facts.insert(format!(r"value {}\{path}|{name}", hive(*h).1), value);
            }
        }
        let all = open(Hive::Machine, MICROPHONES);
        for id in all.iter().flat_map(|k| k.enum_keys().flatten()) {
            let path = format!(r"{MICROPHONES}\{id}\{EFFECTS}");
            if let Some(key) = open(Hive::Machine, &path) {
                add_key(facts, &key, &format!(r"HKLM\{path}"));
            }
        }
        // VANTA's classes, whatever their names: what runs from its folder.
        let classes = open(Hive::Machine, r"SOFTWARE\Classes\CLSID");
        for id in classes.iter().flat_map(|k| k.enum_keys().flatten()) {
            let path = format!(r"SOFTWARE\Classes\CLSID\{id}\InprocServer32");
            let library = open(Hive::Machine, &path)
                .and_then(|k| k.get_value::<String, _>("").ok())
                .unwrap_or_default();
            if ours(&library) {
                facts.insert(format!(r"key HKLM\{path}"), library);
            }
        }
    }

    /// What the ledger reads `target` as, for a fact.
    fn read(target: &Target) -> String {
        match Windows.read(target) {
            Ok(Value::Flag { on: true }) => "on".to_owned(),
            Ok(Value::Flag { on: false }) => "off".to_owned(),
            Ok(other) => format!("{other:?}"),
            Err(e) => format!("{UNREAD}{e}"),
        }
    }

    /// The tweaks made by a command (hibernation), as their check reads
    /// them.
    pub fn by_command(facts: &mut Facts) {
        for tweak in catalog::all() {
            if tweak.ops.iter().any(|op| matches!(op, Op::Cmd { .. })) {
                let target = Target::TweakCommand {
                    tweak: tweak.id.to_owned(),
                };
                facts.insert(format!("tweak {}", tweak.id), read(&target));
            }
        }
    }

    /// Whether the desktop shows the names under its icons.
    pub fn icon_names(facts: &mut Facts) {
        let shown = read(&Target::IconNames);
        facts.insert("names under the desktop icons".to_owned(), shown);
    }

    /// Whether each tray icon is out on the taskbar, VANTA's own aside
    /// ([`super::TRAY_OF_OURS`]). Only the switch: Windows writes the rest
    /// of an entry again as the icon changes.
    pub fn tray_icons(facts: &mut Facts) {
        let Some(all) = open(Hive::User, NOTIFY_ICONS) else {
            return;
        };
        for id in all.enum_keys().flatten() {
            let Ok(key) = all.open_subkey_with_flags(&id, KEY_READ) else {
                continue;
            };
            let program: String = key.get_value("ExecutablePath").unwrap_or_default();
            if ours(&program) {
                continue;
            }
            let out = key
                .get_value::<u32, _>("IsPromoted")
                .map_or_else(|_| "none".to_owned(), |on| on.to_string());
            facts.insert(format!("tray icon {id} {program}"), out);
        }
    }

    /// A service's copy for one sign-in, which goes with it (its name ends
    /// in the sign-in's number).
    const FOR_ONE_SIGN_IN: u32 = 0x80;

    /// How each service starts, and what it runs: VANTA adds one, and its
    /// tweaks change others.
    pub fn services(facts: &mut Facts) {
        let Some(all) = open(Hive::Machine, r"SYSTEM\CurrentControlSet\Services") else {
            return;
        };
        for name in all.enum_keys().flatten() {
            let key = match all.open_subkey_with_flags(&name, KEY_READ) {
                Ok(key) => key,
                Err(e) => {
                    facts.insert(format!("service {name}"), format!("{UNREAD}{e}"));
                    continue;
                }
            };
            let Ok(start) = key.get_value::<u32, _>("Start") else {
                continue;
            };
            let kind = key.get_value::<u32, _>("Type").unwrap_or_default();
            if kind & FOR_ONE_SIGN_IN != 0 {
                continue;
            }
            // Whether an automatic one waits until Windows has started.
            let late = key.get_value::<u32, _>("DelayedAutostart");
            let late = if late.unwrap_or_default() == 0 {
                ""
            } else {
                " delayed"
            };
            let runs: String = key.get_value("ImagePath").unwrap_or_default();
            facts.insert(format!("service {name}"), format!("{start}{late} {runs}"));
        }
    }

    /// The trace sessions of VANTA's that run: one nobody reads any more
    /// keeps every program from counting frames.
    pub fn traces(facts: &mut Facts) {
        let said = Command::new("logman.exe").args(["query", "-ets"]).output();
        match said {
            Ok(out) if out.status.success() => {
                for name in super::sessions(&String::from_utf8_lossy(&out.stdout)) {
                    facts.insert(format!("trace session {name}"), "runs".to_owned());
                }
            }
            Ok(out) => {
                facts.insert(
                    "trace sessions".to_owned(),
                    format!("{UNREAD}{}", out.status),
                );
            }
            Err(e) => {
                facts.insert("trace sessions".to_owned(), format!("{UNREAD}{e}"));
            }
        }
    }

    /// Every scheduled task by its path, and whether it is on.
    pub fn tasks(facts: &mut Facts) -> Result<(), String> {
        let out = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "Get-ScheduledTask | ForEach-Object { $_.TaskPath + $_.TaskName + \"`t\" + $_.Settings.Enabled }",
            ])
            .output()
            .map_err(|e| format!("Get-ScheduledTask: {e}"))?;
        if !out.status.success() {
            return Err(format!("Get-ScheduledTask ended with {}", out.status));
        }
        add_tasks(facts, &String::from_utf8_lossy(&out.stdout));
        Ok(())
    }

    /// The tasks of `list`: one a line, its path and whether it is on.
    pub fn add_tasks(facts: &mut Facts, list: &str) {
        for line in list.lines() {
            if let Some((path, on)) = line.trim_end().split_once('\t') {
                if !path.starts_with(super::UPDATE_TASKS) {
                    facts.insert(format!("task {path}"), on.to_owned());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(all: &[(&str, &str)]) -> Facts {
        all.iter()
            .map(|(p, w)| ((*p).to_owned(), (*w).to_owned()))
            .collect()
    }

    #[test]
    fn what_is_written_is_read_again() {
        let all = facts(&[
            (r"value HKCU\Software\A|name", "REG_SZ 41"),
            ("file %TEMP%/a\tb", "line one\r\nline two"),
        ]);
        assert!(differences(&read(&written(&all)), &all, false).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_updates_own_tasks_are_passed_over() {
        let mut all = Facts::new();
        let list =
            "\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Work\tTrue\r\n\\VANTA\tTrue\r\n";
        windows_side::add_tasks(&mut all, list);
        assert_eq!(all, facts(&[(r"task \VANTA", "True")]));
    }

    #[cfg(windows)]
    #[test]
    fn what_goes_when_windows_starts_again_is_told_from_what_is_renamed() {
        let pairs = [
            r"*1\??\C:\Windows\Temp\vanta-uninstall-7.exe",
            "",
            r"\??\C:\a.tmp",
            r"!\??\C:\a.dll",
            "",
        ]
        .map(str::to_owned);
        assert_eq!(
            windows_side::deleted(&pairs),
            [r"C:\Windows\Temp\vanta-uninstall-7.exe"]
        );
        let once = |name, command| windows_side::deletes(name, command);
        assert_eq!(
            once("VANTA a.dll", r#"cmd.exe /d /q /c del /q "C:\T\a.dll""#).as_deref(),
            Some(r"C:\T\a.dll")
        );
        assert_eq!(
            once("VANTA b", r#"cmd.exe /d /q /c rd "C:\T\b""#).as_deref(),
            Some(r"C:\T\b")
        );
        assert_eq!(once("VANTA c", r"C:\T\c.exe"), None);
        assert_eq!(once("Other", r#"cmd.exe /d /q /c rd "C:\T\b""#), None);
    }

    #[test]
    fn every_kind_of_difference_is_told() {
        let before = facts(&[("a", "1"), ("b", "2"), ("c", "3")]);
        let now = facts(&[("a", "1"), ("b", "9"), ("d", "4")]);
        assert_eq!(
            differences(&before, &now, false),
            ["changed: b: 2 -> 9", "gone: c (was 3)", "new: d = 4"]
        );
    }

    #[test]
    fn a_trace_session_of_ours_is_found_in_the_list() {
        let list = "\r\nData Collector Set                      Type                          Status\r\n\
                    -----------------------------------------------------------------------------\r\n\
                    Eventlog-Security                       Trace                         Running\r\n\
                    VANTA-FPS                               Trace                         Running\r\n\
                    \r\nThe command completed successfully.\r\n";
        assert_eq!(sessions(list), ["VANTA-FPS"]);
    }

    /// A place that could not be read is no difference, and is named.
    #[test]
    fn what_could_not_be_read_is_told() {
        let before = facts(&[("a", "1"), ("b", "not read: refused")]);
        let now = facts(&[("a", "1"), ("b", "not read: refused"), (r"c\d", "2")]);
        assert_eq!(differences(&before, &now, false).len(), 1);
        let blind = unread(&before, &now);
        assert_eq!(blind.into_iter().collect::<Vec<_>>(), ["b: refused"]);
    }

    /// Hibernation is changed by a command: it is looked at all the same.
    #[cfg(windows)]
    #[test]
    fn what_a_command_changes_is_written_down() {
        let mut all = Facts::new();
        windows_side::by_command(&mut all);
        let what = all.get("tweak hibernate_off").expect("looked at");
        assert!(["on", "off"].contains(&what.as_str()) || what.starts_with(UNREAD));
    }

    #[test]
    fn the_users_settings_may_stay_when_they_are_kept() {
        let before = Facts::new();
        let now = facts(&[
            ("file %APPDATA%/com.vanta.app/settings.json", "9 bytes"),
            ("file %LOCALAPPDATA%/VANTA", "folder"),
        ]);
        assert_eq!(
            differences(&before, &now, true),
            ["new: file %LOCALAPPDATA%/VANTA = folder"]
        );
        assert_eq!(differences(&before, &now, false).len(), 2);
    }

    /// A shortcut to Notepad with `arguments`, at `path`.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    fn make_shortcut(path: &Path, arguments: &str) {
        use windows::core::{Interface, HSTRING};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let exe = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("notepad.exe");
        // SAFETY: COM on this thread; every text outlives its call.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(exe.as_os_str())).unwrap();
            link.SetArguments(&HSTRING::from(arguments)).unwrap();
            let file: IPersistFile = link.cast().unwrap();
            file.Save(&HSTRING::from(path.as_os_str()), true).unwrap();
        }
    }

    #[test]
    #[cfg(windows)]
    fn a_shortcut_is_the_same_when_it_has_its_icon_back() {
        use vanta_core::ledger::windows::Windows;
        use vanta_core::ledger::{Change, System, Target, Value};
        let dir = std::env::temp_dir().join(format!("xtask-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("A.lnk");
        make_shortcut(&link, "one.txt");
        let before = content(&link).unwrap();
        assert!(before.contains("notepad.exe | item "), "{before}");
        assert!(before.contains("with one.txt"), "{before}");
        let icon = |value| Change {
            target: Target::ShortcutIcon { path: link.clone() },
            value,
        };
        let other = Value::Icon {
            path: r"%windir%\system32\shell32.dll".to_owned(),
            index: 4,
        };
        assert_eq!(Windows.write(&[icon(other)]), [None]);
        assert_ne!(content(&link).unwrap(), before, "another icon is seen");
        assert_eq!(Windows.write(&[icon(Value::Missing)]), [None]);
        assert_eq!(content(&link).unwrap(), before);
        make_shortcut(&link, "two.txt");
        assert_ne!(content(&link).unwrap(), before, "it opens another file");
        // What is no shortcut but its name is a file as any other.
        std::fs::write(&link, b"abc").unwrap();
        assert!(content(&link).unwrap().starts_with("3 bytes, ba7816bf"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_is_written_down_with_all_that_is_in_it() {
        let dir = std::env::temp_dir().join(format!("xtask-clean-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in").join("x.txt"), b"abc").unwrap();
        let mut all = Facts::new();
        add_files(&mut all, &dir, "%T%");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            all.keys().map(String::as_str).collect::<Vec<_>>(),
            ["file %T%", "file %T%/in", "file %T%/in/x.txt"]
        );
        assert!(all["file %T%/in/x.txt"].starts_with("3 bytes, ba7816bf"));
    }
}
