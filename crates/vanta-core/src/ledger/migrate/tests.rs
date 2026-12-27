use super::*;
use crate::ledger::{Ledger, Memory, FILE};

/// What 0.1.0 recorded for a tweak turned on: per operation what was
/// there (nothing for a registry value, automatic for a service).
fn found(t: &tweaks::Tweak) -> Vec<Option<Val>> {
    t.ops
        .iter()
        .map(|op| match op.made() {
            Op::Reg { .. } => Some(Val::Missing),
            Op::Service { .. } => Some(Val::Dword(2)),
            Op::Cmd { .. } | Op::Plan { .. } => None,
            Op::Dropped(_) => unreachable!(),
        })
        .collect()
}

/// A tweak's operations made on, in `sys`.
fn turn_on(sys: &mut Memory, t: &tweaks::Tweak) {
    for op in &t.ops {
        match op.made() {
            Op::Reg {
                hive,
                path,
                name,
                on,
                ..
            } => {
                sys.state.insert(
                    Target::Registry {
                        hive: (*hive).into(),
                        key: (*path).into(),
                        name: (*name).into(),
                    },
                    Value::from_val(on),
                );
            }
            Op::Service { name, on, .. } => {
                sys.state.insert(
                    Target::Service {
                        name: (*name).into(),
                    },
                    Value::from_start(*on),
                );
            }
            Op::Cmd { .. } => {
                sys.state.insert(
                    Target::TweakCommand { tweak: t.id.into() },
                    Value::Flag { on: true },
                );
            }
            // 0.1.0 made its copy of Ultimate Performance under the
            // template's GUID.
            Op::Plan { .. } => {
                sys.state.insert(
                    Target::PowerPlan,
                    Value::Plan {
                        guid: tweaks::ULTIMATE.into(),
                    },
                );
            }
            Op::Dropped(_) => unreachable!(),
        }
    }
}

fn user(key: &str, name: &str) -> Target {
    Target::Registry {
        hive: Hive::User,
        key: key.into(),
        name: name.into(),
    }
}

/// 0.1.0's record of what it found before a tweak, as it wrote it.
fn record_tweak(dir: &Path, id: &str, before: Vec<Option<Val>>) {
    let file = dir.join(TWEAKS);
    let mut all: BTreeMap<String, Vec<Option<Val>>> = std::fs::read(&file)
        .map(|b| serde_json::from_slice(&b).unwrap())
        .unwrap_or_default();
    all.insert(id.to_owned(), before);
    std::fs::write(file, serde_json::to_string_pretty(&all).unwrap()).unwrap();
}

/// `03` F4.1 "all old undo data readable": a record of each kind 0.1.0
/// kept, in its own format, becomes entries where Windows still differs
/// from it, and none where it does not; undoing them all puts back what
/// 0.1.0 recorded.
#[test]
fn every_record_of_0_1_0_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut sys = Memory::default();
    // Tweaks: a machine value, a service and a command turned on and still
    // on, a registry tweak turned off since, a tweak no longer known.
    let on = [
        "long_paths_on",
        "sysmain_off",
        "search_index_off",
        "hibernate_off",
    ];
    for id in on {
        let t = catalog::find(id).unwrap();
        record_tweak(d, id, found(&t));
        turn_on(&mut sys, &t);
    }
    let off = catalog::all()
        .into_iter()
        .find(|t| !on.contains(&t.id) && t.ops.iter().all(|op| matches!(op, Op::Reg { .. })))
        .unwrap();
    record_tweak(d, off.id, found(&off));
    let mut backup: serde_json::Value =
        serde_json::from_slice(&std::fs::read(d.join(TWEAKS)).unwrap()).unwrap();
    backup["gone_tweak"] = serde_json::json!([{ "Dword": 1 }]);
    std::fs::write(d.join(TWEAKS), backup.to_string()).unwrap();
    // Looks, as `system_reset::remember_looks` wrote them, on Windows 11.
    std::fs::write(
        d.join(LOOKS),
        r#"{"align":0,"combine":0,"search":1,"taskView":true,"autoHide":false,"smallIcons":false,"arrows":true,"desktopIcons":true,"darkApps":false,"darkSystem":false,"transparency":true,"accentTitles":false,"seconds":false}"#,
    )
    .unwrap();
    sys.state.insert(
        Target::Registry {
            hive: Hive::Machine,
            key: VERSION.into(),
            name: "CurrentBuildNumber".into(),
        },
        Value::sz("26300"),
    );
    sys.state
        .insert(user(ADV, "MMTaskbarGlomLevel"), Value::dword(2));
    sys.state
        .insert(user(PERS, "AppsUseLightTheme"), Value::dword(0));
    sys.state
        .insert(user(PERS, "EnableTransparency"), Value::dword(1));
    sys.state
        .insert(Target::TaskbarAutoHide, Value::Flag { on: true });
    let arrows = Target::Registry {
        hive: Hive::Machine,
        key: SHELL_ICONS.into(),
        name: "29".into(),
    };
    sys.state.insert(arrows.clone(), Value::sz("blank.ico"));
    // The accent colour, as `accent::sys::keep_before` wrote it.
    std::fs::write(
        d.join(ACCENT),
        r#"{"Control Panel\\Desktop|AutoColorization":null,"Software\\Microsoft\\Windows\\DWM|AccentColor":[4,[1,0,0,0]]}"#,
    )
    .unwrap();
    sys.state.insert(user(DWM, "AccentColor"), Value::dword(2));
    // App icons, as `desktop_icons::save_befores` wrote them.
    std::fs::write(
        d.join(ICONS),
        r#"{
  "C:\\Users\\x\\Desktop\\App.lnk": {
    "icon": "C:\\App\\app.exe",
    "index": 0
  },
  "C:\\Users\\x\\Desktop\\Other.lnk": {
    "icon": "",
    "index": 0
  }
}"#,
    )
    .unwrap();
    // Tray icons, as `tray_icons::show` wrote them: one still out, one
    // tucked away again since, one of a program gone from Windows' list.
    std::fs::write(d.join(TRAY), r#"{"icons":{"1":false,"2":false,"3":true}}"#).unwrap();
    sys.state.insert(tray_icon("1"), Value::dword(1));
    sys.state.insert(tray_icon("2"), Value::dword(0));
    let app = Target::ShortcutIcon {
        path: r"C:\Users\x\Desktop\App.lnk".into(),
    };
    sys.state.insert(
        app.clone(),
        Value::Icon {
            path: r"C:\Users\x\AppData\Local\VANTA\icons\a.ico".into(),
            index: 0,
        },
    );

    let mut ledger = Ledger::open(d, &sys).unwrap();
    let mut sources = ledger.sources();
    sources.sort_unstable();
    assert_eq!(
        sources,
        [
            "accent",
            "app-icons",
            "look:align",
            "look:arrows",
            "look:autoHide",
            "look:combine",
            "look:darkApps",
            TRAY_ICONS,
            "tweak:hibernate_off",
            "tweak:long_paths_on",
            "tweak:search_index_off",
            "tweak:sysmain_off",
        ]
    );
    let entry = |t: &Target| {
        ledger
            .entries()
            .iter()
            .find(|e| e.target == *t)
            .unwrap()
            .clone()
    };
    assert_eq!(entry(&user(ADV, "TaskbarAl")).before, Value::dword(0));
    assert_eq!(entry(&user(ADV, "TaskbarAl")).after, Value::Missing);
    assert_eq!(
        entry(&user(PERS, "AppsUseLightTheme")).before,
        Value::dword(1)
    );
    assert_eq!(entry(&arrows).before, Value::Missing);
    assert_eq!(entry(&tray_icon("1")).before, Value::dword(0));
    assert_eq!(
        entry(&user(DWM, "AccentColor")).before,
        Value::Registry {
            kind: 4,
            bytes: vec![1, 0, 0, 0]
        }
    );
    assert_eq!(
        entry(&app).before,
        Value::Icon {
            path: r"C:\App\app.exe".into(),
            index: 0
        }
    );
    let sysmain = Target::Service {
        name: "SysMain".into(),
    };
    assert_eq!(
        entry(&sysmain).before,
        Value::Start {
            code: 2,
            delayed: false
        }
    );
    // Its own "off" is delayed: so was what 0.1.0 found.
    let search = Target::Service {
        name: "WSearch".into(),
    };
    assert_eq!(
        entry(&search).before,
        Value::Start {
            code: 2,
            delayed: true
        }
    );
    assert!(ledger.entries().iter().all(|e| e.at > 0), "dated");

    // Undone, Windows is as 0.1.0 found it.
    assert!(ledger.undo_all(&mut sys).is_empty());
    assert_eq!(sys.get(&user(ADV, "TaskbarAl")), Value::dword(0));
    assert_eq!(sys.get(&arrows), Value::Missing);
    assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: false });
    assert_eq!(
        sys.get(&Target::TweakCommand {
            tweak: "hibernate_off".into()
        }),
        Value::Flag { on: false }
    );
    // Read once: the ledger's file is there now, and 0.1.0's stay.
    assert!(d.join(FILE).exists() && d.join(TWEAKS).exists());
    assert!(Ledger::open(d, &sys).unwrap().entries().is_empty());
}

/// A tweak that gained an operation since 0.1.0 and the power plan, which
/// 0.1.0 changed by a command: their records still become entries, and
/// undoing them puts back what was there.
#[test]
fn a_record_of_a_tweak_changed_since_0_1_0_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let mut sys = Memory::default();
    let background = catalog::find("background_apps_off").unwrap();
    let first = crate::ledger::tweak_target(&background, &background.ops[0]);
    record_tweak(d, background.id, vec![Some(Val::Dword(0))]);
    sys.state.insert(first.clone(), Value::dword(1));
    let ultimate = catalog::find("power_ultimate").unwrap();
    record_tweak(d, ultimate.id, vec![None]);
    turn_on(&mut sys, &ultimate);
    let mut ledger = Ledger::open(d, &sys).unwrap();
    let mut entries: Vec<(String, Target, Value)> = ledger
        .entries()
        .iter()
        .map(|e| (e.source.clone(), e.target.clone(), e.before.clone()))
        .collect();
    entries.sort();
    let balanced = Value::Plan {
        guid: tweaks::BALANCED.into(),
    };
    assert_eq!(
        entries,
        [
            (
                "tweak:background_apps_off".into(),
                first.clone(),
                Value::dword(0)
            ),
            (
                "tweak:power_ultimate".into(),
                Target::PowerPlan,
                balanced.clone()
            ),
        ]
    );
    assert!(ledger.undo_all(&mut sys).is_empty());
    assert_eq!(sys.state[&first], Value::dword(0));
    assert_eq!(sys.state[&Target::PowerPlan], balanced);
}

#[test]
fn a_record_that_cannot_be_read_is_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    std::fs::write(d.join(TWEAKS), "{").unwrap();
    std::fs::write(d.join(LOOKS), "[]").unwrap();
    std::fs::write(d.join(ICONS), r#"{"a.lnk": 3}"#).unwrap();
    std::fs::write(
        d.join(ACCENT),
        r#"{"Software\\Microsoft\\Windows\\DWM|AccentColor":null}"#,
    )
    .unwrap();
    let mut sys = Memory::default();
    sys.state.insert(user(DWM, "AccentColor"), Value::dword(5));
    let ledger = Ledger::open(d, &sys).unwrap();
    assert_eq!(ledger.sources(), ["accent"]);
}

#[test]
fn no_two_tweaks_change_the_same_place() {
    let mut seen: Vec<(String, &str)> = Vec::new();
    for t in catalog::all() {
        for op in &t.ops {
            let place = match op.made() {
                Op::Reg {
                    hive, path, name, ..
                } => format!("{hive:?} {path} {name}").to_lowercase(),
                Op::Service { name, .. } => format!("service {name}").to_lowercase(),
                Op::Plan { .. } => "power plan".to_owned(),
                Op::Cmd { .. } | Op::Dropped(_) => continue,
            };
            if let Some((_, other)) = seen.iter().find(|(p, _)| *p == place) {
                panic!("{place}: {other} and {}", t.id);
            }
            seen.push((place, t.id));
        }
    }
}

/// 0.1.0's looks record's fields.
const LOOK_FIELDS: [&str; 13] = [
    "align",
    "combine",
    "search",
    "taskView",
    "autoHide",
    "smallIcons",
    "arrows",
    "desktopIcons",
    "darkApps",
    "darkSystem",
    "transparency",
    "accentTitles",
    "seconds",
];

/// A real install's records (`VANTA_010_RECORDS`: a copy of 0.1.0's data
/// folder), read against this Windows without writing: every file there
/// reads in 0.1.0's format, every tweak is the catalog's with values that
/// fit it, every look is known; prints what the ledger gets.
#[cfg(windows)]
#[test]
#[ignore = "needs VANTA_010_RECORDS, a copy of a real 0.1.0 data folder"]
fn a_real_install_s_records_are_read() {
    let dir = std::path::PathBuf::from(std::env::var_os("VANTA_010_RECORDS").unwrap());
    let mut files = 0;
    if dir.join(TWEAKS).exists() {
        let (backup, _) = record::<BTreeMap<String, Vec<Option<Val>>>>(&dir, TWEAKS).unwrap();
        for (id, befores) in &backup {
            let t = catalog::find(id).unwrap_or_else(|| panic!("{id}: not in the catalog"));
            assert!(tweaks::fits(&t, befores), "{id}: {befores:?}");
        }
        eprintln!("{TWEAKS}: {} tweak(s)", backup.len());
        files += 1;
    }
    if dir.join(LOOKS).exists() {
        let (looks, _) = record::<BTreeMap<String, serde_json::Value>>(&dir, LOOKS).unwrap();
        for field in looks.keys() {
            assert!(LOOK_FIELDS.contains(&field.as_str()), "{field}: not a look");
        }
        eprintln!("{LOOKS}: {} look(s)", looks.len());
        files += 1;
    }
    if dir.join(ACCENT).exists() {
        let (was, _) = record::<AccentWas>(&dir, ACCENT).unwrap();
        assert!(was.keys().all(|k| k.contains('|')));
        eprintln!("{ACCENT}: {} value(s)", was.len());
        files += 1;
    }
    if dir.join(ICONS).exists() {
        let (icons, _) = record::<BTreeMap<String, IconBefore>>(&dir, ICONS).unwrap();
        eprintln!("{ICONS}: {} shortcut(s)", icons.len());
        files += 1;
    }
    assert!(files > 0, "no 0.1.0 record in {}", dir.display());
    let entries = from_010(&dir, &crate::ledger::windows::Windows).unwrap();
    let mut sources: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &entries {
        *sources.entry(e.source.as_str()).or_default() += 1;
    }
    eprintln!("ledger: {} entr(ies) {sources:?}", entries.len());
}

#[test]
fn the_background_0_1_0_kept_is_what_undo_puts_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(
        dir.join(SETTINGS),
        r#"{"desktopBackgroundBefore":{"path":"C:\\w\\own.jpg","fit":"fill"}}"#,
    )
    .unwrap();
    let mut sys = Memory::default();
    let shown = Value::Desktop {
        pictures: vec![
            ("one".into(), r"C:\v\dim.jpg".into()),
            ("two".into(), r"C:\v\dim.jpg".into()),
        ],
        fit: 4,
        slideshow: None,
        spotlight: false,
    };
    sys.state.insert(Target::Desktop, shown.clone());
    let found = from_010(dir, &sys).unwrap();
    let entry = found
        .iter()
        .find(|e| e.source == WALLPAPER)
        .expect("the background is recorded");
    assert_eq!(entry.target, Target::Desktop);
    assert_eq!(entry.after, shown);
    assert_eq!(
        entry.before,
        Value::Desktop {
            pictures: vec![
                ("one".into(), r"C:\w\own.jpg".into()),
                ("two".into(), r"C:\w\own.jpg".into()),
            ],
            fit: 4,
            slideshow: None,
            spotlight: false,
        }
    );
    // Windows showing its own again: nothing to undo.
    sys.state.insert(Target::Desktop, entry.before.clone());
    let found = from_010(dir, &sys).unwrap();
    assert!(!found.iter().any(|e| e.source == WALLPAPER));
}

#[test]
fn a_record_another_program_holds_is_not_taken_for_none() {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::write(dir.join(TWEAKS), "{}").unwrap();
    let mut held = std::fs::OpenOptions::new();
    let held = held
        .read(true)
        .share_mode(0)
        .open(dir.join(TWEAKS))
        .unwrap();
    assert!(from_010(dir, &Memory::default()).is_err());
    assert!(Ledger::open(dir, &Memory::default()).is_err());
    drop(held);
    assert_eq!(from_010(dir, &Memory::default()), Ok(Vec::new()));
}
