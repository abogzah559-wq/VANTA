//! The ledger's [`System`] on Windows: every way VANTA changes Windows is
//! here, and nowhere else (`cargo xtask ledger-check`).
//!
//! A registry value is read and written exactly (its type and bytes); no
//! value is [`Value::Missing`], and writing that removes the value (a key
//! VANTA made stays, empty, as 0.1.0 left it). A service's start type is
//! read from its registry key and set with `sc.exe`, which also stops a
//! service made disabled and starts one made automatic, as 0.1.0 did. A
//! shortcut's icon is set through its link (a `.url` file: its
//! `IconFile` lines), the wallpaper, the taskbar's auto-hide and the
//! names under the desktop's icons through the shell, a catalog command
//! tweak by running its commands, the active power plan with `powercfg`,
//! whether a scheduled task runs through the Task Scheduler.
//!
//! Changing the machine's values, services and commands needs
//! administrator rights: without them the write fails and says so.

#![allow(unsafe_code)]

use super::{Change, Hive, System, Target, Value};
use crate::aside::aside;
use crate::tweaks::{self, catalog, Op};
use std::path::Path;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::Registry::*;

/// Windows itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct Windows;

impl System for Windows {
    fn read(&self, target: &Target) -> Result<Value, String> {
        match target {
            Target::Registry { hive, key, name } => read_value(*hive, key, name),
            Target::Service { name } => service(name),
            Target::File { path } => match std::fs::read(path) {
                Ok(bytes) => Ok(Value::Bytes { bytes }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Missing),
                Err(e) => Err(e.to_string()),
            },
            Target::ShortcutIcon { path } => {
                let _com = Com::new();
                let (path, index) = icon(path)?;
                Ok(if path.is_empty() {
                    Value::Missing
                } else {
                    Value::Icon { path, index }
                })
            }
            Target::Wallpaper => wallpaper().map(|path| {
                if path.is_empty() {
                    Value::Missing
                } else {
                    Value::Path { path }
                }
            }),
            Target::TaskbarAutoHide => Ok(Value::Flag { on: auto_hide() }),
            Target::TweakCommand { tweak } => {
                let t = catalog::find(tweak).ok_or("not in the catalog")?;
                let check = t.check.ok_or("no way to read it")?;
                check()
                    .map(|on| Value::Flag { on })
                    .ok_or_else(|| "cannot be read".to_owned())
            }
            Target::PowerPlan => tweaks::active_plan()
                .map(|guid| Value::Plan { guid })
                .ok_or_else(|| "cannot be read".to_owned()),
            Target::Desktop => aside(desktop::read),
            Target::IconNames => aside(names::shown).map(|on| Value::Flag { on }),
            Target::Task { path } => {
                let _com = Com::new();
                task::enabled(path).map(|on| Value::Flag { on })
            }
        }
    }

    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
        changes.iter().map(|c| write(c).err()).collect()
    }

    fn gone(&self, change: &Change) -> bool {
        match (&change.target, &change.value) {
            // Its drive is there, and it is not.
            (Target::ShortcutIcon { path }, _) => {
                path.ancestors().last().is_some_and(Path::is_dir)
                    && matches!(path.try_exists(), Ok(false))
            }
            (Target::Service { name }, value) => {
                *value != Value::Missing && matches!(service(name), Ok(Value::Missing))
            }
            (Target::Task { path }, _) => {
                let _com = Com::new();
                task::is_gone(path)
            }
            (Target::PowerPlan, Value::Plan { guid }) => {
                let key =
                    format!(r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\{guid}");
                !has_key(Hive::Machine, &key)
            }
            _ => false,
        }
    }
}

fn write(c: &Change) -> Result<(), String> {
    let wrong = || format!("{} cannot hold {:?}", c.target, c.value);
    match (&c.target, &c.value) {
        (Target::Registry { hive, key, name }, Value::Missing) => delete_value(*hive, key, name),
        (Target::Registry { hive, key, name }, Value::Registry { kind, bytes }) => {
            write_value(*hive, key, name, *kind, bytes)
        }
        (Target::Service { name }, Value::Start { code, delayed }) => {
            set_service(name, *code, *delayed)
        }
        // A shortcut in place, as its icon (`set_icon`).
        (Target::File { path }, Value::Bytes { bytes }) if is_link(path) => {
            std::fs::write(path, bytes).map_err(|e| e.to_string())
        }
        (Target::File { path }, Value::Bytes { bytes }) => {
            crate::settings::write_whole(path, bytes).map_err(|e| e.to_string())
        }
        (Target::File { path }, Value::Missing) => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        },
        (Target::ShortcutIcon { path }, Value::Icon { path: icon, index }) => {
            let _com = Com::new();
            set_icon(path, icon, *index)
        }
        (Target::ShortcutIcon { path }, Value::Missing) => {
            let _com = Com::new();
            set_icon(path, "", 0)
        }
        (Target::Wallpaper, Value::Path { path }) => set_wallpaper(path),
        (Target::Wallpaper, Value::Missing) => set_wallpaper(""),
        (Target::TaskbarAutoHide, Value::Flag { on }) => {
            set_auto_hide(*on);
            if *on {
                Ok(())
            } else {
                forget_auto_hide(SAVED_TASKBAR)
            }
        }
        (Target::PowerPlan, Value::Plan { guid }) => tweaks::set_plan(guid),
        (Target::IconNames, Value::Flag { on }) => aside(|| names::show(*on)),
        (Target::Task { path }, Value::Flag { on }) => {
            let _com = Com::new();
            task::enable(path, *on)
        }
        (
            Target::Desktop,
            Value::Desktop {
                pictures,
                fit,
                slideshow,
                spotlight,
            },
        ) => aside(|| desktop::write(pictures, *fit, slideshow.as_ref(), *spotlight)),
        (Target::TweakCommand { tweak }, Value::Flag { on }) => {
            let t = catalog::find(tweak).ok_or("not in the catalog")?;
            for op in &t.ops {
                if let Op::Cmd { on: c_on, off } = op {
                    tweaks::sys::run(if *on { c_on } else { off })?;
                }
            }
            Ok(())
        }
        _ => Err(wrong()),
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The root key and the path under it.
fn place(h: Hive, key: &str) -> (HKEY, Vec<u16>) {
    match h {
        Hive::User => (HKEY_CURRENT_USER, wide(key)),
        Hive::Machine => (HKEY_LOCAL_MACHINE, wide(key)),
        Hive::DefaultUser => (HKEY_USERS, wide(&format!(r".DEFAULT\{key}"))),
    }
}

/// An open key, closed when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a key this module opened, closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Opens `key`; `None` when it is not there.
fn open(h: Hive, key: &str, access: REG_SAM_FLAGS) -> Result<Option<Key>, String> {
    let (root, path) = place(h, key);
    let mut k = HKEY::default();
    // SAFETY: a NUL-terminated path; the key is closed by `Key`.
    let r = unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), Some(0), access, &mut k) };
    match r {
        ERROR_SUCCESS => Ok(Some(Key(k))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        e => Err(format!("{key}: error {}", e.0)),
    }
}

/// A registry value, exactly.
fn read_value(h: Hive, key: &str, name: &str) -> Result<Value, String> {
    let Some(k) = open(h, key, KEY_QUERY_VALUE)? else {
        return Ok(Value::Missing);
    };
    let n = wide(name);
    let mut bytes = vec![0u8; 256];
    loop {
        let mut kind = REG_VALUE_TYPE(0);
        let mut len = bytes.len() as u32;
        // SAFETY: the buffer and its length match; `n` is NUL-terminated.
        let r = unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut kind),
                Some(bytes.as_mut_ptr()),
                Some(&mut len),
            )
        };
        match r {
            ERROR_SUCCESS => {
                bytes.truncate(len as usize);
                return Ok(Value::Registry {
                    kind: kind.0,
                    bytes,
                });
            }
            ERROR_MORE_DATA => bytes.resize(len as usize, 0),
            ERROR_FILE_NOT_FOUND => return Ok(Value::Missing),
            e => return Err(format!(r"{key}\{name}: error {}", e.0)),
        }
    }
}

fn write_value(h: Hive, key: &str, name: &str, kind: u32, bytes: &[u8]) -> Result<(), String> {
    let (root, path) = place(h, key);
    let n = wide(name);
    let mut k = HKEY::default();
    // SAFETY: NUL-terminated strings; the key is closed by `Key`.
    let r = unsafe {
        RegCreateKeyExW(
            root,
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut k,
            None,
        )
    };
    if r != ERROR_SUCCESS {
        return Err(format!("{key}: error {}", r.0));
    }
    let k = Key(k);
    // SAFETY: the bytes are the value's; `n` is NUL-terminated.
    let r = unsafe {
        RegSetValueExW(
            k.0,
            PCWSTR(n.as_ptr()),
            None,
            REG_VALUE_TYPE(kind),
            Some(bytes),
        )
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(r"{key}\{name}: error {}", r.0))
    }
}

fn delete_value(h: Hive, key: &str, name: &str) -> Result<(), String> {
    let Some(k) = open(h, key, KEY_SET_VALUE)? else {
        return Ok(());
    };
    let n = wide(name);
    // SAFETY: an open key; `n` is NUL-terminated.
    match unsafe { RegDeleteValueW(k.0, PCWSTR(n.as_ptr())) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(format!(r"{key}\{name}: error {}", e.0)),
    }
}

/// A service's start type, from its key; no key: no service.
/// Whether there is such a key; one that cannot be opened is.
fn has_key(h: Hive, key: &str) -> bool {
    !matches!(open(h, key, KEY_QUERY_VALUE), Ok(None))
}

fn service(name: &str) -> Result<Value, String> {
    let key = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
    let start = read_value(Hive::Machine, &key, "Start")?;
    let Some(code) = start.as_dword() else {
        return Ok(Value::Missing);
    };
    let delayed = read_value(Hive::Machine, &key, "DelayedAutostart")?
        .as_dword()
        .unwrap_or(0);
    Ok(Value::Start {
        code,
        delayed: code == 2 && delayed != 0,
    })
}

fn set_service(name: &str, code: u32, delayed: bool) -> Result<(), String> {
    let start = match (code, delayed) {
        (0, _) => "boot",
        (1, _) => "system",
        (2, false) => "auto",
        (2, true) => "delayed-auto",
        (3, _) => "demand",
        (4, _) => "disabled",
        _ => return Err(format!("service {name}: no start type {code}")),
    };
    tweaks::sys::run(&["sc.exe", "config", name, "start=", start])?;
    match code {
        2 => {
            let _ = tweaks::sys::run(&["sc.exe", "start", name]);
        }
        4 => {
            let _ = tweaks::sys::run(&["sc.exe", "stop", name]);
        }
        _ => {}
    }
    Ok(())
}

/// COM on this thread while it lives.
struct Com(bool);

impl Com {
    fn new() -> Com {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: no reserved argument; balanced in Drop on this thread.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `new`.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// A shortcut file (`.lnk` or `.url`), which Explorer shows.
fn is_link(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}

fn is_url(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("url"))
}

/// A `.lnk`'s link object, loaded from `path`.
fn link(
    path: &Path,
    write: bool,
) -> Result<
    (
        windows::Win32::UI::Shell::IShellLinkW,
        windows::Win32::System::Com::IPersistFile,
    ),
    String,
> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ, STGM_READWRITE,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: plain COM creation on a thread with COM set up (`Com`).
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
        .map_err(|e| e.to_string())?;
    let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
    let w = wide(&path.to_string_lossy());
    let mode = if write { STGM_READWRITE } else { STGM_READ };
    // SAFETY: `w` is NUL-terminated and outlives the call.
    unsafe { file.Load(PCWSTR(w.as_ptr()), mode) }
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((link, file))
}

/// Where a shortcut takes its icon from ("" when from its target).
fn icon(path: &Path) -> Result<(String, i32), String> {
    if is_url(path) {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(url::icon(&bytes));
    }
    let (link, _file) = link(path, false)?;
    let mut buf = [0u16; 1024];
    let mut index = 0i32;
    // SAFETY: `buf` and `index` are live out-params of the given sizes.
    unsafe { link.GetIconLocation(&mut buf, &mut index) }.map_err(|e| e.to_string())?;
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok((String::from_utf16_lossy(&buf[..n]), index))
}

/// The text of a `.url` file. Windows reads one as any INI file: in the
/// PC's old code page (Arabic's own, on an Arabic PC), unless it begins with
/// UTF-16's mark. Everything in it but the icon is the shortcut's own and
/// stays as it is, byte for byte.
pub mod url {
    use windows::core::{BOOL, PCSTR};
    use windows::Win32::Globalization::{
        MultiByteToWideChar, WideCharToMultiByte, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS,
        WC_NO_BEST_FIT_CHARS,
    };

    const MARK: [u8; 2] = [0xFF, 0xFE];

    /// The icon's file ("": none of its own) and number.
    pub fn icon(bytes: &[u8]) -> (String, i32) {
        let text = text(bytes);
        let of = |name: &str| {
            let line = text.lines().find(|l| is(l.as_bytes(), name))?;
            Some(line.split_once('=')?.1.trim().to_owned())
        };
        let index = of("IconIndex").and_then(|v| v.parse().ok());
        (of("IconFile").unwrap_or_default(), index.unwrap_or(0))
    }

    /// The file with this icon ("": without one of its own).
    pub fn with_icon(bytes: &[u8], icon: &str, index: i32) -> Vec<u8> {
        if !bytes.starts_with(&MARK) {
            if let Some(own) = old(icon) {
                return lines(bytes, &own, index);
            }
        }
        // The icon has letters the old code page does not.
        written(&lines(text(bytes).as_bytes(), icon.as_bytes(), index))
    }

    /// `text` as a `.url` file has it: in plain letters, else with the mark.
    pub fn file(text: &str) -> Vec<u8> {
        if text.is_ascii() {
            text.as_bytes().to_vec()
        } else {
            written(text.as_bytes())
        }
    }

    /// UTF-8 as UTF-16 with its mark.
    fn written(text: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(text);
        let wide = text.encode_utf16().flat_map(u16::to_le_bytes);
        MARK.into_iter().chain(wide).collect()
    }

    fn is(line: &[u8], name: &str) -> bool {
        let before = line.split(|b| *b == b'=').next().unwrap_or_default();
        before.len() < line.len() && before.trim_ascii().eq_ignore_ascii_case(name.as_bytes())
    }

    fn lines(text: &[u8], icon: &[u8], index: i32) -> Vec<u8> {
        let mut lines: Vec<&[u8]> = text
            .split(|b| *b == b'\n')
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
            .filter(|l| !is(l, "IconFile") && !is(l, "IconIndex"))
            .collect();
        // After the last line's end there is no other.
        lines.pop_if(|l| l.is_empty());
        let icon = [b"IconFile=", icon].concat();
        let index = format!("IconIndex={index}");
        if icon.len() > b"IconFile=".len() {
            let head = |l: &&[u8]| l.trim_ascii().eq_ignore_ascii_case(b"[InternetShortcut]");
            let at = lines.iter().position(head).map_or(lines.len(), |i| i + 1);
            lines.insert(at, index.as_bytes());
            lines.insert(at, &icon);
        }
        let mut out = lines.join(&b"\r\n"[..]);
        out.extend_from_slice(b"\r\n");
        out
    }

    /// What the file says. UTF-8 without a mark, which VANTA 0.1.0 wrote, is
    /// taken for what it is.
    pub fn text(bytes: &[u8]) -> String {
        if let Some(wide) = bytes.strip_prefix(&MARK) {
            let wide = wide
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes(*b));
            return String::from_utf16_lossy(&wide.collect::<Vec<_>>());
        }
        if let Ok(text) = std::str::from_utf8(bytes) {
            return text.to_owned();
        }
        let none = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        // SAFETY: the bytes and as much room as Windows says they need.
        unsafe {
            let long = MultiByteToWideChar(CP_ACP, none, bytes, None);
            let mut wide = vec![0u16; long.max(0) as usize];
            let long = MultiByteToWideChar(CP_ACP, none, bytes, Some(&mut wide));
            wide.truncate(long.max(0) as usize);
            String::from_utf16_lossy(&wide)
        }
    }

    /// `text` in the old code page, if that has all its letters and `read`
    /// knows them for what they are.
    fn old(text: &str) -> Option<Vec<u8>> {
        if text.is_ascii() {
            return Some(text.as_bytes().to_vec());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut other = BOOL(0);
        // SAFETY: the letters and as much room as Windows says they need.
        let bytes = unsafe {
            let how = WC_NO_BEST_FIT_CHARS;
            let long = WideCharToMultiByte(CP_ACP, how, &wide, None, PCSTR::null(), None);
            let mut bytes = vec![0u8; long.max(0) as usize];
            let to = Some(&mut bytes[..]);
            let other = Some(&raw mut other);
            let long = WideCharToMultiByte(CP_ACP, how, &wide, to, PCSTR::null(), other);
            bytes.truncate(long.max(0) as usize);
            bytes
        };
        (!other.as_bool() && self::text(&bytes) == text && std::str::from_utf8(&bytes).is_err())
            .then_some(bytes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A game's shortcut, its address with letters of an old code page.
        const GAME: &[u8] = b"[{000214A0}]\r\nProp3=19,0\r\n[InternetShortcut]\r\nIDList=\r\nURL=file:///C:/\xE3\xCD\xE3\xCF/a.exe\r\nIconIndex=2\r\nIconFile=C:\\\xE3\xCD\\a.ico\r\n";

        #[test]
        fn only_the_icon_changes_in_a_url_file() {
            let new = with_icon(GAME, r"C:\v\b.ico", 0);
            let right = b"[{000214A0}]\r\nProp3=19,0\r\n[InternetShortcut]\r\nIconFile=C:\\v\\b.ico\r\nIconIndex=0\r\nIDList=\r\nURL=file:///C:/\xE3\xCD\xE3\xCF/a.exe\r\n";
            assert_eq!(new, right);
            assert_eq!(icon(&new), (r"C:\v\b.ico".to_owned(), 0));
            // Without one, and as the hand of somebody else wrote it.
            let own = b"[internetshortcut]\nurl=steam://1\niconfile = x.ico\n";
            assert_eq!(icon(own).0, "x.ico");
            assert_eq!(
                with_icon(own, "", 0),
                b"[internetshortcut]\r\nurl=steam://1\r\n"
            );
        }

        /// No code page has all of these.
        const EVERY: &str = "C:\\\u{645}\u{62D}\u{645}\u{62F}\\\u{416}\\\u{56FE}\\a.ico";

        #[test]
        fn an_icon_whose_place_has_any_letters_is_found_again() {
            for was in [
                GAME.to_vec(),
                file("[InternetShortcut]\r\nURL=steam://\u{416}\r\n"),
            ] {
                let new = with_icon(&was, EVERY, 3);
                assert!(new.starts_with(&MARK));
                assert_eq!(icon(&new), (EVERY.to_owned(), 3));
                // The rest is what it was.
                let rest = |b: &[u8]| {
                    let text = text(b);
                    let all = text.lines().filter(|l| !l.starts_with("Icon"));
                    all.map(str::to_owned).collect::<Vec<_>>()
                };
                assert_eq!(rest(&new), rest(&was));
                // And back again.
                let (before, n) = icon(&was);
                assert_eq!(icon(&with_icon(&new, &before, n)), (before, n));
            }
        }
    }
}

/// Points the shortcut at `icon` (number `index`; "": its target's own)
/// and has Explorer draw it again.
fn set_icon(path: &Path, icon: &str, index: i32) -> Result<(), String> {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEITEM, SHCNF_PATHW};
    if is_url(path) {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // In place: a file written beside it and renamed over it would
        // show in the folder for a moment as a file Windows knows nothing
        // about (drawn as a blank page).
        std::fs::write(path, url::with_icon(&bytes, icon, index))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    } else {
        let (link, file) = link(path, true)?;
        let w = wide(icon);
        let p = wide(&path.to_string_lossy());
        // SAFETY: `w` and `p` are NUL-terminated and outlive the calls.
        unsafe {
            link.SetIconLocation(PCWSTR(w.as_ptr()), index)
                .and_then(|()| file.Save(PCWSTR(p.as_ptr()), true))
        }
        .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let p = wide(&path.to_string_lossy());
    // SAFETY: `p` is NUL-terminated and outlives the call.
    unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(p.as_ptr().cast()), None) };
    Ok(())
}

/// The desktop picture's file ("" for none).
fn wallpaper() -> Result<String, String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut buf = [0u16; 1024];
    // SAFETY: the buffer and its length in characters.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .map_err(|e| e.to_string())?;
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(String::from_utf16_lossy(&buf[..end]))
}

fn set_wallpaper(path: &str) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    };
    let mut w = wide(path);
    // SAFETY: a NUL-terminated path of ours, alive for the call.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(PWSTR(w.as_mut_ptr()).0.cast()),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
    .map_err(|e| format!("wallpaper: {e}"))
}

/// The desktop's background through Windows' `IDesktopWallpaper`.
/// The names under the desktop's icons: the desktop's folder view, found
/// as Explorer lists its own windows. Windows keeps the flag in the
/// desktop's view state (its `FFlags`); it is saved as soon as it is set,
/// so an Explorer ended by force keeps it too.
mod names {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, IServiceProvider, CLSCTX_LOCAL_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IFolderView2, IShellBrowser, IShellView, IShellWindows, SID_STopLevelBrowser, ShellWindows,
        FWF_HIDEFILENAMES, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };

    /// The flag that hides the names.
    const HIDDEN: u32 = FWF_HIDEFILENAMES.0 as u32;

    /// The desktop's view, as a view and as a folder view.
    fn view() -> windows::core::Result<(IShellView, IFolderView2)> {
        // SAFETY: COM calls on this thread (the caller started COM); each
        // interface is released on drop, `hwnd` lives across the call.
        unsafe {
            let windows: IShellWindows =
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let nothing = VARIANT::default();
            let mut hwnd = 0i32;
            let desktop = windows.FindWindowSW(
                &nothing,
                &nothing,
                SWC_DESKTOP,
                &mut hwnd,
                SWFO_NEEDDISPATCH,
            )?;
            let provider: IServiceProvider = desktop.cast()?;
            let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
            let view = browser.QueryActiveShellView()?;
            let folder = view.cast()?;
            Ok((view, folder))
        }
    }

    /// Whether the names show.
    pub fn shown() -> Result<bool, String> {
        let (_, folder) = view().map_err(|e| e.to_string())?;
        // SAFETY: a plain call on a live interface.
        let flags = unsafe { folder.GetCurrentFolderFlags() }.map_err(|e| e.to_string())?;
        Ok(flags & HIDDEN == 0)
    }

    /// Shows or hides the names, and saves the view at once.
    pub fn show(on: bool) -> Result<(), String> {
        let (view, folder) = view().map_err(|e| e.to_string())?;
        // SAFETY: plain calls on live interfaces.
        unsafe {
            folder
                .SetCurrentFolderFlags(HIDDEN, if on { 0 } else { HIDDEN })
                .map_err(|e| e.to_string())?;
            view.SaveViewState().map_err(|e| e.to_string())
        }
    }
}

mod desktop {
    use super::{read_value, wide, write_value, Hive, Value};
    use crate::ledger::Album;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    use windows::Win32::UI::Shell::{
        DesktopWallpaper, IDesktopWallpaper, IShellItem, IShellItemArray,
        SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem,
        DESKTOP_SLIDESHOW_OPTIONS, DESKTOP_WALLPAPER_POSITION, DSO_SHUFFLEIMAGES, DSS_SLIDESHOW,
        SIGDN_FILESYSPATH,
    };

    fn object() -> Result<IDesktopWallpaper, String> {
        // SAFETY: COM is set up on this thread by the caller (`aside`).
        unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
            .map_err(|e| format!("desktop background: {e}"))
    }

    /// A string Windows allocated, freed.
    ///
    /// # Safety
    /// `p` is null or a NUL-terminated string from `CoTaskMemAlloc`, the
    /// caller's to free.
    unsafe fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: per this function's contract.
        let s = unsafe { p.to_string() }.unwrap_or_default();
        // SAFETY: the caller's string, freed once.
        unsafe { CoTaskMemFree(Some(p.0.cast())) };
        s
    }

    /// Windows' ids of the screens attached now (a screen Windows
    /// remembers but that is not attached has no place on the desktop).
    fn screens(w: &IDesktopWallpaper) -> Vec<String> {
        // SAFETY: `w` is a live object.
        let count = unsafe { w.GetMonitorDevicePathCount() }.unwrap_or(0);
        (0..count)
            .filter_map(|i| {
                // SAFETY: `w` is live, `i` below its count; the id is ours
                // to free (`take`).
                let id = unsafe { take(w.GetMonitorDevicePathAt(i).ok()?) };
                let id_w = wide(&id);
                // SAFETY: `w` is live; `id_w` is NUL-terminated.
                let r = unsafe { w.GetMonitorRECT(PCWSTR(id_w.as_ptr())) }.ok()?;
                (r.right > r.left).then_some(id)
            })
            .collect()
    }

    /// The picture on screen `id` ("" for none).
    fn picture(w: &IDesktopWallpaper, id: &str) -> Result<String, String> {
        let id_w = wide(id);
        // SAFETY: `w` is live; `id_w` is NUL-terminated; the path is ours
        // to free (`take`).
        let path = unsafe { w.GetWallpaper(PCWSTR(id_w.as_ptr())) };
        let path = path.map_err(|e| format!("a screen's picture: {e}"))?;
        // SAFETY: the path just returned, freed once.
        Ok(unsafe { take(path) })
    }

    /// The slideshow Windows runs, if one does.
    fn album(w: &IDesktopWallpaper) -> Result<Option<Album>, String> {
        // SAFETY: `w` is live.
        let status = unsafe { w.GetStatus() }.map_err(|e| format!("slideshow: {e}"))?;
        if status.0 & DSS_SLIDESHOW.0 == 0 {
            return Ok(None);
        }
        // SAFETY: `w` is live; the array and its item are COM objects
        // released when dropped; the path is ours to free (`take`).
        let folder = unsafe {
            let items = w.GetSlideshow().map_err(|e| format!("slideshow: {e}"))?;
            if items.GetCount().unwrap_or(0) == 0 {
                return Ok(None);
            }
            let first: IShellItem = items.GetItemAt(0).map_err(|e| format!("slideshow: {e}"))?;
            take(
                first
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .map_err(|e| format!("slideshow: {e}"))?,
            )
        };
        let mut options = DESKTOP_SLIDESHOW_OPTIONS(0);
        let mut tick = 0u32;
        // SAFETY: `w` is live; both out-values are locals.
        unsafe { w.GetSlideshowOptions(&mut options, &mut tick) }
            .map_err(|e| format!("slideshow: {e}"))?;
        Ok(Some(Album {
            folder,
            tick,
            shuffle: options.0 & DSO_SHUFFLEIMAGES.0 != 0,
        }))
    }

    /// Where Windows keeps whether Spotlight picks the desktop's picture
    /// (Settings shows "Windows spotlight" while it is 1; Windows sets it
    /// to 0 itself when a picture is set).
    const SPOTLIGHT: &str = r"Software\Microsoft\Windows\CurrentVersion\DesktopSpotlight\Settings";

    fn spotlight() -> bool {
        read_value(Hive::User, SPOTLIGHT, "EnabledState").is_ok_and(|v| v == Value::dword(1))
    }

    pub fn read() -> Result<Value, String> {
        let w = object()?;
        // SAFETY: `w` is live.
        let fit = unsafe { w.GetPosition() }.map_err(|e| format!("fit: {e}"))?;
        let slideshow = album(&w)?;
        // A slideshow's pictures change by themselves: only the album is
        // what it shows.
        let pictures = if slideshow.is_some() {
            Vec::new()
        } else {
            screens(&w)
                .into_iter()
                .map(|id| Ok((picture(&w, &id)?, id)))
                .map(|one: Result<_, String>| one.map(|(path, id)| (id, path)))
                .collect::<Result<_, _>>()?
        };
        Ok(Value::Desktop {
            pictures,
            fit: fit.0 as u32,
            slideshow,
            spotlight: spotlight(),
        })
    }

    pub fn write(
        pictures: &[(String, String)],
        fit: u32,
        slideshow: Option<&Album>,
        spotlight_on: bool,
    ) -> Result<(), String> {
        let w = object()?;
        // Each change makes Windows fade the desktop: only what differs is
        // set, the fit first, so a picture shows at once as it fits.
        let fit = DESKTOP_WALLPAPER_POSITION(fit as i32);
        // SAFETY: `w` is live.
        if unsafe { w.GetPosition() }.ok() != Some(fit) {
            // SAFETY: `w` is live.
            unsafe { w.SetPosition(fit) }.map_err(|e| format!("fit: {e}"))?;
        }
        if let Some(a) = slideshow {
            if album(&w)?.as_ref() == Some(a) {
                return Ok(());
            }
            let folder = wide(&a.folder);
            let options = if a.shuffle {
                DSO_SHUFFLEIMAGES
            } else {
                DESKTOP_SLIDESHOW_OPTIONS(0)
            };
            // SAFETY: `w` is live; `folder` is NUL-terminated; the item and
            // the array are released when dropped.
            return unsafe {
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(folder.as_ptr()), None)
                    .map_err(|e| format!("{}: {e}", a.folder))?;
                let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item)
                    .map_err(|e| format!("{}: {e}", a.folder))?;
                w.SetSlideshowOptions(options, a.tick)
                    .map_err(|e| format!("slideshow: {e}"))?;
                w.SetSlideshow(&items)
                    .map_err(|e| format!("slideshow: {e}"))?;
                // Windows reports the slideshow a moment later (seen in
                // the lab VM): it is waited for, at most 3 s.
                for _ in 0..60 {
                    if album(&w)?.as_ref() == Some(a) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Ok(())
            };
        }
        // A picture set ends a slideshow, and Spotlight: each is set again
        // while one of them runs and is not wanted.
        let sliding = album(&w)?.is_some() || (spotlight() && !spotlight_on);
        // One screen that refuses (its picture is gone) does not keep the
        // others from theirs.
        let mut refused = Ok(());
        for id in screens(&w) {
            let Some(path) = super::super::picture_for(pictures, &id) else {
                break;
            };
            if !sliding && picture(&w, &id).as_ref() == Ok(path) {
                continue;
            }
            let (id_w, path_w) = (wide(&id), wide(path));
            // SAFETY: `w` is live; both strings are NUL-terminated.
            let set = unsafe { w.SetWallpaper(PCWSTR(id_w.as_ptr()), PCWSTR(path_w.as_ptr())) };
            refused = refused.and(set.map_err(|e| format!("{path}: {e}")));
        }
        // Spotlight back (undo): its last picture is on; it picks the next.
        if spotlight_on && !spotlight() {
            write_value(
                Hive::User,
                SPOTLIGHT,
                "EnabledState",
                Value::REG_DWORD,
                &1u32.to_le_bytes(),
            )?;
        }
        refused
    }
}

fn auto_hide() -> bool {
    use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
    let mut d = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: a filled APPBARDATA of ours.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) };
    state as u32 & ABS_AUTOHIDE != 0
}

fn set_auto_hide(on: bool) {
    use windows::core::w;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA};
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    // SAFETY: a window lookup; the struct is ours.
    unsafe {
        let mut d = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default(),
            lParam: LPARAM(if on { ABS_AUTOHIDE as isize } else { 0 }),
            ..Default::default()
        };
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}

/// Where Explorer keeps its taskbar's settings: read when it starts,
/// written when it starts and when the user signs out, not when one
/// changes.
const SAVED_TASKBAR: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3";

/// Turns auto-hide off in the settings saved at `key`, if it is on there:
/// they may be from while VANTA had it on, and an Explorer that crashes
/// would come back with them. Anything of another shape is left alone.
fn forget_auto_hide(key: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ABS_AUTOHIDE;
    const NAME: &str = "Settings";
    let Value::Registry { kind, mut bytes } = read_value(Hive::User, key, NAME)? else {
        return Ok(());
    };
    // Their size, a version, then the taskbar's state.
    let sized = bytes
        .first_chunk()
        .is_some_and(|size| u32::from_le_bytes(*size) as usize == bytes.len());
    let on = ABS_AUTOHIDE as u8;
    match bytes.get_mut(8) {
        Some(state) if sized && *state & on != 0 => *state &= !on,
        _ => return Ok(()),
    }
    write_value(Hive::User, key, NAME, kind, &bytes)
}

/// Whether a scheduled task runs, through the Task Scheduler (the caller
/// started COM).
mod task {
    use windows::core::{BSTR, HRESULT};
    use windows::Win32::Foundation::VARIANT_BOOL;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::TaskScheduler::{IRegisteredTask, ITaskService, TaskScheduler};
    use windows::Win32::System::Variant::VARIANT;

    /// Whether the Task Scheduler answers, and has no such task.
    pub fn is_gone(path: &str) -> bool {
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
        let none = [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].map(|e| e.to_hresult());
        matches!(find(path), Err((Some(code), _)) if none.contains(&code))
    }

    /// The task at `path` (`\Folder\Name`); else what Windows says, with its
    /// code when it is of the task itself.
    fn find(path: &str) -> Result<IRegisteredTask, (Option<HRESULT>, String)> {
        let plain = |e: windows::core::Error| (None, e.message());
        let (folder, name) = path
            .rsplit_once('\\')
            .ok_or((None, "not a task's path".to_owned()))?;
        let folder = if folder.is_empty() { "\\" } else { folder };
        // SAFETY: COM calls on this thread; each interface released on
        // drop; empty VARIANTs for this computer and this account.
        unsafe {
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(plain)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none).map_err(plain)?;
            service
                .GetFolder(&BSTR::from(folder))
                .and_then(|f| f.GetTask(&BSTR::from(name)))
                .map_err(|e| (Some(e.code()), e.message()))
        }
    }

    pub fn enabled(path: &str) -> Result<bool, String> {
        let task = find(path).map_err(|(_, why)| why)?;
        // SAFETY: a COM call on a live task.
        unsafe { task.Enabled() }
            .map(|e| e.as_bool())
            .map_err(|e| e.message())
    }

    pub fn enable(path: &str, on: bool) -> Result<(), String> {
        let task = find(path).map_err(|(_, why)| why)?;
        // SAFETY: a COM call on a live task.
        unsafe { task.SetEnabled(VARIANT_BOOL::from(on)) }.map_err(|e| e.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Ledger;

    fn change(target: &Target, value: Value) -> Change {
        Change {
            target: target.clone(),
            value,
        }
    }

    /// A key of its own under the user's, removed whole when dropped.
    struct TestKey(String);

    impl TestKey {
        fn new(what: &str) -> TestKey {
            TestKey(format!(
                r"Software\VANTA-ledger-test-{what}-{}",
                std::process::id()
            ))
        }

        fn value(&self, name: &str) -> Target {
            Target::Registry {
                hive: Hive::User,
                key: self.0.clone(),
                name: name.into(),
            }
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let user = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
            let _ = user.delete_subkey_all(&self.0);
        }
    }

    /// Explorer's saved taskbar settings lose auto-hide and nothing else;
    /// what is not of their shape stays as it is, and so does no value.
    #[test]
    fn a_saved_auto_hide_is_turned_off_and_nothing_else() {
        let key = TestKey::new("taskbar");
        let saved = |bytes: &[u8]| {
            write_value(Hive::User, &key.0, "Settings", 3, bytes).unwrap();
            forget_auto_hide(&key.0).unwrap();
            match read_value(Hive::User, &key.0, "Settings").unwrap() {
                Value::Registry { kind: 3, bytes } => bytes,
                other => panic!("{other:?}"),
            }
        };
        forget_auto_hide(&key.0).unwrap();
        assert_eq!(
            read_value(Hive::User, &key.0, "Settings"),
            Ok(Value::Missing)
        );
        let on = [12, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF, 3, 1, 0, 1];
        let mut off = on;
        off[8] = 2;
        assert_eq!(saved(&on), off);
        assert_eq!(saved(&off), off);
        let mut other = on;
        other[0] = 13;
        assert_eq!(saved(&other), other);
        assert_eq!(saved(&on[..6]), on[..6]);
        assert!(saved(&[]).is_empty());
    }

    /// Every kind of registry value goes in and comes out byte for byte
    /// (an `%expandable%` string is not expanded), and back to nothing.
    #[test]
    fn registry_values_are_written_exactly_and_undone() {
        let key = TestKey::new("values");
        let mut sys = Windows;
        let mut ledger = Ledger::in_memory();
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let values = [
            ("dword", Value::dword(0xDEAD_BEEF)),
            ("sz", Value::sz("VANTA ع")),
            ("", Value::sz("")),
            (
                "expand",
                Value::Registry {
                    kind: 2,
                    bytes: utf16("%TEMP%\\x\0"),
                },
            ),
            (
                "multi",
                Value::Registry {
                    kind: 7,
                    bytes: utf16("a\0b\0\0"),
                },
            ),
            (
                "binary",
                Value::Registry {
                    kind: 3,
                    bytes: vec![0, 1, 2, 255],
                },
            ),
            (
                "qword",
                Value::Registry {
                    kind: 11,
                    bytes: u64::MAX.to_le_bytes().to_vec(),
                },
            ),
        ];
        let changes: Vec<Change> = values
            .iter()
            .map(|(name, v)| change(&key.value(name), v.clone()))
            .collect();
        ledger.apply(&mut sys, "test", changes).unwrap();
        for (name, v) in &values {
            assert_eq!(sys.read(&key.value(name)).unwrap(), *v, "{name}");
        }
        assert_eq!(ledger.entries().len(), values.len());
        assert!(ledger.entries().iter().all(|e| e.before == Value::Missing));
        assert!(ledger.undo_all(&mut sys).is_empty());
        for (name, _) in &values {
            assert_eq!(
                sys.read(&key.value(name)).unwrap(),
                Value::Missing,
                "{name}"
            );
        }
        // No key, no value: nothing to remove.
        let none = TestKey::new("none");
        assert_eq!(sys.read(&none.value("x")).unwrap(), Value::Missing);
        assert_eq!(
            sys.write(&[change(&none.value("x"), Value::Missing)]),
            [None]
        );
    }

    #[test]
    fn what_windows_holds_reads() {
        let sys = Windows;
        let build = Target::Registry {
            hive: Hive::Machine,
            key: r"SOFTWARE\Microsoft\Windows NT\CurrentVersion".into(),
            name: "CurrentBuildNumber".into(),
        };
        assert!(matches!(
            sys.read(&build),
            Ok(Value::Registry { kind: 1, .. })
        ));
        let log = sys.read(&Target::Service {
            name: "EventLog".into(),
        });
        assert_eq!(
            log,
            Ok(Value::Start {
                code: 2,
                delayed: false
            })
        );
        let none = Target::Service {
            name: "VANTA-no-such-service".into(),
        };
        assert_eq!(sys.read(&none), Ok(Value::Missing));
        assert!(matches!(
            sys.read(&Target::Wallpaper),
            Ok(Value::Path { .. } | Value::Missing)
        ));
        assert!(matches!(
            sys.read(&Target::TaskbarAutoHide),
            Ok(Value::Flag { .. })
        ));
        assert!(matches!(
            sys.read(&Target::IconNames),
            Ok(Value::Flag { .. })
        ));
        let hibernation = Target::TweakCommand {
            tweak: "hibernate_off".into(),
        };
        // Only a PC that can hibernate has it to turn off.
        let read = sys.read(&hibernation);
        if tweaks::sys::can_hibernate() {
            assert!(matches!(read, Ok(Value::Flag { .. })), "{read:?}");
        } else {
            assert!(read.is_err(), "{read:?}");
        }
        let unknown = Target::TweakCommand {
            tweak: "no_such_tweak".into(),
        };
        assert!(sys.read(&unknown).is_err());
    }

    #[test]
    fn a_value_a_target_cannot_hold_is_refused() {
        let mut sys = Windows;
        let wrong = change(&Target::Wallpaper, Value::dword(1));
        let errors = sys.write(&[wrong]);
        assert!(errors[0]
            .as_deref()
            .is_some_and(|e| e.contains("cannot hold")));
    }

    #[test]
    fn files_are_written_whole_and_undone() {
        let dir = tempfile::tempdir().unwrap();
        let file = Target::File {
            path: dir.path().join("a.txt"),
        };
        let mut sys = Windows;
        let mut ledger = Ledger::in_memory();
        let bytes = Value::Bytes {
            bytes: b"one".to_vec(),
        };
        ledger
            .apply(&mut sys, "t", vec![change(&file, bytes.clone())])
            .unwrap();
        assert_eq!(sys.read(&file).unwrap(), bytes);
        assert!(ledger.undo_all(&mut sys).is_empty());
        assert_eq!(sys.read(&file).unwrap(), Value::Missing);
    }

    /// A shortcut made here, to `target`.
    fn make_link(path: &Path, target: &str) {
        use windows::core::Interface;
        use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        let _com = Com::new();
        // SAFETY: COM on this thread; the strings outlive the calls.
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let t = wide(target);
            link.SetPath(PCWSTR(t.as_ptr())).unwrap();
            let file: IPersistFile = link.cast().unwrap();
            let p = wide(&path.to_string_lossy());
            file.Save(PCWSTR(p.as_ptr()), true).unwrap();
        }
    }

    #[test]
    fn shortcut_icons_are_changed_and_undone() {
        let dir = tempfile::tempdir().unwrap();
        let lnk = dir.path().join("App.lnk");
        make_link(&lnk, r"C:\Windows\System32\notepad.exe");
        let url = dir.path().join("Game.url");
        let text = "[InternetShortcut]\r\nURL=https://example.com/\r\n";
        std::fs::write(&url, text).unwrap();
        let mut sys = Windows;
        let mut ledger = Ledger::in_memory();
        let icon = Value::Icon {
            path: r"C:\Windows\System32\shell32.dll".into(),
            index: 3,
        };
        let targets = [
            Target::ShortcutIcon { path: lnk },
            Target::ShortcutIcon { path: url.clone() },
        ];
        for t in &targets {
            assert_eq!(sys.read(t).unwrap(), Value::Missing);
        }
        let changes = targets.iter().map(|t| change(t, icon.clone())).collect();
        ledger.apply(&mut sys, "app-icons", changes).unwrap();
        for t in &targets {
            assert_eq!(sys.read(t).unwrap(), icon);
        }
        assert!(ledger.undo_all(&mut sys).is_empty());
        for t in &targets {
            assert_eq!(sys.read(t).unwrap(), Value::Missing);
        }
        assert_eq!(std::fs::read_to_string(&url).unwrap(), text);
    }

    /// An internet shortcut's icon is written into the file itself, so
    /// no other file shows beside it in the folder (a link to the same
    /// file sees the change; a file renamed over it would not).
    #[test]
    fn an_internet_shortcut_is_changed_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("Game.url");
        std::fs::write(&url, "[InternetShortcut]\r\nURL=https://example.com/\r\n").unwrap();
        let same = dir.path().join("Same file.url");
        std::fs::hard_link(&url, &same).unwrap();
        let mut sys = Windows;
        let icon = Value::Icon {
            path: r"C:\Windows\System32\shell32.dll".into(),
            index: 3,
        };
        let target = Target::ShortcutIcon { path: url.clone() };
        assert_eq!(sys.write(&[change(&target, icon.clone())]), [None]);
        assert_eq!(
            sys.read(&Target::ShortcutIcon { path: same.clone() })
                .unwrap(),
            icon
        );
        // A shortcut VANTA made, written whole: in place too.
        let bytes = b"[InternetShortcut]\r\nURL=steam://rungameid/480\r\n".to_vec();
        let whole = change(
            &Target::File { path: url },
            Value::Bytes {
                bytes: bytes.clone(),
            },
        );
        assert_eq!(sys.write(&[whole]), [None]);
        assert_eq!(std::fs::read(&same).unwrap(), bytes);
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }
}
