//! 0.1.0's records of what it changed (`03` F4.1), read into the ledger
//! once, when there is no ledger yet: its tweaks (`tweaks-backup.json`),
//! Windows' looks (`looks-before.json`), the accent colour
//! (`accent-before.json`), the apps' icons (`apps-originals.json`), the tray
//! icons (`tray-before.json`) and the background (its settings).
//!
//! An entry is made only where Windows now differs from the record (what
//! is no longer changed has nothing to undo), dated by the record's file.
//! The files stay as they are.

use super::{Entry, Hive, System, Target, Value};
use crate::tweaks::{self, catalog, Op, Val};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// 0.1.0's record of each tweak it turned on: per operation, what was
/// there (none for a command).
pub const TWEAKS: &str = "tweaks-backup.json";
/// 0.1.0's record of Windows' looks before its first change of them.
pub const LOOKS: &str = "looks-before.json";
/// 0.1.0's record of the accent colour's values ("key|name": type and
/// bytes, or none).
pub const ACCENT: &str = "accent-before.json";
/// 0.1.0's record of each shortcut's icon before it gave it another.
pub const ICONS: &str = "apps-originals.json";
/// 0.1.0's record of whether each tray icon it switched was out on the
/// taskbar.
pub const TRAY: &str = "tray-before.json";
/// 0.1.0's settings, where it kept Windows' own background.
pub const SETTINGS: &str = "vanta-settings.json";
/// The ledger's source for the desktop's background (`07` P3.1).
pub const WALLPAPER: &str = "wallpaper";
/// The ledger's source for the tray icons kept out on the taskbar.
pub const TRAY_ICONS: &str = "tray-icons";
/// Where Windows keeps each tray icon's switch, a key an icon.
pub const NOTIFY_ICONS: &str = r"Control Panel\NotifyIconSettings";

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const SHELL_ICONS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Shell Icons";
const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// Everything 0.1.0 recorded in `dir` that Windows still shows changed. An
/// error: a record is there and cannot be read now (another program has it);
/// it is asked for again rather than lost.
pub fn from_010(dir: &Path, sys: &dyn System) -> Result<Vec<Entry>, String> {
    for name in [TWEAKS, LOOKS, ACCENT, ICONS, TRAY, SETTINGS] {
        match std::fs::File::open(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{name}: {e}"));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    from_tweaks(dir, sys, &mut out);
    from_looks(dir, sys, &mut out);
    from_accent(dir, sys, &mut out);
    from_icons(dir, sys, &mut out);
    from_tray(dir, sys, &mut out);
    from_background(dir, sys, &mut out);
    Ok(out)
}

/// A record and when its file was written (seconds since 1970).
fn record<T: DeserializeOwned>(dir: &Path, name: &str) -> Option<(T, u64)> {
    let path = dir.join(name);
    let at = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some((value, at))
}

/// Records `target` under `source` when it now holds something else than
/// `before`.
fn changed(
    out: &mut Vec<Entry>,
    sys: &dyn System,
    source: &str,
    target: Target,
    before: Value,
    at: u64,
) {
    let Ok(now) = sys.read(&target) else {
        return;
    };
    if now != before {
        out.push(Entry {
            source: source.to_owned(),
            target,
            before,
            after: now,
            at,
        });
    }
}

/// Where Windows keeps whether a tray icon is out on the taskbar.
pub fn tray_icon(id: &str) -> Target {
    Target::Registry {
        hive: Hive::User,
        key: format!(r"{NOTIFY_ICONS}\{id}"),
        name: "IsPromoted".to_owned(),
    }
}

/// 0.1.0's `tray_icons::Before`.
#[derive(Deserialize)]
struct TrayWas {
    icons: BTreeMap<String, bool>,
}

fn from_tray(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((was, at)) = record::<TrayWas>(dir, TRAY) else {
        return;
    };
    for (id, shown) in was.icons {
        let target = tray_icon(&id);
        // Away: 0 or no value. A key Windows dropped has nothing to undo.
        let away = |v: &Value| v.as_dword().unwrap_or(0) == 0;
        match sys.read(&target) {
            Ok(now) if now != Value::Missing && away(&now) == shown => {}
            _ => continue,
        }
        let before = Value::dword(u32::from(shown));
        changed(out, sys, TRAY_ICONS, target, before, at);
    }
}

/// 0.1.0's record of Windows' own background, kept in its settings the
/// first time it replaced it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldBackground {
    #[serde(default)]
    desktop_background_before: Option<crate::desktop_background::DesktopBackground>,
}

fn from_background(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((old, at)) = record::<OldBackground>(dir, SETTINGS) else {
        return;
    };
    let Some(before) = old.desktop_background_before else {
        return;
    };
    let Ok(Value::Desktop { pictures, .. }) = sys.read(&Target::Desktop) else {
        return;
    };
    let screens: Vec<String> = pictures.into_iter().map(|(id, _)| id).collect();
    if screens.is_empty() {
        return;
    }
    let before = crate::desktop::kept_by_old(&before, &screens);
    changed(out, sys, WALLPAPER, Target::Desktop, before, at);
}

fn from_tweaks(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((backup, at)) = record::<BTreeMap<String, Vec<Option<Val>>>>(dir, TWEAKS) else {
        return;
    };
    for (id, befores) in backup {
        let Some(t) = catalog::find(&id) else {
            continue;
        };
        if !tweaks::fits(&t, &befores) {
            continue;
        }
        let source = super::tweak_source(&id);
        let mut command = false;
        for (op, before) in t.ops.iter().zip(&befores) {
            let target = super::tweak_target(&t, op);
            match (op.made(), before) {
                (Op::Reg { .. }, Some(v)) => {
                    changed(out, sys, &source, target, Value::from_val(v), at);
                }
                // 0.1.0 kept the start type's number only: the number
                // decides whether it changed, and when it is the tweak's
                // own "off" the start type is that one (delayed or not).
                (Op::Service { off, .. }, Some(Val::Dword(code))) => {
                    let Ok(now @ Value::Start { code: c, .. }) = sys.read(&target) else {
                        continue;
                    };
                    if c == *code {
                        continue;
                    }
                    let before = match Value::from_start(*off) {
                        v @ Value::Start { code: o, .. } if o == *code => v,
                        _ => Value::Start {
                            code: *code,
                            delayed: false,
                        },
                    };
                    out.push(Entry {
                        source: source.clone(),
                        target,
                        before,
                        after: now,
                        at,
                    });
                }
                // 0.1.0's Ultimate Performance was a command, recorded
                // when turned on; its "off" was Windows' Balanced plan.
                (Op::Plan { .. }, _) => {
                    let before = Value::Plan {
                        guid: tweaks::BALANCED.to_owned(),
                    };
                    changed(out, sys, &source, target, before, at);
                }
                // Recorded when 0.1.0 turned it on: it was off.
                (Op::Cmd { .. }, _) if !command => {
                    command = true;
                    changed(out, sys, &source, target, Value::Flag { on: false }, at);
                }
                _ => {}
            }
        }
    }
}

fn from_looks(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((looks, at)) = record::<BTreeMap<String, serde_json::Value>>(dir, LOOKS) else {
        return;
    };
    let win11 = sys
        .read(&Target::Registry {
            hive: Hive::Machine,
            key: VERSION.to_owned(),
            name: "CurrentBuildNumber".to_owned(),
        })
        .ok()
        .and_then(|v| sz(&v))
        .and_then(|b| b.trim().parse::<u32>().ok())
        .is_some_and(|b| b >= 22000);
    // Numbers: the field, where it lives, and what Windows reads when the
    // value is not there (0.1.0's `aesthetics::read`).
    let numbers: [(&str, &str, &[&str], u32); 3] = [
        ("align", ADV, &["TaskbarAl"], u32::from(win11)),
        (
            "combine",
            ADV,
            &["TaskbarGlomLevel", "MMTaskbarGlomLevel"],
            0,
        ),
        ("search", SEARCH, &["SearchboxTaskbarMode"], 1),
    ];
    // On or off: the field, where it lives, its default, and whether the
    // value says the opposite ("HideIcons" for desktop icons shown).
    let flags: [(&str, &str, &str, u32, bool); 8] = [
        ("taskView", ADV, "ShowTaskViewButton", 1, false),
        ("smallIcons", ADV, "TaskbarSmallIcons", 0, false),
        ("desktopIcons", ADV, "HideIcons", 0, true),
        ("darkApps", PERS, "AppsUseLightTheme", 1, true),
        ("darkSystem", PERS, "SystemUsesLightTheme", 1, true),
        ("transparency", PERS, "EnableTransparency", 1, false),
        ("accentTitles", DWM, "ColorPrevalence", 0, false),
        ("seconds", ADV, "ShowSecondsInSystemClock", 0, false),
    ];
    let mut number = |field: &str, key: &str, name: &str, before: u32, default: u32| {
        let target = Target::Registry {
            hive: Hive::User,
            key: key.to_owned(),
            name: name.to_owned(),
        };
        let Ok(now) = sys.read(&target) else {
            return;
        };
        let reads = match &now {
            Value::Missing => Some(default),
            v => v.as_dword(),
        };
        if reads != Some(before) {
            out.push(Entry {
                source: format!("look:{field}"),
                target,
                before: Value::dword(before),
                after: now,
                at,
            });
        }
    };
    for (field, key, names, default) in numbers {
        let Some(before) = looks.get(field).and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Ok(before) = u32::try_from(before) else {
            continue;
        };
        for name in names {
            number(field, key, name, before, default);
        }
    }
    for (field, key, name, default, opposite) in flags {
        if let Some(on) = looks.get(field).and_then(serde_json::Value::as_bool) {
            number(field, key, name, u32::from(on != opposite), default);
        }
    }
    if let Some(on) = looks.get("autoHide").and_then(serde_json::Value::as_bool) {
        changed(
            out,
            sys,
            "look:autoHide",
            Target::TaskbarAutoHide,
            Value::Flag { on },
            at,
        );
    }
    // Shortcut arrows shown: no "29" icon of the machine's. Hidden before
    // 0.1.0 is a picture it did not keep.
    if looks.get("arrows").and_then(serde_json::Value::as_bool) == Some(true) {
        changed(
            out,
            sys,
            "look:arrows",
            shortcut_arrows(),
            Value::Missing,
            at,
        );
    }
}

/// Where Windows reads the shortcut arrow's picture from (the machine's
/// "29" icon): what 0.1.0 changed to hide the arrows.
pub fn shortcut_arrows() -> Target {
    Target::Registry {
        hive: Hive::Machine,
        key: SHELL_ICONS.to_owned(),
        name: "29".to_owned(),
    }
}

fn from_accent(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((was, at)) = record::<AccentWas>(dir, ACCENT) else {
        return;
    };
    for (place, value) in was {
        let Some((key, name)) = place.split_once('|') else {
            continue;
        };
        let target = Target::Registry {
            hive: Hive::User,
            key: key.to_owned(),
            name: name.to_owned(),
        };
        let before = value.map_or(Value::Missing, |(kind, bytes)| Value::Registry {
            kind,
            bytes,
        });
        changed(out, sys, "accent", target, before, at);
    }
}

/// A shortcut's icon before 0.1.0 changed it.
#[derive(Deserialize)]
struct IconBefore {
    icon: String,
    index: i32,
}

/// 0.1.0's accent record.
type AccentWas = BTreeMap<String, Option<(u32, Vec<u8>)>>;

fn from_icons(dir: &Path, sys: &dyn System, out: &mut Vec<Entry>) {
    let Some((befores, at)) = record::<BTreeMap<String, IconBefore>>(dir, ICONS) else {
        return;
    };
    for (shortcut, b) in befores {
        let before = if b.icon.is_empty() {
            Value::Missing
        } else {
            Value::Icon {
                path: b.icon,
                index: b.index,
            }
        };
        let target = Target::ShortcutIcon {
            path: shortcut.into(),
        };
        changed(out, sys, "app-icons", target, before, at);
    }
}

/// The text of a `REG_SZ`.
fn sz(v: &Value) -> Option<String> {
    let Value::Registry { kind, bytes } = v else {
        return None;
    };
    if *kind != Value::REG_SZ {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests;
