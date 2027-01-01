use std::path::Path;

use super::*;
use crate::app_apply::tests::{ico, link, system, NoRights, Pc};
use crate::app_list::{scan, Fixed};
use crate::desktop_icons::Com;
use vanta_core::app_look::{Look, Tint};
use vanta_core::ledger::windows::Windows;

fn pixels(c: &Canvas) -> Vec<u8> {
    c.to_rgba8()
}

#[test]
fn an_apps_own_icon_is_read_as_it_was_before_its_look() {
    let _com = Com::new();
    let pc = Pc::new("own");
    link(
        &pc.dirs.desktop.join("Character Map.lnk"),
        &system("charmap.exe"),
    );
    let app = pc.app("Character Map");
    let own = own_icon(&app, &[], 32).expect("Windows shows it");
    let mut sys = Windows;
    crate::app_apply::apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &app,
        "red",
        &ico([220, 20, 20, 255]),
    )
    .unwrap();
    let now = own_icon(&app, &[], 32).unwrap();
    assert_ne!(pixels(&now), pixels(&own), "Windows shows the look now");
    // The shortcut named no icon: it showed its program's.
    let book = Ledger::open(&pc.dirs.data, &Windows).unwrap();
    let read = own_icon(&app, book.entries(), 32).unwrap();
    let program = vanta_shell::icons::load_icon_at(&system("charmap.exe"), 0, 32).unwrap();
    let program =
        Canvas::from_bgra8_premultiplied(program.width, program.height, &program.bgra).unwrap();
    assert_eq!(
        pixels(&read),
        pixels(&program),
        "read as it was before the look"
    );
    assert_ne!(pixels(&read), pixels(&now));
    crate::app_apply::restore(&mut sys, &pc.dirs, &pc.folders, &app).unwrap();
}

#[test]
fn every_app_takes_the_look_and_gives_it_back() {
    let pc = Pc::new("wear");
    link(&pc.dirs.desktop.join("Notepad.lnk"), &system("notepad.exe"));
    link(
        &pc.folders.starts[0].0.join("Character Map.lnk"),
        &system("charmap.exe"),
    );
    std::fs::copy(system("charmap.exe"), pc.dirs.desktop.join("charmap.exe")).unwrap();
    let apps = scan(&pc.folders);
    assert!(
        apps.iter().any(|a| a.fixed == Some(Fixed::ProgramFile)),
        "{apps:?}"
    );
    let before = pc.icons();
    let mut sys = Windows;
    let heard = std::cell::RefCell::new(Vec::new());
    let dark = AppLook {
        look: Look::Dark,
        tint: Tint::default(),
    };
    let done = wear(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &apps,
        dark,
        true,
        &|i, n| {
            heard.borrow_mut().push((i, n));
        },
    );
    assert_eq!(
        done,
        Done {
            changed: 2,
            skipped: 1,
            ..Done::default()
        },
        "the program file is left out, and counted"
    );
    assert_eq!(*heard.borrow(), [(1, 2), (2, 2)]);
    let made: Vec<_> = pc.icons().into_iter().map(|(_, v)| v).collect();
    assert!(
        made.iter().all(|v| matches!(v, Value::Icon { path, .. }
        if crate::app_apply::is_made(Path::new(path)))),
        "{made:?}"
    );
    pc.none_points_nowhere();
    // Another look is drawn from the apps' own icons, not from Dark's.
    let smoked = AppLook {
        look: Look::Smoked,
        ..dark
    };
    let book = Ledger::open(&pc.dirs.data, &Windows).unwrap();
    let notepad = apps.iter().find(|a| a.name == "Notepad").unwrap();
    let own = own_icon(notepad, book.entries(), 32).unwrap();
    let windows = vanta_shell::icons::load_icon_at(&system("notepad.exe"), 0, 32).unwrap();
    assert_eq!(own.width, windows.width);
    let done = wear(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &apps,
        smoked,
        true,
        &|_, _| {},
    );
    assert_eq!(done.changed, 2);
    assert_eq!(
        std::fs::read_dir(&pc.dirs.icons).unwrap().count(),
        2,
        "Dark's are gone"
    );
    // Original: every app's own icon back.
    let done = wear(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &apps,
        AppLook::default(),
        true,
        &|_, _| {},
    );
    assert_eq!(done, Done::default());
    assert_eq!(pc.icons(), before);
    assert_eq!(std::fs::read_dir(&pc.dirs.icons).unwrap().count(), 0);
}

#[test]
fn an_app_whose_shared_shortcut_stayed_is_not_said_to_show_the_look() {
    let pc = Pc::new("wear-shared");
    let everyone = pc.dirs.desktop.with_file_name("everyone");
    std::fs::create_dir_all(&everyone).unwrap();
    let mut folders = pc.folders.clone();
    folders.starts.push((everyone.clone(), true));
    link(&pc.dirs.desktop.join("Notepad.lnk"), &system("notepad.exe"));
    // One in the user's own places too, one for every user alone.
    let charmap = system("charmap.exe");
    link(&pc.dirs.desktop.join("Character Map.lnk"), &charmap);
    link(&everyone.join("Character Map.lnk"), &charmap);
    link(&everyone.join("Magnifier.lnk"), &system("magnify.exe"));
    let apps = scan(&folders);
    assert_eq!(apps.len(), 3, "{apps:?}");
    let dark = AppLook {
        look: Look::Dark,
        tint: Tint::default(),
    };
    let put_on = |sys: &mut dyn System| {
        let done = wear(sys, &pc.dirs, &folders, &apps, dark, true, &|_, _| {});
        assert_eq!((&done.failed, done.skipped), (&Vec::new(), 0));
        let mut kept: Vec<String> = done.shared_kept.into_iter().map(|(name, _)| name).collect();
        kept.sort();
        (done.changed, kept)
    };
    // The rights declined: only Notepad shows the look wherever it is.
    assert_eq!(
        put_on(&mut NoRights { everyone }),
        (1, vec!["Character Map".to_owned(), "Magnifier".to_owned()])
    );
    // Put on again with them: all three.
    assert_eq!(put_on(&mut Windows), (3, Vec::new()));
    crate::app_apply::restore_all(
        &mut Windows,
        &pc.dirs,
        &folders,
        &std::collections::HashSet::new(),
    )
    .unwrap();
}

#[test]
fn an_app_with_nowhere_to_show_a_look_is_left_out() {
    use crate::app_list::{App, Kind, Launcher, Seen};
    let pc = Pc::new("nowhere");
    link(&pc.dirs.desktop.join("Notepad.lnk"), &system("notepad.exe"));
    // A game with no shortcut and no icon to read: before, it was drawn
    // first and said to have failed.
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
    let apps = [pc.app("Notepad"), game];
    let heard = std::cell::RefCell::new(Vec::new());
    let dark = AppLook {
        look: Look::Dark,
        tint: Tint::default(),
    };
    let done = wear(
        &mut Windows,
        &pc.dirs,
        &pc.folders,
        &apps,
        dark,
        true,
        &|i, n| heard.borrow_mut().push((i, n)),
    );
    assert_eq!(
        done,
        Done {
            changed: 1,
            skipped: 1,
            ..Done::default()
        }
    );
    assert_eq!(*heard.borrow(), [(1, 1)]);
    let done = wear(
        &mut Windows,
        &pc.dirs,
        &pc.folders,
        &apps,
        AppLook::default(),
        true,
        &|_, _| {},
    );
    assert_eq!(done, Done::default());
}

#[test]
fn an_internet_shortcuts_own_icon_is_its_address_s() {
    // The shell reads an internet shortcut's icon: COM, as the page's thread.
    let _com = crate::desktop_icons::Com::new();
    let pc = Pc::new("address");
    let text = "[InternetShortcut]\r\nURL=https://example.com/\r\n";
    std::fs::write(pc.dirs.desktop.join("Weather.url"), text).unwrap();
    let apps = scan(&pc.folders);
    let dark = AppLook {
        look: Look::Dark,
        tint: Tint::default(),
    };
    let done = wear(
        &mut Windows,
        &pc.dirs,
        &pc.folders,
        &apps,
        dark,
        true,
        &|_, _| {},
    );
    assert_eq!(done.changed, 1, "{done:?}");
    // Once it shows a look, its own icon is still read: before, another
    // look found none (it named no icon of its own) and said it failed.
    let book = Ledger::open(&pc.dirs.data, &Windows).unwrap();
    let weather = apps.iter().find(|a| a.name == "Weather").unwrap();
    let own = own_icon(weather, book.entries(), 32).expect("its own icon is read");
    let fresh = pc.dirs.kept.join("Fresh.url");
    std::fs::create_dir_all(&pc.dirs.kept).unwrap();
    std::fs::write(&fresh, text).unwrap();
    let windows = vanta_shell::icons::load_icon(&fresh.to_string_lossy(), 32, false).unwrap();
    assert_eq!(
        pixels(&own),
        pixels(
            &Canvas::from_bgra8_premultiplied(windows.width, windows.height, &windows.bgra)
                .unwrap()
        )
    );
    std::fs::remove_file(&fresh).unwrap();
    let tinted = AppLook {
        look: Look::Tinted,
        ..dark
    };
    let done = wear(
        &mut Windows,
        &pc.dirs,
        &pc.folders,
        &apps,
        tinted,
        true,
        &|_, _| {},
    );
    assert_eq!(
        done,
        Done {
            changed: 1,
            ..Done::default()
        }
    );
    let done = wear(
        &mut Windows,
        &pc.dirs,
        &pc.folders,
        &apps,
        AppLook::default(),
        true,
        &|_, _| {},
    );
    assert_eq!(done, Done::default());
}

#[test]
fn an_icon_location_is_read_as_windows_writes_it() {
    assert_eq!(
        location(r"%SystemRoot%\System32\imageres.dll,-55"),
        (r"%SystemRoot%\System32\imageres.dll".to_owned(), -55)
    );
    assert_eq!(
        location(r#""C:\a b\c.exe",2"#),
        (r"C:\a b\c.exe".to_owned(), 2)
    );
    assert_eq!(location(r"C:\x.ico"), (r"C:\x.ico".to_owned(), 0));
    let root = std::env::var("SystemRoot").unwrap();
    assert_eq!(expand(r"%SystemRoot%\a"), format!(r"{root}\a"));
    assert_eq!(
        expand("100% %NOT_A_VANTA_NAME% x"),
        "100% %NOT_A_VANTA_NAME% x"
    );
}

#[test]
fn an_app_with_a_look_of_its_own_keeps_it() {
    use crate::app_choice::{Choice, Choices, Styled};
    let pc = Pc::new("its-own");
    link(&pc.dirs.desktop.join("Notepad.lnk"), &system("notepad.exe"));
    link(
        &pc.dirs.desktop.join("Character Map.lnk"),
        &system("charmap.exe"),
    );
    let apps = scan(&pc.folders);
    let map = pc.app("Character Map");
    // Character Map wears a style of its own.
    let mut sys = Windows;
    let styled = Styled::default();
    let own = own_icon(&map, &[], READ).unwrap();
    let glyph = crate::app_choice::glyph(&styled, Some(&own), None).unwrap();
    crate::app_apply::apply(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &map,
        &styled.key(),
        &crate::app_choice::ico(&glyph, &styled),
    )
    .unwrap();
    let mut choices = Choices::default();
    choices.0.insert(map.id.clone(), Choice::Styled(styled));
    choices.save(&pc.dirs.data).unwrap();
    let its = |icons: &[(std::path::PathBuf, Value)], name: &str| {
        icons
            .iter()
            .find(|(p, _)| p.file_stem().is_some_and(|s| s == name))
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    let before = its(&pc.icons(), "Character Map");
    // A look for every app: Notepad takes it, Character Map keeps its own.
    let dark = AppLook {
        look: Look::Dark,
        tint: Tint::default(),
    };
    let done = wear(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &apps,
        dark,
        true,
        &|_, _| {},
    );
    assert_eq!(done.changed, 1);
    let icons = pc.icons();
    assert_eq!(its(&icons, "Character Map"), before);
    assert_ne!(its(&icons, "Notepad"), Value::Missing);
    // Original: Notepad's own icon back, Character Map's style kept.
    let done = wear(
        &mut sys,
        &pc.dirs,
        &pc.folders,
        &apps,
        AppLook::default(),
        true,
        &|_, _| {},
    );
    assert_eq!(done, Done::default());
    let icons = pc.icons();
    assert_eq!(its(&icons, "Character Map"), before);
    assert_eq!(its(&icons, "Notepad"), Value::Missing);
    pc.none_points_nowhere();
    crate::app_apply::restore(&mut sys, &pc.dirs, &pc.folders, &map).unwrap();
}
