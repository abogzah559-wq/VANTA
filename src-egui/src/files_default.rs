//! VANTA once had its own file manager that folders could open in. It is
//! gone: what it set in Windows for this user is taken away again, so
//! folders open in File Explorer.

/// Whether folders were set to open in the old file manager.
#[cfg(windows)]
pub fn is_on() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    let hk = winreg::RegKey::predef(HKEY_CURRENT_USER);
    [
        r"Software\Classes\Directory\shell",
        r"Software\Classes\Drive\shell",
    ]
    .iter()
    .any(|root| {
        hk.open_subkey(root)
            .and_then(|k| k.get_value::<String, _>(""))
            .is_ok_and(|v| v == "vanta")
            || hk.open_subkey(format!(r"{root}\vanta")).is_ok()
    })
}

/// Gives File Explorer its place back (only VANTA's own values go).
#[cfg(windows)]
pub fn undo() {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};
    let hk = winreg::RegKey::predef(HKEY_CURRENT_USER);
    for root in [
        r"Software\Classes\Directory\shell",
        r"Software\Classes\Drive\shell",
    ] {
        if let Ok(shell) = hk.open_subkey_with_flags(root, KEY_ALL_ACCESS) {
            if shell.get_value::<String, _>("").is_ok_and(|v| v == "vanta") {
                crate::counters::count("registry: value removed");
                let _ = shell.delete_value("");
            }
            let _ = shell.delete_subkey_all("vanta");
        }
    }
    // Win+E: only when it still points at the old file manager.
    let win_e = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
    let ours = hk
        .open_subkey(format!(r"{win_e}\shell\opennewwindow\command"))
        .and_then(|k| k.get_value::<String, _>(""))
        .is_ok_and(|v| v.to_lowercase().contains("vanta-files"));
    if ours {
        let _ = hk.delete_subkey_all(win_e);
    }
}

#[cfg(not(windows))]
pub fn is_on() -> bool {
    false
}

#[cfg(not(windows))]
pub fn undo() {}
