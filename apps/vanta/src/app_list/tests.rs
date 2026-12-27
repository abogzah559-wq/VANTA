use std::path::{Path, PathBuf};

use super::*;

/// A clear folder of its own under the temporary folder.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-app-list-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A shortcut at `at` opening `target`.
// `allow(unsafe_code)`: written with COM calls.
#[cfg(windows)]
#[allow(unsafe_code)]
fn link(at: &Path, target: &str) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    let _com = crate::desktop_icons::Com::new();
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

/// An internet shortcut at `at` opening `url`.
fn url(at: &Path, url: &str) {
    std::fs::write(
        at,
        format!("[InternetShortcut]\r\nURL={url}\r\nIconIndex=0\r\n"),
    )
    .unwrap();
}

fn system(program: &str) -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    format!(r"{windows}\System32\{program}")
}

#[test]
fn a_game_is_read_from_its_address() {
    assert_eq!(
        game_of("steam://rungameid/570"),
        Some((Launcher::Steam, "570".to_owned()))
    );
    assert_eq!(
        game_of("steam://run/730"),
        Some((Launcher::Steam, "730".to_owned()))
    );
    // Steam's shortcuts to programs that are not its games.
    assert_eq!(game_of("steam://rungameid/12345678901234567890"), None);
    assert_eq!(
        game_of("com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true"),
        Some((Launcher::Epic, "Fortnite".to_owned()))
    );
    assert_eq!(game_of("https://example.com"), None);
}

#[test]
fn the_recycle_bin_shows_unless_hidden_and_the_others_when_shown() {
    let bin = "{645FF040-5081-101B-9F08-00AA002F954E}";
    let pc = DESKTOP_ICONS[0];
    assert!(desktop_icon_shown(None, bin));
    assert!(!desktop_icon_shown(Some(1), bin));
    assert!(!desktop_icon_shown(None, pc));
    assert!(desktop_icon_shown(Some(0), pc));
}

#[test]
fn epics_games_are_read_from_its_manifests() {
    let dir = folder("epic");
    std::fs::write(
        dir.join("A1.item"),
        r#"{"AppName": "Sugar", "DisplayName": "Sugar Rush", "InstallLocation": "D:\\Games\\Sugar", "LaunchExecutable": "bin/Sugar.exe"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("broken.item"), "{nope").unwrap();
    std::fs::write(dir.join("other.txt"), "{}").unwrap();
    let games = epic_games(&dir);
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].0, "Sugar");
    assert_eq!(games[0].1, "Sugar Rush");
    assert_eq!(
        games[0].2.as_deref(),
        Some(Path::new(r"D:\Games\Sugar\bin/Sugar.exe"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn each_app_shows_once_with_every_shortcut_and_where_it_lies() {
    let root = folder("scan");
    let (desk, public, pins, start, common) = (
        root.join("desk"),
        root.join("public"),
        root.join("pins"),
        root.join("start"),
        root.join("common"),
    );
    for d in [&desk, &public, &pins, &start, &common] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::create_dir_all(start.join("Tools")).unwrap();
    // Character Map on the desktop, pinned, and in a Start menu folder.
    link(&desk.join("Map.lnk"), &system("charmap.exe"));
    link(&pins.join("Character Map.lnk"), &system("charmap.exe"));
    link(
        &start.join("Tools").join("Character Map.lnk"),
        &system("charmap.exe"),
    );
    link(
        &start.join("Tools").join("Uninstall Tools.lnk"),
        &system("charmap.exe"),
    );
    // Everyone's Notepad, a loose program, a game, a web address.
    link(&common.join("Notepad.lnk"), &system("notepad.exe"));
    std::fs::copy(system("where.exe"), desk.join("Loose.exe")).unwrap();
    url(&public.join("Dota 2.url"), "steam://rungameid/570");
    url(&desk.join("News.url"), "https://example.com/");
    // What Windows hides.
    std::fs::write(desk.join("desktop.ini"), "").unwrap();
    // Steam's libraries: the game, and a redistributable that is not one.
    let steam = root.join("steam");
    let apps = steam.join("steamapps");
    std::fs::create_dir_all(apps.join("common").join("dota 2 beta").join("game")).unwrap();
    std::fs::copy(
        system("where.exe"),
        apps.join("common")
            .join("dota 2 beta")
            .join("game")
            .join("dota2.exe"),
    )
    .unwrap();
    std::fs::write(
        apps.join("appmanifest_570.acf"),
        "\"AppState\"\n{\n\t\"appid\"\t\t\"570\"\n\t\"name\"\t\t\"Dota 2\"\n\t\"installdir\"\t\t\"dota 2 beta\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        apps.join("appmanifest_228980.acf"),
        "\"AppState\"\n{\n\t\"name\"\t\t\"Steamworks Common Redistributables\"\n\t\"installdir\"\t\t\"Steamworks Shared\"\n}\n",
    )
    .unwrap();

    let found = scan(&Folders {
        desktops: vec![(desk.clone(), false), (public.clone(), true)],
        taskbar: Some(pins.clone()),
        starts: vec![(start.clone(), false), (common.clone(), true)],
        steam: Some(steam.clone()),
        ..Folders::default()
    });
    let names: Vec<&str> = found.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["Dota 2", "Loose", "Map", "News", "Notepad"],
        "{found:#?}"
    );

    let map = &found[2];
    assert_eq!(map.id, system("charmap.exe").to_lowercase());
    assert_eq!(map.kind, Kind::Program);
    assert_eq!(
        map.seen,
        Seen {
            desktop: true,
            taskbar: true,
            start: true
        }
    );
    assert_eq!(map.shortcuts.len(), 3);
    assert!(map.fixed.is_none());

    let notepad = &found[4];
    assert!(notepad.shortcuts[0].shared);
    assert_eq!(
        notepad.seen,
        Seen {
            start: true,
            ..Seen::default()
        }
    );

    let loose = &found[1];
    assert_eq!(loose.fixed, Some(Fixed::ProgramFile));

    let dota = &found[0];
    assert_eq!(dota.id, "steam:570");
    assert_eq!(dota.kind, Kind::Game(Launcher::Steam));
    assert!(dota.seen.desktop);
    assert!(
        dota.program
            .as_deref()
            .is_some_and(|p| p.ends_with("dota2.exe")),
        "{dota:?}"
    );

    assert_eq!(found[3].kind, Kind::Link);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(windows)]
#[test]
fn a_game_without_a_shortcut_is_listed_by_its_launcher() {
    let root = folder("games");
    let apps = root.join("steamapps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        apps.join("appmanifest_10.acf"),
        "\"AppState\"\n{\n\t\"name\"\t\t\"Counter-Strike\"\n\t\"installdir\"\t\t\"Half-Life\"\n}\n",
    )
    .unwrap();
    let found = scan(&Folders {
        steam: Some(root.clone()),
        ..Folders::default()
    });
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Counter-Strike");
    assert_eq!(found[0].seen, Seen::default());
    assert!(found[0].shortcuts.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// This PC, read only: every shortcut, internet shortcut and program on
/// the desktops (the user's and everyone's) is in the list, and so is
/// each desktop icon that shows. Prints how many each place has, no names.
#[cfg(windows)]
#[test]
#[ignore = "reads this PC's own folders"]
fn nothing_on_this_pcs_desktop_is_missing() {
    let folders = Folders::this_pc();
    let found = scan(&folders);
    let listed: Vec<&Path> = found
        .iter()
        .flat_map(|a| a.shortcuts.iter().map(|s| s.path.as_path()))
        .collect();
    let mut missing = 0;
    let mut on_desktop = 0;
    for (dir, _) in &folders.desktops {
        let mut files = Vec::new();
        files_in(dir, false, true, &mut files);
        for f in files {
            on_desktop += 1;
            if !listed.contains(&f.as_path()) {
                missing += 1;
                eprintln!("missing: one {} file", extension(&f));
            }
        }
    }
    let count = |f: fn(&App) -> bool| found.iter().filter(|a| f(a)).count();
    eprintln!(
        "desktop files {on_desktop}; apps {}: desktop {}, taskbar {}, start {}, games {}, desktop icons {}, fixed {}",
        found.len(),
        count(|a| a.seen.desktop),
        count(|a| a.seen.taskbar),
        count(|a| a.seen.start),
        count(|a| matches!(a.kind, Kind::Game(_))),
        count(|a| a.kind == Kind::Desktop),
        count(|a| a.fixed.is_some()),
    );
    assert_eq!(missing, 0);
}
