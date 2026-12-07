//! Hidden tray icons (Windows 11): the icons Windows tucks behind the
//! arrow at the taskbar's end, and a switch for each to keep it out on the
//! taskbar instead — the same switch as in Windows' own Settings ›
//! Taskbar › Other system tray icons, which is where it is kept
//! (`HKCU\Control Panel\NotifyIconSettings`). Read when the panel shows
//! them; nothing is watched.
//!
//! What VANTA switches is remembered, so "Reset everything" puts each icon
//! back where it was.

use serde::{Deserialize, Serialize};

/// A program's tray icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    /// Windows' keys for it: a program updated or moved leaves several,
    /// and they are switched together.
    pub ids: Vec<String>,
    pub name: String,
    pub exe: String,
    /// Out on the taskbar (not behind the arrow).
    pub shown: bool,
}

/// What an icon is called: its tooltip's first line, or else its program's
/// file name without the ending.
pub fn title(tooltip: &str, exe: &str) -> String {
    let first = tooltip.lines().next().unwrap_or("").trim();
    if !first.is_empty() {
        return first.chars().take(48).collect();
    }
    let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.to_owned()
}

/// Windows writes a program's folder as a known folder's id in braces:
/// such a path is of use only for its file name.
pub fn file_of(exe: &str) -> &str {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe)
}

/// One row for each program: Windows keeps a key for every version and
/// place a program ran from, which would show the same name several times.
/// Rows with the same name and program file become one, out on the taskbar
/// if any of them is.
pub fn merged(icons: Vec<Icon>) -> Vec<Icon> {
    let mut out: Vec<Icon> = Vec::new();
    for icon in icons {
        let same = out.iter_mut().find(|have| {
            have.name.eq_ignore_ascii_case(&icon.name)
                && file_of(&have.exe).eq_ignore_ascii_case(file_of(&icon.exe))
        });
        match same {
            Some(have) => {
                have.shown |= icon.shown;
                have.ids.extend(icon.ids);
            }
            None => out.push(icon),
        }
    }
    out
}

/// What each icon VANTA switched was before.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Before {
    pub icons: std::collections::BTreeMap<String, bool>,
}

impl Before {
    /// An icon is about to be switched: what it was the first time is
    /// kept; switched back to that, it is forgotten.
    pub fn note(&mut self, id: &str, was: bool, becomes: bool) {
        match self.icons.get(id) {
            Some(first) if *first == becomes => {
                self.icons.remove(id);
            }
            Some(_) => {}
            None if was != becomes => {
                self.icons.insert(id.to_owned(), was);
            }
            None => {}
        }
    }
}

const FILE: &str = "tray-before.json";

/// The icons now, by name.
pub fn list() -> Vec<Icon> {
    #[cfg(windows)]
    {
        merged(win::list())
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Keeps an icon out on the taskbar, or lets Windows tuck it away.
pub fn show(id: &str, shown: bool) -> bool {
    #[cfg(windows)]
    {
        let Some(was) = win::shown(id) else {
            return false;
        };
        if !win::set(id, shown) {
            return false;
        }
        let mut before: Before = super::read(FILE).unwrap_or_default();
        before.note(id, was, shown);
        super::write(FILE, &before);
        true
    }
    #[cfg(not(windows))]
    {
        let _ = (id, shown);
        false
    }
}

/// [`show`] for every key of a row: whether any was switched.
pub fn show_all(ids: &[String], shown: bool) -> bool {
    // Every key is switched, not only up to the first that takes.
    ids.iter().filter(|id| show(id, shown)).count() > 0
}

/// Every icon VANTA switched goes back to where it was.
pub fn reset() {
    #[cfg(windows)]
    {
        let before: Before = super::read(FILE).unwrap_or_default();
        for (id, was) in &before.icons {
            let _ = win::set(id, *was);
        }
        if !before.icons.is_empty() {
            super::write(FILE, &Before::default());
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{title, Icon};
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};
    use winreg::RegKey;

    const ROOT: &str = r"Control Panel\NotifyIconSettings";

    /// Only Windows' own keys (numbers) are ever opened.
    fn is_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_digit())
    }

    pub fn list() -> Vec<Icon> {
        let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(ROOT) else {
            return Vec::new();
        };
        let mut out: Vec<Icon> = root
            .enum_keys()
            .flatten()
            .filter(|id| is_id(id))
            .filter_map(|id| {
                let key = root.open_subkey(&id).ok()?;
                let exe: String = key.get_value("ExecutablePath").ok()?;
                let tip: String = key.get_value("InitialTooltip").unwrap_or_default();
                let shown = key.get_value::<u32, _>("IsPromoted").unwrap_or(0) != 0;
                let name = title(&tip, &exe);
                (!name.is_empty()).then_some(Icon {
                    ids: vec![id],
                    name,
                    exe,
                    shown,
                })
            })
            .collect();
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }

    pub fn shown(id: &str) -> Option<bool> {
        if !is_id(id) {
            return None;
        }
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(format!(r"{ROOT}\{id}"), KEY_QUERY_VALUE)
            .ok()?;
        Some(key.get_value::<u32, _>("IsPromoted").unwrap_or(0) != 0)
    }

    pub fn set(id: &str, shown: bool) -> bool {
        if !is_id(id) {
            return false;
        }
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(format!(r"{ROOT}\{id}"), KEY_SET_VALUE)
            .and_then(|key| key.set_value("IsPromoted", &u32::from(shown)))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_is_called_by_its_tooltip_or_its_program() {
        assert_eq!(title("Steam\nOnline", r"C:\x\steam.exe"), "Steam");
        assert_eq!(
            title("  ", r"C:\Program Files\Foo\Foo Helper.exe"),
            "Foo Helper"
        );
        assert_eq!(
            title("", r"{6D809377-6AF0-444B-8957-A3773F02200E}\Bar\bar.exe"),
            "bar"
        );
        assert_eq!(title("", ""), "");
        assert_eq!(file_of(r"{GUID}\Bar\bar.exe"), "bar.exe");
    }

    #[test]
    fn a_program_with_several_keys_is_one_row() {
        let icon = |id: &str, name: &str, exe: &str, shown| Icon {
            ids: vec![id.to_owned()],
            name: name.to_owned(),
            exe: exe.to_owned(),
            shown,
        };
        let rows = merged(vec![
            icon("1", "Steam", r"C:\a\steam.exe", false),
            icon("2", "steam", r"D:\old\Steam.exe", true),
            icon("3", "Steam", r"C:\a\helper.exe", false),
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ids, vec!["1".to_owned(), "2".to_owned()]);
        // Out on the taskbar if any of its keys is.
        assert!(rows[0].shown);
        assert_eq!(rows[1].ids, vec!["3".to_owned()]);
        assert!(merged(Vec::new()).is_empty());
    }

    #[test]
    fn what_an_icon_was_first_is_what_reset_puts_back() {
        let mut b = Before::default();
        b.note("1", false, true);
        assert_eq!(b.icons.get("1"), Some(&false));
        // Switched again and again: the first state stays the one kept.
        b.note("1", true, true);
        assert_eq!(b.icons.get("1"), Some(&false));
        // Back to how it was: nothing left to put back.
        b.note("1", true, false);
        assert!(b.icons.is_empty());
        // "Switched" to what it already is: nothing to remember.
        b.note("2", true, true);
        assert!(b.icons.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn only_windows_own_keys_are_touched() {
        for id in ["", "..", r"1\..\..\Run", "abc", "12 34"] {
            assert!(!show(id, true), "{id}");
            assert!(!show_all(&[id.to_owned()], true), "{id}");
        }
    }
}
