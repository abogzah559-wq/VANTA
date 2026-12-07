//! Apps from the Store (packaged apps). They are not files on the desktop,
//! so the Apps page cannot dress them as they are; what it can do is put a
//! normal shortcut to one on the desktop, which then takes looks like any
//! other. The shortcuts made here are remembered, so the reset removes them.
//!
//! Windows' own limit, said on the page: the app's tile in the Start menu
//! and its button on the taskbar draw the picture inside the app's package,
//! which a shortcut's icon does not change.
#![allow(unsafe_code)] // Win32 COM below.

use image::RgbaImage;
use std::path::{Path, PathBuf};

/// The folder Windows lists every installed app in.
const APPS_FOLDER: &str = "shell:AppsFolder";
/// The file the made shortcuts are remembered in.
const MADE: &str = "apps-made.json";

/// One packaged app, as Windows names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packaged {
    /// What starts it (`Family!App`).
    pub id: String,
    pub name: String,
}

/// Whether an entry of the apps folder is a packaged app: those are named
/// `PackageFamily!AppId`; a classic program is named by its path or a
/// folder's number instead.
pub fn is_packaged(id: &str) -> bool {
    match id.split_once('!') {
        Some((family, app)) => {
            !family.is_empty()
                && !app.is_empty()
                && family.contains('_')
                && !family.contains(['\\', '/', ':'])
        }
        None => false,
    }
}

/// `name` as a file's name: without what Windows forbids, ends trimmed.
/// Empty when nothing usable is left.
pub fn file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && !"\\/:*?\"<>|".contains(*c))
        .collect();
    let short: String = cleaned.trim_start().chars().take(120).collect();
    // Windows drops dots and spaces at a name's end, in any mix.
    short
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned()
}

/// The names shown, in order, each app once.
fn tidy(mut apps: Vec<Packaged>) -> Vec<Packaged> {
    apps.retain(|a| is_packaged(&a.id) && !file_name(&a.name).is_empty());
    apps.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}

fn made_file() -> Option<PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join(MADE))
}

fn made_at(file: &Path) -> Vec<String> {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn remember_at(file: &Path, path: &Path) {
    let mut all = made_at(file);
    let p = path.to_string_lossy().into_owned();
    if !all.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
        all.push(p);
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ =
        tzt_core::settings::write_whole(file, serde_json::to_vec_pretty(&all).unwrap_or_default());
}

/// Removes the shortcuts remembered in `file` (only shortcuts, and only
/// those still there), then the list itself. Returns how many went.
fn forget_at(file: &Path) -> usize {
    let mut gone = 0;
    for p in made_at(file) {
        let p = PathBuf::from(p);
        let is_link = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if is_link && p.is_file() && std::fs::remove_file(&p).is_ok() {
            gone += 1;
        }
    }
    let _ = std::fs::remove_file(file);
    gone
}

/// The shortcuts VANTA put on the desktop are taken away again (the reset).
pub fn remove_made() -> usize {
    made_file().map_or(0, |f| forget_at(&f))
}

/// Every packaged app on this PC, by name. Slow (asks the shell): call it
/// off the UI thread.
#[cfg(windows)]
pub fn list() -> Vec<Packaged> {
    use crate::desktop_icons::{wide, Com};
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    let _com = Com::new();
    let w = wide(APPS_FOLDER);
    // SAFETY: `w` is NUL-terminated and outlives the call.
    let Ok(folder) =
        (unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(w.as_ptr()), None) })
    else {
        return Vec::new();
    };
    // SAFETY: a live folder item; the handler asked for is its items' list.
    let Ok(items) = (unsafe { folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) })
    else {
        return Vec::new();
    };
    let text = |item: &IShellItem, what: SIGDN| -> Option<String> {
        // SAFETY: a live item; the string it returns is freed below.
        let p = unsafe { item.GetDisplayName(what) }.ok()?;
        // SAFETY: GetDisplayName returned a NUL-terminated string.
        let s = unsafe { p.to_string() }.ok();
        // SAFETY: the string came from GetDisplayName, freed once.
        unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
        s
    };
    let mut out = Vec::new();
    loop {
        let mut one: [Option<IShellItem>; 1] = [None];
        let mut got = 0u32;
        // SAFETY: `one` and `got` are live out-params for one item.
        let _ = unsafe { items.Next(&mut one, Some(&mut got)) };
        let Some(item) = one[0].take().filter(|_| got == 1) else {
            break;
        };
        if let (Some(id), Some(name)) = (
            text(&item, SIGDN_PARENTRELATIVEPARSING),
            text(&item, SIGDN_NORMALDISPLAY),
        ) {
            out.push(Packaged { id, name });
        }
    }
    tidy(out)
}
#[cfg(not(windows))]
pub fn list() -> Vec<Packaged> {
    Vec::new()
}

/// The app's own icon, as Windows shows it.
#[cfg(windows)]
pub fn icon(id: &str) -> Option<RgbaImage> {
    let _com = crate::desktop_icons::Com::new();
    crate::desktop_icons::shell_icon(Path::new(&format!("{APPS_FOLDER}\\{id}")))
}
#[cfg(not(windows))]
pub fn icon(_id: &str) -> Option<RgbaImage> {
    None
}

/// Where the shortcut to an app called `name` goes on the user's desktop.
#[cfg(windows)]
pub fn shortcut_path(name: &str) -> Option<PathBuf> {
    let name = file_name(name);
    if name.is_empty() {
        return None;
    }
    crate::desktop_icons::known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop)
        .map(|d| d.join(format!("{name}.lnk")))
}

/// Puts a shortcut to the packaged app on the user's desktop and remembers
/// it. `None` when Windows refuses, or a file of that name is there already.
#[cfg(windows)]
pub fn add(app: &Packaged) -> Option<PathBuf> {
    use crate::desktop_icons::{wide, Com};
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILFree, IShellLinkW, SHParseDisplayName, ShellLink};
    if !is_packaged(&app.id) {
        return None;
    }
    let path = shortcut_path(&app.name)?;
    if path.exists() {
        return None;
    }
    let _com = Com::new();
    let target = wide(&format!("{APPS_FOLDER}\\{}", app.id));
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    // SAFETY: `target` is NUL-terminated; `pidl` is a live out-param, freed
    // below.
    unsafe { SHParseDisplayName(PCWSTR(target.as_ptr()), None, &mut pidl, 0, None) }.ok()?;
    if pidl.is_null() {
        return None;
    }
    let saved = (|| {
        // SAFETY: plain COM creation on a thread with COM set up (`Com`).
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
        let name = wide(&app.name);
        // SAFETY: `pidl` is the live list from above; `name` NUL-terminated.
        unsafe {
            link.SetIDList(pidl).ok()?;
            let _ = link.SetDescription(PCWSTR(name.as_ptr()));
        }
        let file: IPersistFile = link.cast().ok()?;
        let w = wide(&path.to_string_lossy());
        // SAFETY: `w` is NUL-terminated and outlives the call.
        unsafe { file.Save(PCWSTR(w.as_ptr()), true) }.ok()
    })();
    // SAFETY: from SHParseDisplayName above, freed once.
    unsafe { ILFree(Some(pidl)) };
    saved?;
    if let Some(f) = made_file() {
        remember_at(&f, &path);
    }
    Some(path)
}
#[cfg(not(windows))]
pub fn add(_app: &Packaged) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn app(id: &str, name: &str) -> Packaged {
        Packaged {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn packaged_apps_are_told_from_classic_programs() {
        assert!(is_packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(is_packaged("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!is_packaged(
            r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"
        ));
        assert!(!is_packaged(r"C:\Games\play!\play.exe"));
        assert!(!is_packaged("Chrome"));
        assert!(!is_packaged("!App"));
        assert!(!is_packaged("Family_x!"));
    }

    #[test]
    fn a_name_becomes_a_file_name_windows_accepts() {
        assert_eq!(file_name("Xbox"), "Xbox");
        assert_eq!(file_name("  Films & TV  "), "Films & TV");
        assert_eq!(file_name("Mail: Calendar?"), "Mail Calendar");
        assert_eq!(file_name("a/b\\c"), "abc");
        assert_eq!(file_name("Notes..."), "Notes");
        assert_eq!(file_name("Notes. ."), "Notes");
        assert_eq!(file_name("???"), "");
    }

    #[test]
    fn the_list_is_by_name_with_each_app_once() {
        let got = tidy(vec![
            app("B_1!App", "zeta"),
            app(r"C:\x\tool.exe", "Tool"),
            app("A_1!App", "Alpha"),
            app("B_1!App", "zeta"),
            app("C_1!App", "???"),
        ]);
        assert_eq!(got, vec![app("A_1!App", "Alpha"), app("B_1!App", "zeta")]);
    }

    #[test]
    fn the_reset_removes_only_the_shortcuts_made_here() {
        let dir = std::env::temp_dir().join(format!("vanta-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (made, other, not_link) = (
            dir.join("Made.lnk"),
            dir.join("Other.lnk"),
            dir.join("Paper.txt"),
        );
        for f in [&made, &other, &not_link] {
            std::fs::write(f, b"x").unwrap();
        }
        let list = dir.join("data").join(MADE);
        remember_at(&list, &made);
        remember_at(&list, &made);
        // A list that was tampered with never deletes anything but shortcuts.
        remember_at(&list, &not_link);
        remember_at(&list, &dir.join("Gone.lnk"));
        assert_eq!(made_at(&list).len(), 3, "each path once");
        assert_eq!(forget_at(&list), 1);
        assert!(!made.exists());
        assert!(other.exists(), "a shortcut VANTA did not make stays");
        assert!(not_link.exists());
        assert!(!list.exists());
        assert_eq!(forget_at(&list), 0, "nothing left to remove");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On a real PC (run by hand): the Store apps are listed with icons,
    /// and a shortcut to one is made, read back and taken away.
    #[cfg(windows)]
    #[test]
    #[ignore = "touches the real desktop"]
    fn a_real_store_app_gets_a_shortcut() {
        let apps = list();
        println!("{} packaged apps", apps.len());
        assert!(!apps.is_empty());
        let with_icon = apps.iter().filter(|a| icon(&a.id).is_some()).count();
        println!("{with_icon} with an icon");
        assert!(with_icon * 10 >= apps.len() * 8, "most apps have an icon");
        let app = apps
            .iter()
            .find(|a| shortcut_path(&a.name).is_some_and(|p| !p.exists()))
            .expect("an app not on the desktop yet");
        let path = add(app).expect("the shortcut is made");
        println!("made {}", path.display());
        let _com = crate::desktop_icons::Com::new();
        let shown = crate::desktop_icons::shell_icon(&path);
        assert!(add(app).is_none(), "never written over");
        std::fs::remove_file(&path).unwrap();
        assert!(shown.is_some(), "the shortcut shows the app's icon");
    }

    proptest! {
        #[test]
        fn a_file_name_never_holds_what_windows_forbids(name in "\\PC{0,200}") {
            let f = file_name(&name);
            prop_assert!(!f.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']));
            prop_assert!(!f.ends_with('.') && !f.ends_with(' ') && !f.starts_with(' '));
            prop_assert!(f.chars().count() <= 120);
        }

        #[test]
        fn a_packaged_name_never_reads_as_a_path(id in "\\PC{0,60}") {
            if is_packaged(&id) {
                let family = id.split('!').next().unwrap_or_default();
                prop_assert!(!family.contains(['\\', '/', ':']));
            }
        }
    }
}
