//! Apps from the Store (packaged apps). They are not files on the desktop,
//! so the Apps page cannot dress them as they are; what it can do is put a
//! normal shortcut to one on the desktop, which then takes looks like any
//! other. The shortcuts made here are remembered, so the reset removes them.
//!
//! Windows' own limit, said on the page: the app's tile in the Start menu
//! and its button on the taskbar draw the picture inside the app's package,
//! which a shortcut's icon does not change.
#![allow(unsafe_code)] // Win32 COM below.

/// The folder Windows lists every installed app in.
const APPS_FOLDER: &str = "shell:AppsFolder";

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
