//! P1's done-when (`07` P1): more than sixty test shortcuts, made by this
//! test in a folder of its own — programs on the desktop, in Start (also
//! in its folders) and on the taskbar, a program file itself, web
//! addresses, Steam games, packaged apps (a desktop shortcut is made for
//! them), one whose icon file is gone and one whose icon is a single
//! 16-pixel picture. Every app takes each look for every app, then a look
//! of its own, then everything is restored. At every step every shortcut
//! points at an icon file that is there, and Windows' shell draws none of
//! the changed ones as its blank page; at the end every shortcut takes its
//! icon from where it did before, the made ones are gone and no icon file
//! is left.
//!
//! On this laptop and on the PC the folder is a temporary one, never the
//! user's shortcuts. In the lab VM (`VANTA_VM=1`) the shortcuts are put on
//! the signed-in tester's desktop as well, where Explorer draws them; a
//! script there takes the pictures between steps (`VANTA_STEP`).
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use vanta::app_apply::{self, Dirs};
use vanta::app_list::{self, App, Folders};
use vanta::app_wear;
use vanta::icon_art::{ico, Canvas};
use vanta_core::app_look::{AppLook, Look};
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{System, Target};

/// Programs every Windows 11 has, by the names a person would give them.
const PROGRAMS: &[(&str, &str)] = &[
    ("Notepad", r"System32\notepad.exe"),
    ("Character Map", r"System32\charmap.exe"),
    ("Command Prompt", r"System32\cmd.exe"),
    ("Task Manager", r"System32\Taskmgr.exe"),
    ("Magnifier", r"System32\magnify.exe"),
    ("On-Screen Keyboard", r"System32\osk.exe"),
    ("Control Panel", r"System32\control.exe"),
    ("Console", r"System32\mmc.exe"),
    ("System Information", r"System32\msinfo32.exe"),
    ("DirectX Diagnostic Tool", r"System32\dxdiag.exe"),
    ("Registry Editor", r"regedit.exe"),
    ("Disk Clean-up", r"System32\cleanmgr.exe"),
    ("Defragment and Optimise Drives", r"System32\dfrgui.exe"),
    ("Event Viewer", r"System32\eventvwr.exe"),
    ("Performance Monitor", r"System32\perfmon.exe"),
    ("Resource Monitor", r"System32\resmon.exe"),
    ("System Configuration", r"System32\msconfig.exe"),
    ("Remote Desktop Connection", r"System32\mstsc.exe"),
    ("Narrator", r"System32\Narrator.exe"),
    ("Volume Mixer", r"System32\SndVol.exe"),
    ("ODBC Data Sources", r"System32\odbcad32.exe"),
    ("Colour Management", r"System32\colorcpl.exe"),
    ("ClearType Text Tuner", r"System32\cttune.exe"),
    (
        "Advanced System Settings",
        r"System32\SystemPropertiesAdvanced.exe",
    ),
    ("iSCSI Initiator", r"System32\iscsicpl.exe"),
    ("Windows Memory Diagnostic", r"System32\MdSched.exe"),
    ("Recovery Drive", r"System32\RecoveryDrive.exe"),
    ("Steps", r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    (
        "Windows PowerShell ISE",
        r"System32\WindowsPowerShell\v1.0\powershell_ise.exe",
    ),
    ("Component Services", r"System32\comexp.msc"),
    ("Computer Management", r"System32\compmgmt.msc"),
    ("Device Manager", r"System32\devmgmt.msc"),
    ("Disk Management", r"System32\diskmgmt.msc"),
    ("Services", r"System32\services.msc"),
    ("Task Scheduler", r"System32\taskschd.msc"),
    ("Windows Firewall", r"System32\WF.msc"),
    ("Certificates", r"System32\certmgr.msc"),
    ("Print Management", r"System32\printmanagement.msc"),
    ("Explorer", r"explorer.exe"),
    ("Write", r"write.exe"),
];

/// Web addresses as a desktop keeps them.
const WEB: &[&str] = &[
    "Weather", "News", "Mail", "Maps", "Bank", "Shop", "Docs", "Forum",
];

/// Steam games by their app id.
const GAMES: &[(&str, u32)] = &[("Spacewar", 480), ("Half-Life", 70), ("Portal", 400)];

fn windows_dir() -> PathBuf {
    PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned()))
}

/// A shortcut at `at` opening `target`, its icon `icon` when given.
fn link(at: &Path, target: &Path, icon: Option<&Path>) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM on this thread; the objects are owned here and the
    // strings outlive each call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
        if let Some(icon) = icon {
            link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)
                .unwrap();
        }
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(at.as_os_str()), true)
            .unwrap();
    }
}

/// An `.ico` of one 16-pixel picture: a grey square.
fn tiny_ico() -> Vec<u8> {
    let px = [120u8, 120, 120, 255].repeat(16 * 16);
    ico::ico(&[Canvas::from_rgba8(16, 16, &px).unwrap()])
}

/// An `.ico` of a plate in `rgb` with a white dot, at the sizes Windows
/// asks for: a look of an app's own.
fn own_look(rgb: [u8; 3]) -> Vec<u8> {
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

/// The shortcuts' folders and where the looks are written.
struct Place {
    root: PathBuf,
    folders: Folders,
    dirs: Dirs,
    /// The shortcuts and program files this test made.
    made: Vec<PathBuf>,
}

impl Place {
    /// More than sixty test shortcuts under `root`, the desktop's in `desk`
    /// (`root\desk`, or in the VM the tester's own desktop).
    fn new(root: PathBuf, desk: PathBuf, dirs: Option<Dirs>) -> Place {
        let _ = std::fs::remove_dir_all(&root);
        let (start, pins, steam) = (root.join("start"), root.join("pins"), root.join("steam"));
        let tools = start.join("Windows Tools");
        for d in [&root, &desk, &start, &tools, &pins] {
            std::fs::create_dir_all(d).unwrap();
        }
        let dirs = dirs.unwrap_or_else(|| Dirs {
            data: root.join("data"),
            icons: root.join("icons"),
            kept: root.join("kept"),
            desktop: desk.clone(),
        });
        for d in [&dirs.data, &dirs.icons, &dirs.kept] {
            std::fs::create_dir_all(d).unwrap();
        }
        let mut made = Vec::new();
        let mut put = |at: PathBuf, target: &Path, icon: Option<&Path>| {
            link(&at, target, icon);
            made.push(at);
        };
        let programs: Vec<(&str, PathBuf)> = PROGRAMS
            .iter()
            .map(|&(name, file)| (name, windows_dir().join(file)))
            .filter(|(_, path)| path.exists())
            .collect();
        // A third on the desktop, the rest in Start (half in a folder of
        // it); the first five pinned to the taskbar as well.
        for (i, (name, path)) in programs.iter().enumerate() {
            let at = match i % 3 {
                0 => desk.join(format!("P1 {name}.lnk")),
                1 => start.join(format!("{name}.lnk")),
                _ => tools.join(format!("{name}.lnk")),
            };
            put(at, path, None);
            if i < 5 {
                put(pins.join(format!("{name}.lnk")), path, None);
            }
        }
        // A shortcut whose icon file is gone, and one whose icon is a
        // single 16-pixel picture.
        let notepad = windows_dir().join(r"System32\notepad.exe");
        put(
            desk.join("P1 Gone icon.lnk"),
            &windows_dir().join(r"System32\charmap.exe"),
            Some(&root.join("gone.ico")),
        );
        std::fs::write(root.join("tiny.ico"), tiny_ico()).unwrap();
        put(
            desk.join("P1 Tiny icon.lnk"),
            &notepad,
            Some(&root.join("tiny.ico")),
        );
        // A program file on the desktop itself.
        let finder = desk.join("P1 Finder.exe");
        std::fs::copy(windows_dir().join(r"System32\where.exe"), &finder).unwrap();
        made.push(finder);
        // Web addresses, and Steam games with their manifests.
        for name in WEB {
            let at = desk.join(format!("P1 {name}.url"));
            std::fs::write(
                &at,
                format!(
                    "[InternetShortcut]\r\nURL=https://example.com/{}\r\n",
                    name.to_lowercase()
                ),
            )
            .unwrap();
            made.push(at);
        }
        let apps = steam.join("steamapps");
        for (name, id) in GAMES {
            std::fs::create_dir_all(apps.join("common").join(name)).unwrap();
            std::fs::write(
                apps.join(format!("appmanifest_{id}.acf")),
                format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{name}\"\n}}\n"),
            )
            .unwrap();
            let at = desk.join(format!("P1 {name}.url"));
            std::fs::write(
                &at,
                format!("[InternetShortcut]\r\nURL=steam://rungameid/{id}\r\n"),
            )
            .unwrap();
            made.push(at);
        }
        let folders = Folders {
            desktops: vec![(desk, false)],
            taskbar: Some(pins),
            starts: vec![(start, false)],
            steam: Some(steam),
            packaged: true,
            ..Folders::default()
        };
        Place {
            root,
            folders,
            dirs,
            made,
        }
    }

    /// The apps whose icon can change: the test's, and five packaged apps
    /// (a desktop shortcut is made for each).
    fn apps(&self) -> Vec<App> {
        let all: Vec<App> = app_list::scan(&self.folders)
            .into_iter()
            .filter(|a| a.fixed.is_none())
            .collect();
        let (packaged, mine): (Vec<App>, Vec<App>) = all
            .into_iter()
            .partition(|a| a.kind == app_list::Kind::Packaged && a.shortcuts.is_empty());
        mine.into_iter()
            .chain(packaged.into_iter().take(5))
            .collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        for f in &self.made {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Where each of `apps`' shortcuts takes its icon from now.
fn icons_of(apps: &[App]) -> BTreeMap<PathBuf, String> {
    apps.iter()
        .flat_map(|a| &a.shortcuts)
        .map(|s| {
            let v = Windows.read(&Target::ShortcutIcon {
                path: s.path.clone(),
            });
            (s.path.clone(), format!("{v:?}"))
        })
        .collect()
}

/// The shortcut at `path` as Explorer draws it is Windows' blank page.
fn blank(path: &Path) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
    // SAFETY: a plain call; the item is owned here.
    let item: IShellItem =
        match unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None) } {
            Ok(item) => item,
            Err(_) => return false,
        };
    [32u32, 48]
        .iter()
        .filter_map(|&px| vanta_shell::icons::item_icon(&item, px))
        .any(|icon| vanta_shell::icons::is_blank_page(&icon))
}

/// After `step`: every changed shortcut of `apps` points at an icon file
/// that is there and is not drawn as the blank page; none drawn blank that
/// was not before.
fn check(step: &str, place: &Place, blank_before: &HashSet<PathBuf>) -> usize {
    let apps = place.apps();
    let mut changed = 0;
    for app in &apps {
        for s in &app.shortcuts {
            let icon = vanta_shell::icons::link_icon_location(&s.path);
            if let Some((file, _)) = &icon {
                if Path::new(file).starts_with(&place.dirs.icons) {
                    changed += 1;
                    assert!(
                        Path::new(file).exists(),
                        "{step}: {} points at a gone {file}",
                        s.path.display()
                    );
                }
            }
            if s.path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                assert!(
                    !blank(&s.path) || blank_before.contains(&s.path),
                    "{step}: {} is drawn as the blank page",
                    s.path.display()
                );
            }
        }
    }
    changed
}

/// Apps Windows has no icon for (a shortcut whose icon file is gone, Steam
/// games where Steam is not installed) take a look on Windows' generic
/// program icon, as the Apps page shows them, and give it back.
#[test]
fn apps_without_an_icon_take_a_look_and_give_it_back() {
    let root = std::env::temp_dir().join(format!("vanta-p1-none-{}", std::process::id()));
    let place = Place::new(root.clone(), root.join("desk"), None);
    let apps: Vec<App> = place
        .apps()
        .into_iter()
        .filter(|a| a.name == "P1 Gone icon" || GAMES.iter().any(|g| a.name.contains(g.0)))
        .collect();
    assert_eq!(apps.len(), 1 + GAMES.len(), "{apps:?}");
    let before = icons_of(&apps);
    let mut sys = Windows;
    let dark = AppLook {
        look: Look::Dark,
        ..AppLook::default()
    };
    let done = app_wear::wear(
        &mut sys,
        &place.dirs,
        &place.folders,
        &apps,
        dark,
        false,
        &|_, _| {},
    );
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(done.changed, apps.len());
    for app in &apps {
        for s in &app.shortcuts {
            let (file, _) = vanta_shell::icons::link_icon_location(&s.path)
                .or_else(|| url_icon(&s.path))
                .unwrap_or_default();
            assert!(
                Path::new(&file).starts_with(&place.dirs.icons) && Path::new(&file).exists(),
                "{}: {file}",
                s.path.display()
            );
        }
    }
    let done = app_wear::wear(
        &mut sys,
        &place.dirs,
        &place.folders,
        &apps,
        AppLook::default(),
        false,
        &|_, _| {},
    );
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(icons_of(&apps), before);
}

/// The icon file an internet shortcut names.
fn url_icon(path: &Path) -> Option<(String, i32)> {
    let text = std::fs::read_to_string(path).ok()?;
    let file = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("IconFile="))?
        .to_owned();
    Some((file, 0))
}

/// Every look for every app, then a look of each app's own, then all of
/// it back, checked after each step (see the module). About nine minutes
/// in a debug build (each look draws every app's icon at eight sizes).
#[test]
#[ignore = "P1's done-when, about nine minutes: run by hand here, in the lab VM and in the PC batch"]
fn sixty_test_shortcuts_change_and_come_back() {
    let vm = std::env::var("VANTA_VM").as_deref() == Ok("1");
    let place = if vm {
        let dirs = Dirs::this_pc().unwrap();
        Place::new(
            PathBuf::from(r"C:\dev\p1-done"),
            dirs.desktop.clone(),
            Some(dirs),
        )
    } else {
        let root = std::env::temp_dir().join(format!("vanta-p1-done-{}", std::process::id()));
        Place::new(root.clone(), root.join("desk"), None)
    };
    let shots = std::env::var("VANTA_SHOTS").ok().filter(|_| vm);
    let started = std::time::Instant::now();
    let shot = |name: &str| {
        println!("{name}: {:.1} s", started.elapsed().as_secs_f32());
        if let Some(dir) = &shots {
            let _ = std::fs::create_dir_all(dir);
            // The shell draws an internet shortcut from what it said a
            // minute ago; VANTA has Explorer read it again after that.
            std::thread::sleep(app_apply::URL_KEPT + std::time::Duration::from_secs(4));
            screen_bmp(&Path::new(dir).join(format!("{name}.bmp")));
        }
    };
    let apps = place.apps();
    let packaged = apps.iter().filter(|a| a.shortcuts.is_empty()).count();
    assert!(
        place.made.len() + packaged >= 60,
        "{} shortcuts and {packaged} packaged apps",
        place.made.len()
    );
    let before = icons_of(&apps);
    let desk_before = files(&place.dirs.desktop);
    let blank_before: HashSet<PathBuf> = before.keys().filter(|p| blank(p)).cloned().collect();
    // The shortcut whose icon file is gone is drawn blank to begin with
    // (and a Steam game's where Steam is not installed), as Windows has it.
    assert!(
        blank_before.iter().any(|p| p.ends_with("P1 Gone icon.lnk")),
        "{blank_before:?}"
    );
    println!("blank to begin with: {blank_before:?}");
    shot("0-own");
    let mut sys = Windows;
    let looks = [
        Look::Dark,
        Look::Light,
        Look::Clear,
        Look::Smoked,
        Look::Tinted,
    ];
    for (i, look) in looks.into_iter().enumerate() {
        let done = app_wear::wear(
            &mut sys,
            &place.dirs,
            &place.folders,
            &apps,
            AppLook {
                look,
                ..AppLook::default()
            },
            false,
            &|_, _| {},
        );
        assert!(done.failed.is_empty(), "{look:?}: {:?}", done.failed);
        let step = format!("{}-{look:?}", i + 1);
        let changed = check(&step, &place, &blank_before);
        assert!(changed >= place.made.len() / 2, "{step}: {changed} changed");
        shot(&step);
    }
    // Original: every app's own icon back.
    let done = app_wear::wear(
        &mut sys,
        &place.dirs,
        &place.folders,
        &apps,
        AppLook::default(),
        false,
        &|_, _| {},
    );
    assert!(done.failed.is_empty(), "Original: {:?}", done.failed);
    assert_eq!(icons_of(&apps), before, "Original");
    shot("6-original");
    // A look of each app's own, then each restored.
    for (i, app) in apps.iter().enumerate() {
        let rgb = [
            (i * 37 % 200) as u8 + 30,
            (i * 71 % 200) as u8 + 30,
            (i * 13 % 200) as u8 + 30,
        ];
        app_apply::apply(
            &mut sys,
            &place.dirs,
            &place.folders,
            app,
            "own",
            &own_look(rgb),
        )
        .unwrap_or_else(|e| panic!("{}: {e}", app.name));
    }
    check("7-own", &place, &blank_before);
    shot("7-own");
    for app in &place.apps() {
        app_apply::restore(&mut sys, &place.dirs, &place.folders, app)
            .unwrap_or_else(|e| panic!("restore {}: {e}", app.name));
    }
    shot("8-restored");
    let after = place.apps();
    assert_eq!(icons_of(&after), before, "restored");
    assert_eq!(
        files(&place.dirs.desktop),
        desk_before,
        "a made shortcut is left"
    );
    app_apply::settle_now(&place.dirs);
    let left: Vec<PathBuf> = std::fs::read_dir(&place.dirs.icons)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| app_apply::is_made(p))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "icon files left: {left:?}");
}

/// The files in `dir`, by name.
fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// The whole screen as a BMP at `path` (the lab VM's).
fn screen_bmp(path: &Path) {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    let image = unsafe {
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let section =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, section.into());
        BitBlt(dc, 0, 0, width, height, Some(screen), 0, 0, SRCCOPY).unwrap();
        let bgra =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        common::Image {
            width,
            height,
            bgra,
        }
    };
    std::fs::write(path, image.bmp()).unwrap();
}
