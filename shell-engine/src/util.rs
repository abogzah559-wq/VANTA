//! Small things every part uses: the log, the tree dump, wide strings and
//! VANTA's values in the registry.
use crate::KEY;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

/// A line in `%TEMP%\vanta-shell.log`, for when the look doesn't show.
pub(crate) fn log(line: &str) {
    use std::io::Write;
    let path = notes_dir().join("vanta-shell.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// A line of the tree dump (`%TEMP%\\vanta-tree.log`), made only while
/// `%TEMP%\\vanta-tree.on` exists (for writing looks).
pub(crate) fn tree_log(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(notes_dir().join("vanta-tree.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Which of Windows' processes the engine is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Home {
    /// The taskbar's.
    Explorer,
    /// The Start menu's (`StartMenuExperienceHost.exe`).
    Start,
    /// The notification centre's and quick settings' (`ShellHost.exe` on
    /// newer builds of Windows 11, `ShellExperienceHost.exe` before).
    Panel,
    /// An Explorer that only has folder windows (the taskbar is another's).
    Files,
    /// The Settings app (`SystemSettings.exe`).
    Settings,
}

/// Whether the taskbar is this process's own.
fn taskbar_is_here() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    let class = wide("Shell_TrayWnd");
    // SAFETY: a NUL-terminated class name; the window is only asked whose
    // it is.
    unsafe {
        let Ok(taskbar) = FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) else {
            return false;
        };
        let mut owner = 0u32;
        GetWindowThreadProcessId(taskbar, Some(&mut owner));
        owner == windows::Win32::System::Threading::GetCurrentProcessId()
    }
}

pub(crate) fn home() -> Home {
    static HOME: std::sync::OnceLock<Home> = std::sync::OnceLock::new();
    *HOME.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        match exe.as_str() {
            "startmenuexperiencehost" => Home::Start,
            "shellhost" | "shellexperiencehost" => Home::Panel,
            "systemsettings" => Home::Settings,
            "explorer" if !taskbar_is_here() => Home::Files,
            _ => Home::Explorer,
        }
    })
}

/// The folder this library was loaded from.
pub(crate) fn own_dir() -> Option<std::path::PathBuf> {
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    // SAFETY: our own module, found from an address inside it; the
    // buffer is live for the call.
    unsafe {
        let mut me = windows::Win32::Foundation::HMODULE::default();
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(own_dir as *const () as *const u16),
            &mut me,
        )
        .ok()?;
        let mut path = [0u16; 1024];
        let n = GetModuleFileNameW(Some(me), &mut path) as usize;
        if n == 0 {
            return None;
        }
        std::path::PathBuf::from(String::from_utf16_lossy(&path[..n]))
            .parent()
            .map(std::path::Path::to_path_buf)
    }
}

/// Where the log and the tree dump go: `%TEMP%` in Explorer; in an app
/// container, the `log` folder beside the library (VANTA lets app
/// containers write there).
pub(crate) fn notes_dir() -> std::path::PathBuf {
    match home() {
        Home::Explorer | Home::Files => std::env::temp_dir(),
        _ => own_dir().map_or_else(std::env::temp_dir, |d| d.join("log")),
    }
}

/// The file VANTA writes a process's rules to, beside the library: the
/// Start menu and the notification centre run in app containers, which
/// can't read VANTA's registry key but can read the library's folder.
pub(crate) fn rules_file(home: Home) -> &'static str {
    match home {
        Home::Explorer | Home::Files => "",
        Home::Start => "start-rules.txt",
        Home::Panel => "panel-rules.txt",
        Home::Settings => "settings-rules.txt",
    }
}

/// The rules for the process the engine is in.
pub(crate) fn rules_text() -> String {
    match home() {
        // The taskbar's rules and File Explorer's: a folder window can be
        // in the taskbar's process or in one of its own.
        Home::Explorer => format!(
            "{}\n{}",
            reg_text("Rules").unwrap_or_default(),
            reg_text("FileRules").unwrap_or_default()
        ),
        Home::Files => reg_text("FileRules").unwrap_or_default(),
        other => own_dir()
            .and_then(|d| std::fs::read_to_string(d.join(rules_file(other))).ok())
            .unwrap_or_default(),
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The text VANTA keeps as `name` under `HKCU\Software\VANTA\Shell`.
/// Sleeps until something under VANTA's key in the registry changes. False
/// when the key cannot be waited on (the caller looks on a timer then).
pub(crate) fn wait_for_rules_change() -> bool {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY, KEY_NOTIFY,
        REG_NOTIFY_CHANGE_LAST_SET,
    };
    let key = wide(KEY);
    let mut opened = HKEY::default();
    // SAFETY: a key opened for notices only, waited on once (the call
    // returns when a value under it is written) and closed.
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            None,
            KEY_NOTIFY,
            &mut opened,
        )
        .is_err()
        {
            return false;
        }
        let waited =
            RegNotifyChangeKeyValue(opened, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok();
        let _ = RegCloseKey(opened);
        waited
    }
}

pub(crate) fn reg_text(name: &str) -> Option<String> {
    let key = wide(KEY);
    let name = wide(name);
    let mut size = 0u32;
    // SAFETY: a size query (no buffer).
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size as *mut u32),
        )
    }
    .is_ok();
    if !ok || size < 2 {
        return None;
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
    let mut size2 = (buf.len() * 2) as u32;
    // SAFETY: a sized buffer and its byte size.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size2 as *mut u32),
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// Keeps `value` as `name` under `HKCU\Software\VANTA\Shell`, for VANTA to
/// read.
pub(crate) fn reg_set_text(name: &str, value: &str) {
    let key = wide(KEY);
    let name = wide(name);
    let value = wide(value);
    // SAFETY: NUL-terminated strings alive for the call, and the value's
    // size in bytes.
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    };
}
