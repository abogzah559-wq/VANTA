//! The "Aesthetics" page's Windows side: how the taskbar, the desktop and
//! Windows itself look, read from and written to Windows' own settings —
//! nothing is injected anywhere. Each change is announced to Windows so
//! Explorer picks it up at once; the few that need Explorer restarted say
//! so.

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

/// A see-through icon of VANTA's own (every pixel at the faintest alpha:
/// Windows draws a fully empty overlay as a black square), written where
/// every user can read it, put in place of the shortcut arrow.
pub fn no_arrow() -> Option<String> {
    let dir = std::path::PathBuf::from(std::env::var_os("ProgramData")?).join("VANTA");
    let file = dir.join("blank.ico");
    let bytes: &[u8] = include_bytes!("../../../assets/blank.ico");
    if std::fs::read(&file).ok().as_deref() != Some(bytes) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&file, bytes).ok()?;
    }
    Some(format!("{},0", file.display()))
}

#[cfg(windows)]
mod sys {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    pub fn user_dword(path: &str, name: &str) -> Option<u32> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(path)
            .ok()?
            .get_value(name)
            .ok()
    }
}

/// Whether the desktop shows its icons (its menu's "Show desktop icons").
pub fn desktop_icons_shown() -> bool {
    #[cfg(windows)]
    {
        sys::user_dword(ADV, "HideIcons").unwrap_or(0) == 0
    }
    #[cfg(not(windows))]
    true
}

/// Shows or hides the desktop's icons the way its own menu does.
pub fn toggle_desktop_icons() {
    #[cfg(windows)]
    shell::toggle_desktop_icons();
}

/// Icons drawn again (the shortcut arrow changed).
pub fn refresh_icons() {
    #[cfg(windows)]
    shell::refresh_icons();
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod shell {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, PostMessageW, WM_COMMAND,
    };

    /// Shows or hides the desktop's icons the way its menu does.
    pub fn toggle_desktop_icons() {
        // SAFETY: window lookups and a posted command.
        unsafe {
            let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) else {
                return;
            };
            let view = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
                .ok()
                .or_else(|| {
                    // Windows 10: the icons can sit in a WorkerW.
                    let mut after = None;
                    while let Ok(worker) = FindWindowExW(None, after, w!("WorkerW"), PCWSTR::null())
                    {
                        if let Ok(v) = FindWindowExW(
                            Some(worker),
                            None,
                            w!("SHELLDLL_DefView"),
                            PCWSTR::null(),
                        ) {
                            return Some(v);
                        }
                        after = Some(worker);
                    }
                    None
                });
            if let Some(view) = view {
                let _ = PostMessageW(Some(view), WM_COMMAND, WPARAM(0x7402), LPARAM(0));
            }
        }
    }

    /// Icons drawn again (the shortcut arrow changed).
    pub fn refresh_icons() {
        // SAFETY: no pointers are passed.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

#[cfg(test)]
mod owned_values {
    /// What this page sets is set here only: a tweak writing the same value
    /// would show the same choice twice and each would undo the other.
    #[test]
    fn no_tweak_writes_a_value_the_looks_own() {
        let owned = [
            "TaskbarAl",
            "TaskbarGlomLevel",
            "SearchboxTaskbarMode",
            "ShowTaskViewButton",
            "TaskbarSmallIcons",
            "HideIcons",
            "ShowSecondsInSystemClock",
            "AppsUseLightTheme",
            "SystemUsesLightTheme",
            "EnableTransparency",
            "ColorPrevalence",
        ];
        for t in vanta_core::tweaks::catalog::all() {
            for op in &t.ops {
                if let vanta_core::tweaks::Op::Reg { name, .. } = op {
                    assert!(!owned.contains(name), "{} writes {name}", t.id);
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod on_this_pc {}
