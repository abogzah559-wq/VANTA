//! What Windows knows of VANTA: its own key, and its line among the
//! installed apps. Under HKLM for everyone on the PC, under HKCU for one
//! person.

use std::borrow::Cow;
use std::io;

use vanta_core::files::{PROGRAM, UNINSTALLER};
use winreg::enums::{KEY_ALL_ACCESS, KEY_READ, KEY_WOW64_64KEY};
use winreg::{RegKey, RegValue};

use crate::options::{self, Options, KEY};

/// Its line in Settings, Apps.
pub const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\VANTA";
/// What 0.1.0 asked of Windows for its service's crashes.
pub const DUMPS: &str =
    r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\vanta-service.exe";

/// A key's own values as they were; none when there was no such key.
pub struct Before(Option<Vec<(String, RegValue<'static>)>>);

/// What `path` holds now.
pub fn before(hive: &RegKey, path: &str) -> io::Result<Before> {
    match hive.open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY) {
        Ok(key) => {
            let values = key.enum_values().map(|v| {
                v.map(|(name, value)| {
                    let bytes = Cow::Owned(value.bytes.into_owned());
                    let vtype = value.vtype;
                    (name, RegValue { bytes, vtype })
                })
            });
            Ok(Before(Some(values.collect::<io::Result<_>>()?)))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Before(None)),
        Err(e) => Err(e),
    }
}

/// `path` as it was `before`.
pub fn put_back(hive: &RegKey, path: &str, before: &Before) -> io::Result<()> {
    let Some(values) = &before.0 else {
        return remove(hive, path);
    };
    let key = open(hive, path)?;
    let now: Vec<String> = key
        .enum_values()
        .map(|v| v.map(|(name, _)| name))
        .collect::<io::Result<_>>()?;
    for name in now {
        if values.iter().all(|(n, _)| *n != name) {
            key.delete_value(&name)?;
        }
    }
    for (name, value) in values {
        key.set_raw_value(name, value)?;
    }
    Ok(())
}

fn open(hive: &RegKey, path: &str) -> io::Result<RegKey> {
    hive.create_subkey_with_flags(path, KEY_ALL_ACCESS | KEY_WOW64_64KEY)
        .map(|(key, _)| key)
}

/// Takes `path` away with all in it; fine when it is not there.
pub fn remove(hive: &RegKey, path: &str) -> io::Result<()> {
    match hive.delete_subkey_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What Windows runs once, when the person signs in, and then forgets.
const ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";

/// Has Windows run `command` once, at the next sign-in, under `name`.
pub fn run_once(hive: &RegKey, name: &str, command: &str) -> io::Result<()> {
    open(hive, ONCE)?.set_value(name, &command)
}

/// Writes VANTA down: where it is and what was chosen, for the next update
/// and for its first start, and its line among the installed apps. `size`
/// is what it takes on the drive, bytes.
pub fn write(hive: &RegKey, o: &Options, version: &str, size: u64) -> io::Result<()> {
    let dir = o.dir.to_string_lossy().into_owned();
    let key = open(hive, KEY)?;
    key.set_value(options::DIR, &dir)?;
    key.set_value(options::VERSION, &version)?;
    let flag = |name: &str, on: bool| match on {
        true => key.set_value(name, &1u32),
        false => match key.delete_value(name) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    flag(options::DRIVER, o.driver)?;
    flag(options::NO_DRIVER, !o.driver)?;
    flag(options::NO_MICROPHONE, !o.microphone)?;
    flag(options::NO_CAPTURE, !o.capture)?;
    flag(vanta_core::settings::INSTALLER_TASKBAR, o.taskbar)?;
    key.set_value(vanta_core::settings::INSTALLER_LANGUAGE, &o.language)?;

    let line = open(hive, UNINSTALL)?;
    let uninstall = format!("\"{}\" /uninstall", o.dir.join(UNINSTALLER).display());
    for (name, value) in [
        ("DisplayName", "VANTA"),
        ("DisplayVersion", version),
        ("Publisher", "3zT"),
        ("InstallLocation", &dir),
        ("DisplayIcon", &o.dir.join(PROGRAM).to_string_lossy()),
        ("UninstallString", &uninstall),
        ("QuietUninstallString", &format!("{uninstall} /S")),
        ("URLInfoAbout", "https://github.com/abogzah559-wq/VANTA"),
    ] {
        line.set_value(name, &value)?;
    }
    for name in ["NoModify", "NoRepair"] {
        line.set_value(name, &1u32)?;
    }
    let kilobytes = u32::try_from(size / 1024).unwrap_or(u32::MAX);
    line.set_value("EstimatedSize", &kilobytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// A registry of this test's own, in a file: nothing of Windows'.
    #[allow(unsafe_code)]
    pub(crate) fn private(dir: &Path) -> RegKey {
        use windows::core::HSTRING;
        use windows::Win32::System::Registry::{RegLoadAppKeyW, HKEY, KEY_ALL_ACCESS};
        let mut key = HKEY::default();
        let file = HSTRING::from(dir.join("hive.dat").as_os_str());
        // SAFETY: a file path and a key out-parameter.
        let made = unsafe { RegLoadAppKeyW(&file, &mut key, KEY_ALL_ACCESS.0, 0, None) };
        assert!(made.is_ok(), "{made:?}");
        RegKey::predef(key.0 as _)
    }

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vanta-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_command_for_the_next_sign_in_is_where_windows_looks() {
        let dir = place("once");
        {
            let hive = private(&dir);
            run_once(&hive, "VANTA a.dll", "cmd.exe /c rem").unwrap();
            let kept: String = hive
                .open_subkey(ONCE)
                .unwrap()
                .get_value("VANTA a.dll")
                .unwrap();
            assert_eq!(kept, "cmd.exe /c rem");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_was_chosen_is_found_again_by_the_next_update() {
        let dir = place("keys");
        {
            let hive = private(&dir);
            let mut o = Options::first(None);
            o.driver = true;
            o.capture = false;
            o.taskbar = true;
            o.language = "ar".into();
            write(&hive, &o, "0.2.0", 60 << 20).unwrap();
            let key = hive.open_subkey(KEY).unwrap();
            let found = options::found_in(&key, true).unwrap();
            assert_eq!(found.dir, o.dir);
            assert_eq!(found.version, "0.2.0");
            assert!(found.driver && found.microphone && !found.capture);
            // A first start of VANTA reads its part.
            let chosen = vanta_core::settings::chosen_in(&key);
            assert!(chosen.driver && chosen.taskbar);
            assert_eq!(chosen.language.as_deref(), Some("ar"));
            let line = hive.open_subkey(UNINSTALL).unwrap();
            assert_eq!(
                line.get_value::<String, _>("UninstallString").unwrap(),
                format!("\"{}\" /uninstall", o.dir.join("uninstall.exe").display())
            );
            assert_eq!(
                line.get_value::<u32, _>("EstimatedSize").unwrap(),
                60 * 1024
            );
            // Chosen otherwise the next time: nothing of the first stays.
            o.driver = false;
            o.capture = true;
            o.taskbar = false;
            write(&hive, &o, "0.3.0", 0).unwrap();
            let found = options::found_in(&hive.open_subkey(KEY).unwrap(), true).unwrap();
            assert!(!found.driver && found.capture);
            let chosen = vanta_core::settings::chosen_in(&hive.open_subkey(KEY).unwrap());
            assert!(!chosen.driver && !chosen.taskbar);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_key_is_put_back_as_it_was() {
        let dir = place("back");
        {
            let hive = private(&dir);
            let none = before(&hive, KEY).unwrap();
            let o = Options::first(None);
            write(&hive, &o, "0.2.0", 0).unwrap();
            let old = before(&hive, KEY).unwrap();
            let line = before(&hive, UNINSTALL).unwrap();
            let mut other = o.clone();
            other.dir = PathBuf::from(r"D:\VANTA");
            other.capture = false;
            write(&hive, &other, "0.3.0", 0).unwrap();
            put_back(&hive, KEY, &old).unwrap();
            put_back(&hive, UNINSTALL, &line).unwrap();
            let found = options::found_in(&hive.open_subkey(KEY).unwrap(), true).unwrap();
            assert_eq!((found.dir, found.version), (o.dir, "0.2.0".to_owned()));
            assert!(found.capture, "a value that was not there is gone again");
            put_back(&hive, KEY, &none).unwrap();
            assert!(hive.open_subkey(KEY).is_err(), "no key, as it was");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
