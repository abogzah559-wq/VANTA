//! Windows Security's "Controlled folder access": while it is on, a program
//! it doesn't know can't write in Videos, Pictures, Documents or the
//! Desktop — Windows refuses quietly ("the system cannot find the file").
//! The capture saves into Videos, so when that happens VANTA says why and
//! offers one button that lets its capture program (only that one) save.

#[cfg(windows)]
const KEY: &str =
    r"SOFTWARE\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access";

/// True while controlled folder access blocks programs it doesn't know.
#[cfg(windows)]
pub fn is_on() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(key) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(KEY) else {
        return false;
    };
    // 1 = block, 3 = block disk changes only, 4 = audit disk only, 2 = audit.
    matches!(
        key.get_value::<u32, _>("EnableControlledFolderAccess"),
        Ok(1)
    )
}

#[cfg(not(windows))]
pub fn is_on() -> bool {
    false
}

/// True when `exe` is on the list of programs allowed to write.
#[cfg(windows)]
pub fn allows(exe: &std::path::Path) -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(key) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(format!(r"{KEY}\AllowedApplications"))
    else {
        return false;
    };
    let want = exe.to_string_lossy().to_lowercase();
    key.enum_values()
        .flatten()
        .any(|(name, _)| name.to_lowercase() == want)
}

#[cfg(not(windows))]
pub fn allows(_: &std::path::Path) -> bool {
    true
}

/// The capture program, next to the app.
pub fn capture_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.with_file_name("vanta-capture.exe"))
}

/// Whether a save failing with `message` was Windows Security's doing.
pub fn blocked(message: &str) -> bool {
    let quiet_refusal = [
        "os error 2",
        "os error 3",
        "0x80070002",
        "0x80070003",
        "os error 5",
    ]
    .iter()
    .any(|m| message.contains(m));
    quiet_refusal && is_on() && capture_exe().is_some_and(|e| !allows(&e))
}

/// Adds the capture program to the allowed list (Windows Security's own
/// setting; every other protection stays). Needs administrator rights,
/// which the app has.
#[cfg(windows)]
pub fn allow_capture() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let exe = capture_exe().ok_or("the capture program is missing")?;
    let path = exe.to_string_lossy().replace('\'', "''");
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Add-MpPreference -ControlledFolderAccessAllowedApplications '{path}'"),
        ])
        // No console window flashing up.
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    if allows(&exe) {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        Err(if err.is_empty() {
            "Windows Security did not accept the change".to_owned()
        } else {
            err
        })
    }
}

#[cfg(not(windows))]
pub fn allow_capture() -> Result<(), String> {
    Ok(())
}
