//! The look Apps (`07` P1) gives an app, as the bar draws it (`04` S1.4):
//! the icon VANTA made for it, which the app's shortcuts point at
//! (`%LOCALAPPDATA%\VANTA\icons`, P1.7). The bar draws that icon in place
//! of the app's own in every state, so the look stays while the app is
//! open, where Windows' taskbar shows the program's own icon again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vanta_shell::{icons, pins};

/// For each app (the bar's id, in small letters) a shortcut to which points
/// at an icon VANTA made that is still there, that icon (`file,index`).
/// Shortcuts are looked for pinned to the taskbar, kept by VANTA, on the
/// desktop (the user's, then everyone's) and in Start, and the first found
/// in that order counts. Off the UI thread, with COM.
pub fn made_looks() -> HashMap<String, (String, i32)> {
    let Some(made) = made_folder() else {
        return HashMap::new();
    };
    let mut looks = HashMap::new();
    for link in shortcuts() {
        let Some((file, index)) = icons::link_icon_location(&link) else {
            continue;
        };
        if !is_made(&file, &made) || !Path::new(&file).is_file() {
            continue;
        }
        if let Some(app) = pins::link_app(&link) {
            looks.entry(app.to_lowercase()).or_insert((file, index));
        }
    }
    looks
}

/// Where VANTA puts the icons it makes for apps, in small letters with a
/// closing backslash.
fn made_folder() -> Option<String> {
    let folder = vanta_core::paths::local_dir()?.join("icons");
    Some(format!(
        "{}\\",
        folder
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_lowercase()
    ))
}

/// `true` when `file` is in `made` (see [`made_folder`]).
fn is_made(file: &str, made: &str) -> bool {
    file.to_lowercase().starts_with(made)
}

/// The shortcuts that may carry an app's look, in the order they count.
fn shortcuts() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop,
    };
    let mut folders: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        folders.push((
            PathBuf::from(appdata)
                .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
            false,
        ));
    }
    if let Some(data) = vanta_core::paths::data_dir() {
        folders.push((data.join("pins"), false));
    }
    for (id, deep) in [
        (&FOLDERID_Desktop, false),
        (&FOLDERID_PublicDesktop, false),
        (&FOLDERID_Programs, true),
        (&FOLDERID_CommonPrograms, true),
    ] {
        if let Some(folder) = known_folder(id) {
            folders.push((folder, deep));
        }
    }
    let mut links = Vec::new();
    for (folder, deep) in folders {
        links_under(&folder, deep, &mut links);
    }
    links
}

/// The shortcuts in `dir` (and its folders when `deep`), in name order.
fn links_under(dir: &Path, deep: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut here: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    here.sort();
    for path in here {
        if path.is_dir() {
            if deep {
                links_under(&path, deep, out);
            }
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            out.push(path);
        }
    }
}

#[allow(unsafe_code)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: the path the shell allocates is copied, then freed once.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::is_made;

    #[test]
    fn only_icons_in_vanta_s_folder_are_looks() {
        let made = r"c:\users\a\appdata\local\vanta\icons\";
        assert!(is_made(
            r"C:\Users\A\AppData\Local\VANTA\icons\0a1b-17.ico",
            made
        ));
        assert!(!is_made(
            r"C:\Users\A\AppData\Local\VANTA\icons2\x.ico",
            made
        ));
        assert!(!is_made(r"C:\Windows\System32\imageres.dll", made));
    }
}
