//! Giving apps their looks on a real Windows 11, with its Explorer and
//! taskbar (`07` P1.7): run in the lab VM only, one step at a time
//! (`VANTA_STEP`), by a script that opens the apps between the steps and
//! takes pictures of the screen. Each step prints where every shortcut it
//! touched takes its icon from.
//!
//! Steps: `map-red`, `map-blue` (the test shortcut "P17 Map" on the
//! desktop, to Character Map, and the VANTA bar's kept copy of it),
//! `bin` (the Recycle Bin), `settings` (Windows' Settings app, packaged:
//! a desktop shortcut is made), `restore` (all three back).
#![cfg(windows)]

use std::path::Path;

use vanta::app_apply::{self, Dirs};
use vanta::app_list::{self, App, Folders, Kind, Seen};
use vanta::icon_art::{ico, Canvas};
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{System, Target};

/// Windows' Settings app, which every Windows 11 has.
const SETTINGS: &str = r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

/// An `.ico` of a plate in `rgb` with a white dot, at the sizes Windows
/// asks for.
fn look(rgb: [u8; 3]) -> Vec<u8> {
    let sizes: Vec<Canvas> = [256u32, 64, 48, 40, 32, 24, 20, 16]
        .iter()
        .map(|&side| {
            let mut px = Vec::with_capacity((side * side * 4) as usize);
            let c = side as f32 / 2.0;
            for y in 0..side {
                for x in 0..side {
                    let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
                    if d < side as f32 / 4.0 {
                        px.extend_from_slice(&[255, 255, 255, 255]);
                    } else {
                        px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                    }
                }
            }
            Canvas::from_rgba8(side, side, &px).unwrap()
        })
        .collect();
    ico::ico(&sizes)
}

fn settings() -> App {
    App {
        id: SETTINGS.to_owned(),
        name: "Settings".to_owned(),
        kind: Kind::Packaged,
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: None,
        fixed: None,
    }
}

fn report(app: &App) {
    println!("{} ({}):", app.name, app.id);
    for s in &app.shortcuts {
        let v = Windows.read(&Target::ShortcutIcon {
            path: s.path.clone(),
        });
        println!("  {} -> {v:?}", s.path.display());
    }
}

#[test]
#[ignore = "changes the signed-in user's desktop: the lab VM only"]
fn vm_step() {
    assert_eq!(
        std::env::var("VANTA_VM").as_deref(),
        Ok("1"),
        "the lab VM only"
    );
    let step = std::env::var("VANTA_STEP").expect("VANTA_STEP");
    let dirs = Dirs::this_pc().unwrap();
    let mut folders = Folders::this_pc();
    folders.steam = None;
    folders.epic = None;
    let apps = app_list::scan(&folders);
    let by = |f: &dyn Fn(&App) -> bool| apps.iter().find(|a| f(a)).cloned();
    let map = by(&|a| a.name == "P17 Map").expect("the test shortcut P17 Map");
    let bin = by(&|a| a.id == format!("desktop:{}", app_list::RECYCLE_BIN)).expect("the bin");
    let mut sys = Windows;
    let apply = |sys: &mut Windows, app: &App, name: &str, rgb| {
        let applied = app_apply::apply(sys, &dirs, &folders, app, name, &look(rgb));
        println!("{step}: {} {name} -> {applied:?}", app.name);
        applied.unwrap();
    };
    match step.as_str() {
        "map-red" => apply(&mut sys, &map, "red", [200, 30, 60]),
        "map-blue" => apply(&mut sys, &map, "blue", [30, 60, 200]),
        "bin" => apply(&mut sys, &bin, "green", [20, 150, 70]),
        "settings" => apply(&mut sys, &settings(), "orange", [240, 140, 20]),
        "restore" => {
            for app in [&map, &bin] {
                let r = app_apply::restore(&mut sys, &dirs, &folders, app);
                println!("restore {}: {r:?}", app.name);
                r.unwrap();
            }
            let mut s = settings();
            if let Some(made) = apps.iter().find(|a| a.id.eq_ignore_ascii_case(SETTINGS)) {
                s = made.clone();
            }
            let r = app_apply::restore(&mut sys, &dirs, &folders, &s);
            println!("restore Settings: {r:?}");
            r.unwrap();
        }
        other => panic!("no step {other}"),
    }
    let again = app_list::scan(&folders);
    for a in again
        .iter()
        .filter(|a| a.name == "P17 Map" || a.id.eq_ignore_ascii_case(SETTINGS))
    {
        report(a);
    }
    let made: Vec<String> = std::fs::read_dir(&dirs.icons)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| app_apply::is_made(p))
                .map(|p| p.display().to_string())
                .collect()
        })
        .unwrap_or_default();
    println!("made icons: {made:?}");
    for path in ["", "empty", "full"] {
        let t = Target::Registry {
            hive: vanta_core::ledger::Hive::User,
            key: format!(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{}\DefaultIcon",
                app_list::RECYCLE_BIN
            ),
            name: path.to_owned(),
        };
        println!("bin {path:?}: {}", text(Windows.read(&t)));
    }
    assert!(Path::new(&dirs.icons).exists() || step == "restore");
}

/// A registry text value as text.
fn text(v: Result<vanta_core::ledger::Value, String>) -> String {
    match v {
        Ok(vanta_core::ledger::Value::Registry { bytes, .. }) => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }
        other => format!("{other:?}"),
    }
}
