//! VANTA Dock from VANTA's side: its settings file (shared with the dock),
//! and turning it on or off. On means: started now, and with Windows from
//! then on (so it works with VANTA closed); off means: closed, and no
//! longer started with Windows.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The dock's settings, as `dock.json` keeps them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DockSettings {
    /// Programs kept on the dock, in order (full paths to .exe files).
    pub pinned: Vec<String>,
    /// Icon size in points.
    pub size: f32,
    /// Icons grow under the pointer.
    pub magnify: bool,
    /// Slides away until the pointer reaches the screen's bottom edge.
    pub autohide: bool,
    /// Gone while a program fills the screen (games, videos).
    pub hide_fullscreen: bool,
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            pinned: Vec::new(),
            size: 46.0,
            magnify: true,
            autohide: false,
            hide_fullscreen: true,
        }
    }
}

pub fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("com.vanta.app").join("dock.json"))
}

pub fn read_settings() -> DockSettings {
    settings_path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn write_settings(s: &DockSettings) {
    let Some(p) = settings_path() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec_pretty(s) {
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "VANTA Dock";

fn exe() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|d| d.join("vanta-dock.exe"))
}

/// True when the dock starts with Windows.
#[cfg(windows)]
pub fn enabled() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>(RUN_NAME))
        .is_ok()
}

#[cfg(not(windows))]
pub fn enabled() -> bool {
    false
}

/// Turns the dock on (started now and with Windows) or off.
#[cfg(windows)]
pub fn set_enabled(on: bool) -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    let Ok((key, _)) = winreg::RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN) else {
        return false;
    };
    if on {
        let Some(exe) = exe().filter(|e| e.exists()) else {
            return false;
        };
        if key
            .set_value(RUN_NAME, &format!("\"{}\"", exe.display()))
            .is_err()
        {
            return false;
        }
        if !running() {
            let _ = std::process::Command::new(exe).spawn();
        }
        true
    } else {
        crate::counters::count("registry: value removed");
        let _ = key.delete_value(RUN_NAME);
        stop();
        true
    }
}

#[cfg(not(windows))]
pub fn set_enabled(_on: bool) -> bool {
    false
}

/// True when a dock is running.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn running() -> bool {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    // SAFETY: looks a window up by its title.
    unsafe { FindWindowW(None, w!("VANTA Dock")) }.is_ok()
}

/// Closes a running dock.
#[cfg(windows)]
#[allow(unsafe_code)]
fn stop() {
    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
    // SAFETY: looks a window up by its title and asks it to close.
    unsafe {
        while let Ok(h) = FindWindowW(None, w!("VANTA Dock")) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            std::thread::sleep(std::time::Duration::from_millis(150));
            if FindWindowW(None, w!("VANTA Dock")).is_ok_and(|x| x == h) {
                break;
            }
        }
    }
}
