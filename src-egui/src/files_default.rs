//! Makes VANTA Files the window folders open in (double-click on a folder,
//! Win+E, "Open" from anywhere), for this Windows account only: a few
//! values under `HKEY_CURRENT_USER\Software\Classes`. Turning it off
//! removes exactly those values, and File Explorer has its place back.

const WIN_E: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";

/// The file manager, next to the app.
pub fn exe() -> Option<std::path::PathBuf> {
    Some(
        std::env::current_exe()
            .ok()?
            .with_file_name("vanta-files.exe"),
    )
}

/// Whether folders open in VANTA Files now.
#[cfg(windows)]
pub fn is_on() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    let hk = winreg::RegKey::predef(HKEY_CURRENT_USER);
    hk.open_subkey(r"Software\Classes\Directory\shell")
        .and_then(|k| k.get_value::<String, _>(""))
        .is_ok_and(|v| v == "vanta")
}

/// Turns it on or off; `Err` says what Windows refused.
#[cfg(windows)]
pub fn set(on: bool) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    let hk = winreg::RegKey::predef(HKEY_CURRENT_USER);
    let roots = [
        r"Software\Classes\Directory\shell",
        r"Software\Classes\Drive\shell",
    ];
    if on {
        let exe = exe().ok_or("VANTA Files is missing")?;
        if !exe.exists() {
            return Err("VANTA Files is missing".into());
        }
        let cmd = format!("\"{}\" \"%1\"", exe.display());
        for root in roots {
            let (shell, _) = hk.create_subkey(root).map_err(|e| e.to_string())?;
            shell.set_value("", &"vanta").map_err(|e| e.to_string())?;
            let (verb, _) = shell.create_subkey("vanta").map_err(|e| e.to_string())?;
            verb.set_value("", &"Open in VANTA Files")
                .map_err(|e| e.to_string())?;
            let (c, _) = verb.create_subkey("command").map_err(|e| e.to_string())?;
            c.set_value("", &cmd).map_err(|e| e.to_string())?;
        }
        let (k, _) = hk.create_subkey(WIN_E).map_err(|e| e.to_string())?;
        k.set_value("", &format!("\"{}\"", exe.display()))
            .map_err(|e| e.to_string())?;
        // An empty DelegateExecute makes Windows run the command above.
        k.set_value("DelegateExecute", &"")
            .map_err(|e| e.to_string())?;
    } else {
        for root in roots {
            if let Ok(shell) = hk.open_subkey_with_flags(root, winreg::enums::KEY_ALL_ACCESS) {
                if shell.get_value::<String, _>("").is_ok_and(|v| v == "vanta") {
                    let _ = shell.delete_value("");
                }
                let _ = shell.delete_subkey_all("vanta");
            }
        }
        let _ =
            hk.delete_subkey_all(r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn is_on() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set(_: bool) -> Result<(), String> {
    Ok(())
}
