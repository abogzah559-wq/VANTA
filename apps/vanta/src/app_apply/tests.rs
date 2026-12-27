use std::path::{Path, PathBuf};

use super::*;
use crate::app_list::{scan, Launcher, Place, Seen, Shortcut};
use vanta_core::ledger::windows::Windows;

/// A clear folder of its own under the temporary folder.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-app-apply-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A shortcut at `at` opening `target`.
// `allow(unsafe_code)`: written with COM calls.
#[allow(unsafe_code)]
pub(crate) fn link(at: &Path, target: &str) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let _com = Com::new();
    // SAFETY: COM objects owned here; the strings outlive each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(at.as_os_str()), true)
            .unwrap();
    }
}

pub(crate) fn system(program: &str) -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    format!(r"{windows}\System32\{program}")
}

/// A test PC in a temporary folder: a desktop, the taskbar's pins, a
/// Start menu, the VANTA bar's kept pins, the ledger and the icons.
pub(crate) struct Pc {
    root: PathBuf,
    pub(crate) dirs: Dirs,
    pub(crate) folders: Folders,
}

impl Pc {
    pub(crate) fn new(name: &str) -> Pc {
        let root = folder(name);
        let sub = |n: &str| {
            let d = root.join(n);
            std::fs::create_dir_all(&d).unwrap();
            d
        };
        let dirs = Dirs {
            data: sub("data"),
            icons: sub("icons"),
            kept: sub("kept"),
            desktop: sub("desktop"),
        };
        let folders = Folders {
            desktops: vec![(dirs.desktop.clone(), false)],
            taskbar: Some(sub("pins")),
            starts: vec![(sub("start"), false)],
            ..Folders::default()
        };
        Pc {
            root,
            dirs,
            folders,
        }
    }

    pub(crate) fn app(&self, name: &str) -> App {
        scan(&self.folders)
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("{name} is not listed"))
    }

    /// Every shortcut in the test PC with where its icon comes from.
    pub(crate) fn icons(&self) -> Vec<(PathBuf, Value)> {
        let _com = Com::new();
        shortcuts_in(&self.folders, &self.dirs)
            .into_iter()
            .map(|p| {
                let v = Windows
                    .read(&Target::ShortcutIcon { path: p.clone() })
                    .unwrap();
                (p, v)
            })
            .collect()
    }

    /// No shortcut points at an icon file that is not there: what Windows
    /// draws as a blank page.
    pub(crate) fn none_points_nowhere(&self) {
        for (path, value) in self.icons() {
            if let Value::Icon { path: icon, .. } = &value {
                assert!(
                    Path::new(icon).is_file(),
                    "{} points at {icon}, which is gone",
                    path.display()
                );
            }
        }
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// An `.ico`'s bytes: a picture of `side` pixels, all one colour.
pub(crate) fn ico(colour: [u8; 4]) -> Vec<u8> {
    let c = crate::icon_art::Canvas::from_rgba8(16, 16, &colour.repeat(16 * 16)).unwrap();
    crate::icon_art::ico::ico(&[c])
}

#[test]
fn an_apps_icon_has_one_file_per_look() {
    let icons = Path::new(r"C:\icons");
    let app = App {
        id: r"c:\windows\system32\notepad.exe".to_owned(),
        name: "Notepad".to_owned(),
        kind: Kind::Program,
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: None,
        fixed: None,
    };
    let a = icon_file(icons, &app, "glass red");
    assert_eq!(a, icon_file(icons, &app, "glass red"));
    assert_ne!(a, icon_file(icons, &app, "glass blue"));
    let mut other = app.clone();
    other.id = r"c:\windows\system32\charmap.exe".to_owned();
    assert_ne!(a, icon_file(icons, &other, "glass red"));
    assert!(is_made(&a));
    // 0.1.0's files are never taken for ours.
    assert!(!is_made(Path::new(
        r"C:\icons\0123456789abcdef-1797757033858.ico"
    )));
    assert!(!is_made(Path::new(r"C:\icons\blank.ico")));
}

#[test]
fn a_new_shortcut_takes_a_name_nothing_has() {
    let pc = Pc::new("names");
    let d = &pc.dirs.desktop;
    assert_eq!(
        free_name(d, "Calc: Pro?", false).unwrap(),
        d.join("Calc Pro.lnk")
    );
    std::fs::write(d.join("Game.url"), "").unwrap();
    assert_eq!(free_name(d, "Game", true).unwrap(), d.join("Game (2).url"));
}

#[test]
fn a_desktop_icons_picture_is_its_users_default_icon() {
    let pc = Pc::new("desktop-icons");
    let bin = App {
        id: format!("desktop:{RECYCLE_BIN}"),
        name: "Recycle Bin".to_owned(),
        kind: Kind::Desktop,
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: None,
        fixed: None,
    };
    let ico = Path::new(r"C:\icons\0123456789abcdef.ico");
    let changes = changes(&bin, ico, &pc.dirs, None, true).unwrap().own;
    let names: Vec<&str> = changes
        .iter()
        .map(|c| match &c.target {
            Target::Registry { hive, key, name } => {
                assert_eq!(*hive, Hive::User);
                assert_eq!(key, &format!(r"{CLSID_ICONS}\{RECYCLE_BIN}\DefaultIcon"));
                name.as_str()
            }
            t => panic!("{t}"),
        })
        .collect();
    assert_eq!(names, ["", "empty", "full"]);
    assert_eq!(
        changes[0].value,
        Value::sz(r"C:\icons\0123456789abcdef.ico,0")
    );
    assert_eq!(
        icon_in(&changes[0].value).as_deref(),
        Some(r"c:\icons\0123456789abcdef.ico")
    );
    let mut pc_icon = bin.clone();
    pc_icon.id = "desktop:{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_owned();
    assert_eq!(changes_len(&pc_icon, &pc.dirs), 1);
}

fn changes_len(app: &App, dirs: &Dirs) -> usize {
    changes(
        app,
        Path::new(r"C:\i\0123456789abcdef.ico"),
        dirs,
        None,
        true,
    )
    .unwrap()
    .own
    .len()
}

#[test]
fn a_program_file_cannot_take_a_look() {
    let pc = Pc::new("program-file");
    std::fs::copy(system("where.exe"), pc.dirs.desktop.join("Finder.exe")).unwrap();
    let app = pc.app("Finder");
    assert!(changes(&app, Path::new(r"C:\i\a.ico"), &pc.dirs, None, true).is_err());
}

/// The white document (`07` P1.7): 0.1.0 wrote a new icon file at each
/// change and deleted the one before at once, while shortcuts it did not
/// rewrite (the VANTA bar's kept pins, other copies) still pointed at it:
/// Windows then drew them, and the taskbar button of the app they opened,
/// as a blank page. Here every shortcut of the app takes each look, the
/// old look's file goes only once nothing points at it, and restoring
/// puts every shortcut back.
#[test]
fn no_shortcut_ever_points_at_a_deleted_icon() {
    let pc = Pc::new("white");
    let notepad = system("notepad.exe");
    link(&pc.dirs.desktop.join("Notepad.lnk"), &notepad);
    link(
        &pc.folders.taskbar.as_ref().unwrap().join("Notepad.lnk"),
        &notepad,
    );
    link(&pc.folders.starts[0].0.join("Notepad.lnk"), &notepad);
    link(&pc.dirs.kept.join("Notepad.lnk"), &notepad);
    let app = pc.app("Notepad");
    assert_eq!(app.shortcuts.len(), 3);
    let mut sys = Windows;
    let before = pc.icons();

    let red = apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &app,
        "red",
        &ico([200, 30, 60, 255]),
    )
    .unwrap()
    .icon;
    assert!(red.is_file());
    for (path, value) in pc.icons() {
        assert_eq!(
            value,
            Value::Icon {
                path: red.to_string_lossy().into_owned(),
                index: 0
            },
            "{}",
            path.display()
        );
    }
    pc.none_points_nowhere();

    // Another app's shortcut that the user pointed at the red look's file
    // (Explorer's Change Icon): VANTA does not rewrite it, so the file
    // stays while it points there.
    let other = pc.folders.starts[0].0.join("Character Map.lnk");
    link(&other, &system("charmap.exe"));
    let red_value = Value::Icon {
        path: red.to_string_lossy().into_owned(),
        index: 0,
    };
    let _com = Com::new();
    let ok = Windows.write(&[Change {
        target: Target::ShortcutIcon {
            path: other.clone(),
        },
        value: red_value.clone(),
    }]);
    assert_eq!(ok, [None]);
    let blue = apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &app,
        "blue",
        &ico([30, 60, 200, 255]),
    )
    .unwrap()
    .icon;
    assert_ne!(red, blue);
    for (path, value) in pc.icons() {
        let want = if path == other { &red } else { &blue };
        assert_eq!(
            value,
            Value::Icon {
                path: want.to_string_lossy().into_owned(),
                index: 0
            },
            "{}",
            path.display()
        );
    }
    assert!(red.is_file(), "a shortcut still points at the red look");
    pc.none_points_nowhere();

    // Once nothing points at the red look, its file goes.
    std::fs::remove_file(&other).unwrap();
    let app = pc.app("Notepad");
    restore(&mut sys, &pc.dirs, &pc.folders, &app).unwrap();
    assert_eq!(pc.icons(), before);
    assert!(!red.exists());
    assert!(!blue.exists());
    pc.none_points_nowhere();
}

#[test]
fn an_apps_shortcut_made_for_it_goes_when_it_is_restored() {
    let pc = Pc::new("made");
    let game = App {
        id: "steam:480".to_owned(),
        name: "Spacewar".to_owned(),
        kind: Kind::Game(Launcher::Steam),
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: Some("steam://rungameid/480".to_owned()),
        fixed: None,
    };
    let mut sys = Windows;
    let one = apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &game,
        "one",
        &ico([10, 120, 90, 255]),
    )
    .unwrap()
    .icon;
    let url = pc.dirs.desktop.join("Spacewar.url");
    let text = std::fs::read_to_string(&url).unwrap();
    assert!(text.contains("URL=steam://rungameid/480"), "{text}");
    assert_eq!(
        Windows
            .read(&Target::ShortcutIcon { path: url.clone() })
            .unwrap(),
        Value::Icon {
            path: one.to_string_lossy().into_owned(),
            index: 0
        }
    );
    // Now listed with its shortcut, as the next look finds it: the same
    // shortcut takes the next look, no second one is made.
    let mut listed = game.clone();
    listed.shortcuts.push(Shortcut {
        path: url.clone(),
        place: Place::Desktop,
        shared: false,
    });
    let two = apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &listed,
        "two",
        &ico([90, 10, 120, 255]),
    )
    .unwrap()
    .icon;
    assert!(!pc.dirs.desktop.join("Spacewar (2).url").exists());
    assert_eq!(
        Windows
            .read(&Target::ShortcutIcon { path: url.clone() })
            .unwrap(),
        Value::Icon {
            path: two.to_string_lossy().into_owned(),
            index: 0
        }
    );
    // The first look's file waits while Explorer may still draw the
    // shortcut from what it said before.
    assert!(one.exists());
    settle_now(&pc.dirs);
    assert!(!one.exists());
    restore(&mut sys, &pc.dirs, &pc.folders, &listed).unwrap();
    assert!(!url.exists());
    assert!(!two.exists());
}

/// Windows' shell draws an internet shortcut from what it said when it
/// first read it for up to a minute (measured in the lab VM), and Explorer
/// reads it again only when the file changes: so the icon it pointed at
/// before stays until then (never a blank page), and after that minute the
/// file is changed again (only its time) for Explorer to read it.
#[test]
fn an_internet_shortcuts_old_icon_stays_until_it_is_read_again() {
    let pc = Pc::new("url");
    let url = pc.dirs.desktop.join("Forum.url");
    let text = "[InternetShortcut]\r\nURL=https://example.com/\r\n";
    std::fs::write(&url, text).unwrap();
    let app = pc.app("Forum");
    let mut sys = Windows;
    let mut look = |name: &str, colour: [u8; 4]| {
        apply(&mut sys, &pc.dirs, &pc.folders, &app, name, &ico(colour))
            .unwrap()
            .icon
    };
    let red = look("red", [200, 30, 60, 255]);
    let blue = look("blue", [30, 60, 200, 255]);
    assert_ne!(red, blue);
    assert!(red.is_file(), "Explorer may still draw the red look");
    let changed = std::fs::metadata(&url).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    settle_now(&pc.dirs);
    assert!(std::fs::metadata(&url).unwrap().modified().unwrap() > changed);
    assert!(!red.exists());
    assert!(blue.is_file());
    pc.none_points_nowhere();

    restore(&mut sys, &pc.dirs, &pc.folders, &app).unwrap();
    assert_eq!(std::fs::read_to_string(&url).unwrap(), text);
    assert!(blue.is_file(), "Explorer may still draw the blue look");
    settle_now(&pc.dirs);
    assert!(!blue.exists());
}

/// Windows' Settings app, which every Windows 11 has.
const SETTINGS: &str = r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";

#[test]
fn a_packaged_app_gets_a_desktop_shortcut_with_its_look() {
    let pc = Pc::new("packaged");
    let app = App {
        id: SETTINGS.to_owned(),
        name: "Settings".to_owned(),
        kind: Kind::Packaged,
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: None,
        fixed: None,
    };
    let mut sys = Windows;
    let icon = apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &app,
        "look",
        &ico([240, 160, 20, 255]),
    )
    .unwrap()
    .icon;
    let lnk = pc.dirs.desktop.join("Settings.lnk");
    let _com = Com::new();
    assert_eq!(
        vanta_shell::pins::link_app(&lnk).map(|id| id.to_lowercase()),
        Some(SETTINGS.to_lowercase())
    );
    assert_eq!(
        Windows
            .read(&Target::ShortcutIcon { path: lnk.clone() })
            .unwrap(),
        Value::Icon {
            path: icon.to_string_lossy().into_owned(),
            index: 0
        }
    );
    // Nothing of the shortcut's making is left in VANTA's folder.
    let left: Vec<PathBuf> = std::fs::read_dir(&pc.dirs.icons)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(left, std::slice::from_ref(&icon));
    restore(&mut sys, &pc.dirs, &pc.folders, &app).unwrap();
    assert!(!lnk.exists());
    assert!(!icon.exists());
}

/// Windows, refusing the shortcuts in `everyone` as a declined
/// administrator prompt does.
pub(crate) struct NoRights {
    pub(crate) everyone: PathBuf,
}

impl System for NoRights {
    fn read(&self, target: &Target) -> Result<Value, String> {
        Windows.read(target)
    }

    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
        changes
            .iter()
            .map(|c| match &c.target {
                Target::ShortcutIcon { path } if path.starts_with(&self.everyone) => {
                    Some("the administrator prompt was declined".to_owned())
                }
                _ => Windows.write(std::slice::from_ref(c)).pop().flatten(),
            })
            .collect()
    }
}

#[test]
fn the_users_own_shortcuts_take_the_look_when_the_shared_ones_cannot() {
    let pc = Pc::new("shared");
    let everyone = pc.root.join("everyone");
    std::fs::create_dir_all(&everyone).unwrap();
    let mut folders = pc.folders.clone();
    folders.starts.push((everyone.clone(), true));
    let charmap = system("charmap.exe");
    let mine = pc.dirs.desktop.join("Character Map.lnk");
    let theirs = everyone.join("Character Map.lnk");
    link(&mine, &charmap);
    link(&theirs, &charmap);
    let app = scan(&folders)
        .into_iter()
        .find(|a| a.name == "Character Map")
        .unwrap();
    assert_eq!(
        app.shortcuts.iter().map(|s| s.shared).collect::<Vec<_>>(),
        [false, true]
    );
    let mut sys = NoRights { everyone };
    let applied = apply(
        &mut sys,
        &pc.dirs,
        &folders,
        &app,
        "look",
        &ico([60, 160, 220, 255]),
    )
    .unwrap();
    assert!(applied.shared_kept.is_some());
    let read = |p: &Path| {
        Windows
            .read(&Target::ShortcutIcon { path: p.to_owned() })
            .unwrap()
    };
    let _com = Com::new();
    assert_eq!(
        read(&mine),
        Value::Icon {
            path: applied.icon.to_string_lossy().into_owned(),
            index: 0
        }
    );
    assert_eq!(read(&theirs), Value::Missing);
    restore(&mut sys, &pc.dirs, &folders, &app).unwrap();
    assert_eq!(read(&mine), Value::Missing);
    assert!(!applied.icon.exists());
}

#[test]
fn a_look_for_every_app_is_one_step_and_makes_no_shortcut() {
    let pc = Pc::new("all");
    link(&pc.dirs.desktop.join("Notepad.lnk"), &system("notepad.exe"));
    link(
        &pc.folders.starts[0].0.join("Character Map.lnk"),
        &system("charmap.exe"),
    );
    let game = App {
        id: "steam:480".to_owned(),
        name: "Spacewar".to_owned(),
        kind: Kind::Game(Launcher::Steam),
        seen: Seen::default(),
        shortcuts: Vec::new(),
        program: None,
        launch: Some("steam://rungameid/480".to_owned()),
        fixed: None,
    };
    let apps = [pc.app("Notepad"), pc.app("Character Map"), game];
    let before = pc.icons();
    let wears: Vec<Wear> = apps
        .iter()
        .map(|app| Wear {
            app,
            look: "dark".to_owned(),
            ico: ico([30, 30, 30, 255]),
        })
        .collect();
    let mut sys = Windows;
    let done = apply_all(&mut sys, &pc.dirs, &pc.folders, &wears, false);
    // The two with shortcuts took it; the game, with none, is left out
    // and no shortcut is made for it.
    let ids: Vec<&str> = done.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, [apps[0].id.as_str(), apps[1].id.as_str()]);
    assert!(done.iter().all(|(_, r)| r.is_ok()), "{done:?}");
    assert_eq!(std::fs::read_dir(&pc.dirs.desktop).unwrap().count(), 1);
    let book = Ledger::open(&pc.dirs.data, &Windows).unwrap();
    let at: HashSet<u64> = book.entries().iter().map(|e| e.at).collect();
    assert_eq!(at.len(), 1, "one step");
    for (path, value) in pc.icons() {
        assert!(
            matches!(&value, Value::Icon { path, .. } if is_made(Path::new(path))),
            "{} shows {value:?}",
            path.display()
        );
    }
    pc.none_points_nowhere();
    restore_all(&mut sys, &pc.dirs, &pc.folders, &HashSet::new()).unwrap();
    assert_eq!(pc.icons(), before);
    assert_eq!(std::fs::read_dir(&pc.dirs.icons).unwrap().count(), 0);
}
