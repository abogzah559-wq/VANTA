//! Hidden tray icons (Windows 11): the icons Windows tucks behind the
//! arrow at the taskbar's end, and a switch for each to keep it out on the
//! taskbar instead — the same switch as in Windows' own Settings ›
//! Taskbar › Other system tray icons, which is where it is kept
//! (`HKCU\Control Panel\NotifyIconSettings`). Read when the panel shows
//! them; nothing is watched.
//!
//! Switched through the ledger (`01` §7, one source, [`SOURCE`]), so
//! "Undo" and "Reset everything" put each icon back where it was.

use vanta_core::ledger::{
    migrate::{tray_icon, TRAY_ICONS as SOURCE},
    Change, Edit, Ledger, System, Value,
};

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

/// The icons now, by name.
pub fn list() -> Vec<Icon> {
    #[cfg(windows)]
    {
        merged(win::list())
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Keeps a row's icon out on the taskbar, or lets Windows tuck it away:
/// every key of it. Whether Windows took it. Nothing outside the user's own
/// registry changes, so it is done at once.
pub fn show(ids: &[String], shown: bool) -> bool {
    #[cfg(windows)]
    {
        let Some(dir) = vanta_core::paths::data_dir() else {
            return false;
        };
        let ids: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| win::exists(id))
            .collect();
        let mut sys = vanta_core::ledger::windows::Windows;
        let _only = vanta_core::ledger::lock();
        let Ok(mut ledger) = Ledger::open(&dir, &sys) else {
            return false;
        };
        show_with(&mut sys, &mut ledger, &ids, shown)
    }
    #[cfg(not(windows))]
    {
        let _ = (ids, shown);
        false
    }
}

/// [`show`] for the keys of `ids` that are there, through `ledger`.
pub fn show_with(sys: &mut dyn System, ledger: &mut Ledger, ids: &[&str], shown: bool) -> bool {
    let changes: Vec<Change> = ids
        .iter()
        .map(|id| {
            let target = tray_icon(id);
            // Back to how it was: just as it was (Windows leaves the value
            // out until an icon is switched).
            let first = ledger
                .entries()
                .iter()
                .find(|e| e.source == SOURCE && e.target == target)
                .map(|e| e.before.clone())
                .filter(|before| out(before) == shown);
            let value = first.unwrap_or_else(|| Value::dword(u32::from(shown)));
            Change { target, value }
        })
        .filter(|c| sys.read(&c.target).map_or(true, |now| out(&now) != shown))
        .collect();
    if changes.is_empty() {
        return !ids.is_empty();
    }
    let edit = Edit::Apply {
        source: SOURCE.to_owned(),
        changes,
    };
    ledger.edit(sys, &[edit]).is_empty()
}

/// Whether the switch's value says out on the taskbar.
fn out(value: &Value) -> bool {
    value.as_dword().unwrap_or(0) != 0
}

#[cfg(windows)]
mod win {
    use super::{title, Icon};
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    const ROOT: &str = vanta_core::ledger::migrate::NOTIFY_ICONS;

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

    /// Whether Windows has this key (and it is one of Windows' own).
    pub fn exists(id: &str) -> bool {
        is_id(id)
            && RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey(format!(r"{ROOT}\{id}"))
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
    fn an_icon_switched_is_undone_with_everything_else() {
        let mut sys = vanta_core::ledger::Memory::default();
        // "1": Windows never switched it (no value); "2": out already.
        sys.state.insert(tray_icon("2"), Value::dword(1));
        let first = sys.state.clone();
        let mut ledger = Ledger::in_memory();
        assert!(show_with(&mut sys, &mut ledger, &["1", "2"], true));
        assert_eq!(sys.get(&tray_icon("1")), Value::dword(1));
        // Only what changed is recorded.
        assert_eq!(ledger.sources(), [SOURCE]);
        assert_eq!(ledger.entries().len(), 1);
        // Away again: "1" is as it was, "2" is a change of its own.
        assert!(show_with(&mut sys, &mut ledger, &["1", "2"], false));
        assert_eq!(sys.get(&tray_icon("1")), Value::Missing);
        assert_eq!(ledger.entries().len(), 1);
        assert_eq!(ledger.entries()[0].target, tray_icon("2"));
        // "Reset everything".
        assert!(show_with(&mut sys, &mut ledger, &["1"], true));
        assert!(ledger.undo_all(&mut sys).is_empty());
        for (target, value) in &first {
            assert_eq!(sys.get(target), *value, "{target}");
        }
        assert_eq!(sys.get(&tray_icon("1")), Value::Missing);
        assert!(ledger.entries().is_empty());
        // Windows refuses it: said, and nothing is recorded.
        sys.refused.push(tray_icon("1"));
        assert!(!show_with(&mut sys, &mut ledger, &["1"], true));
        assert!(ledger.entries().is_empty());
        assert!(!show_with(&mut sys, &mut ledger, &[], true));
    }

    #[cfg(windows)]
    #[test]
    fn only_windows_own_keys_are_touched() {
        for id in ["", "..", r"1\..\..\Run", "abc", "12 34"] {
            assert!(!win::exists(id), "{id}");
            assert!(!show(&[id.to_owned()], true), "{id}");
        }
    }
}
