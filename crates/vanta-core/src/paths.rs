//! Where VANTA keeps its files, and the name its single instance goes by.
//!
//! The installed VANTA keeps its settings in `%APPDATA%\com.vanta.app` and
//! what it can make again (icon caches, the shell's rules) in
//! `%LOCALAPPDATA%\VANTA`. Started with `VANTA_DATA_DIR` set, it keeps the
//! first in that folder and the second in its `local` folder, and runs as
//! its own instance, `VANTA-dev`: a development build runs beside the
//! installed copy without reading or changing that copy's files.

use std::ffi::OsString;
use std::path::PathBuf;

/// The variable that gives VANTA a data folder of its own.
pub const DATA_DIR_VAR: &str = "VANTA_DATA_DIR";

/// The installed copy's single-instance name.
pub const INSTANCE: &str = "com.vanta.app";

/// The app id VANTA's notifications are sent under, by the app and its
/// guard. The uninstaller deletes its registry key.
pub const APP_ID: &str = "com.vanta.app";

/// The single-instance name of a copy with a data folder of its own.
pub const DEV_INSTANCE: &str = "VANTA-dev";

/// The folder `VANTA_DATA_DIR` names; `None` when it is not set (or empty).
pub fn own_dir() -> Option<PathBuf> {
    own_dir_from(std::env::var_os(DATA_DIR_VAR))
}

/// The settings folder: `VANTA_DATA_DIR`, else `%APPDATA%\com.vanta.app`;
/// `None` when neither variable is set.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_from(std::env::var_os(DATA_DIR_VAR), std::env::var_os("APPDATA"))
}

/// The folder for what VANTA can make again: `VANTA_DATA_DIR\local`, else
/// `%LOCALAPPDATA%\VANTA`; `None` when neither variable is set.
pub fn local_dir() -> Option<PathBuf> {
    local_dir_from(
        std::env::var_os(DATA_DIR_VAR),
        std::env::var_os("LOCALAPPDATA"),
    )
}

/// The name the single instance's mutex and show event are made from:
/// [`DEV_INSTANCE`] with a data folder of its own, else [`INSTANCE`].
pub fn instance() -> &'static str {
    instance_from(own_dir().is_some())
}

fn own_dir_from(var: Option<OsString>) -> Option<PathBuf> {
    var.filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn data_dir_from(own: Option<OsString>, appdata: Option<OsString>) -> Option<PathBuf> {
    own_dir_from(own).or_else(|| appdata.map(|a| PathBuf::from(a).join("com.vanta.app")))
}

fn local_dir_from(own: Option<OsString>, local: Option<OsString>) -> Option<PathBuf> {
    match own_dir_from(own) {
        Some(dir) => Some(dir.join("local")),
        None => local.map(|l| PathBuf::from(l).join("VANTA")),
    }
}

fn instance_from(own_dir: bool) -> &'static str {
    if own_dir {
        DEV_INSTANCE
    } else {
        INSTANCE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> Option<OsString> {
        Some(OsString::from(s))
    }

    #[test]
    fn installed_copy_keeps_its_folders() {
        assert_eq!(
            data_dir_from(None, os(r"C:\Users\a\AppData\Roaming")),
            Some(PathBuf::from(r"C:\Users\a\AppData\Roaming\com.vanta.app"))
        );
        assert_eq!(
            local_dir_from(None, os(r"C:\Users\a\AppData\Local")),
            Some(PathBuf::from(r"C:\Users\a\AppData\Local\VANTA"))
        );
        assert_eq!(instance_from(false), "com.vanta.app");
    }

    #[test]
    fn own_folder_holds_both() {
        let own = os(r"D:\dev\data");
        assert_eq!(
            data_dir_from(own.clone(), os(r"C:\Users\a\AppData\Roaming")),
            Some(PathBuf::from(r"D:\dev\data"))
        );
        assert_eq!(
            local_dir_from(own, os(r"C:\Users\a\AppData\Local")),
            Some(PathBuf::from(r"D:\dev\data\local"))
        );
        assert_eq!(instance_from(true), "VANTA-dev");
    }

    #[test]
    fn empty_variable_counts_as_unset() {
        assert_eq!(own_dir_from(os("")), None);
        assert_eq!(
            data_dir_from(os(""), os(r"C:\R")),
            Some(PathBuf::from(r"C:\R\com.vanta.app"))
        );
        assert_eq!(
            local_dir_from(os(""), os(r"C:\L")),
            Some(PathBuf::from(r"C:\L\VANTA"))
        );
    }

    #[test]
    fn nothing_set_is_none() {
        assert_eq!(data_dir_from(None, None), None);
        assert_eq!(local_dir_from(None, None), None);
    }
}
