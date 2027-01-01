//! The Island page (`07` P9), in the app itself: a data folder of the
//! test's own, the settings window off the screen, the overlay and the
//! island off unless a test turns them on.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;
#[path = "support/samples.rs"]
mod samples;

use vanta::home::{island, island_page, keys, overlay, pages};
use vanta::i18n::tr;
use vanta_core::bar_look::Glass;
use vanta_core::island::{Page, Size, Trigger, RADII};
use vanta_core::overlay::{Metric, Overlay, Place, Template};
use vanta_core::settings::Settings;
use vanta_core::shortcut::{Action, Shortcut};
use vanta_ui::clip;
use vanta_ui::widgets::{Role, Widget};

use page_lab::*;

/// The app with the Island page open, its settings as `change` leaves
/// them.
fn open(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
    Lab::new(what, pages::island(), island_page::content(), change)
}

#[test]
fn what_opens_it_and_how_it_looks_are_saved_and_the_stage_follows() {
    let _only = common::exclusive();
    let lab = open("look", |_| {});
    let stage = island_page::stage().unwrap();
    let island = || lab.stored().island;

    assert!(lab.get(Role::Switch, "Opens in games").enabled);
    lab.press(Role::Switch, "Opens in games", VK_SPACE);
    assert!(island().in_games);
    lab.press(Role::RadioButton, "Pointing", VK_RIGHT);
    assert_eq!(island().trigger, Trigger::Click);
    lab.key(VK_RIGHT);
    assert_eq!(island().trigger, Trigger::Shortcut);
    // Its key opens it in games whatever this says.
    assert!(!lab.get(Role::Switch, "Opens in games").enabled);

    lab.press(Role::RadioButton, "Medium", VK_RIGHT);
    assert_eq!(island().size, Size::Large);
    lab.press(Role::ComboBox, "Material", VK_DOWN);
    assert_ne!(island().material, Glass::Solid);
    lab.press(Role::RadioButton, "28", VK_LEFT);
    assert_eq!(island().radius, RADII[RADII.len() - 2]);
    assert_eq!(stage.settings().island, island());
}

/// A key changed on Shortcuts is the one the pages say from then on (they
/// said the one before until VANTA started again).
#[test]
fn a_changed_key_is_said_where_it_was() {
    let _only = common::exclusive();
    let lab = Lab::new("keys", pages::overview(), vanta::home::content(), |_| {});
    for (page, switch, action, key) in [
        (pages::island(), "Island", Action::Island, "Ctrl+Alt+F7"),
        (
            pages::overlay(),
            "Performance overlay",
            Action::Overlay,
            "Ctrl+Alt+F8",
        ),
        (
            pages::aesthetics(),
            "Widgets panel",
            Action::Widgets,
            "Ctrl+Alt+F9",
        ),
    ] {
        lab.s.choose(page).unwrap();
        lab.rest();
        let says = || lab.get(Role::Switch, switch).description;
        assert!(!says().contains(key), "{}", says());
        keys::set(action, Shortcut::parse(key));
        assert!(says().contains(key), "{}", says());
        keys::set(action, None);
        assert!(!says().contains(key), "{}", says());
    }
}

#[test]
fn without_the_overlay_a_banner_turns_it_on() {
    let _only = common::exclusive();
    let lab = open("off", |s| {
        // Read without the frame-rate service.
        s.overlay.metrics = vec![Metric::Cpu];
        s.island_enabled = true;
    });
    let button = "Turn on the overlay";
    assert!(!overlay::on() && !island::on());
    assert!(!lab.get(Role::Switch, "Island").enabled);
    lab.press(Role::Button, button, VK_RETURN);
    assert!(lab.stored().overlay_enabled && overlay::on() && island::on());
    assert!(lab.find(Role::Button, button).is_none());
    assert!(lab.get(Role::Switch, "Island").enabled && lab.is_on("Island"));

    lab.press(Role::Switch, "Island", VK_SPACE);
    assert!(!lab.stored().island_enabled && !island::on() && overlay::on());
    // The overlay's own page, its shortcut.
    lab.app.set_overlay(false).unwrap();
    lab.rest();
    assert!(lab.find(Role::Button, button).is_some());
    assert!(!lab.get(Role::Switch, "Island").enabled);
}

#[test]
fn the_panels_settings_button_opens_this_page() {
    let _only = common::exclusive();
    let lab = Lab::new("button", pages::overview(), vanta::home::content(), |_| {});
    assert_eq!(lab.s.place().page, pages::overview());
    island::settings().unwrap();
    lab.rest();
    assert_eq!(lab.s.place().page, pages::island());
    assert!(lab.find(Role::Switch, "Opens in games").is_some());
}

/// Every page of the panel on the stage, joined to each edge and away from
/// it, in both languages: its texts whole (`02` §12).
#[test]
fn every_page_is_whole_on_the_stage() {
    let _only = common::exclusive();
    for language in ["en", "ar"] {
        let run = move || {
            let lab = open(&format!("stage-{language}"), |s| {
                s.language = language.into();
            });
            let stage = island_page::stage().unwrap();
            let mut s = lab.stored();
            let mut bad = Vec::new();
            for (template, place) in [
                (Template::Notch, Place::Top),
                (Template::Bar, Place::Bottom),
                (Template::Corner, Place::BottomRight),
            ] {
                s.overlay = Overlay {
                    template,
                    place,
                    ..Overlay::default()
                };
                stage.show(&s).unwrap();
                for page in Page::ALL {
                    stage.turn_to(page).unwrap();
                    assert_eq!(stage.page(), Some(page));
                    settle(&lab.ui);
                    clip::watch(true);
                    lab.ui.surfaces().redraw_all().unwrap();
                    let drawn = clip::take();
                    clip::watch(false);
                    assert!(!drawn.is_empty());
                    bad.extend(
                        drawn
                            .iter()
                            .filter(|d| d.clipped(lab.s.window().scale()))
                            .map(|d| format!("{language} {page:?}: {:?}", d.text)),
                    );
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
        };
        // The next UI of a thread waits for the last one's queue.
        std::thread::spawn(run).join().unwrap();
    }
}

/// The page in both languages and themes, in `VANTA_SHOTS`'s folder:
/// `cargo test -p vanta --test island_page island_page_shots --
/// --ignored` (`VANTA_SHOTS_FEW`: two looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn island_page_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&look, |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.island_enabled = true;
        samples::theme(&vanta_core::paths::data_dir().unwrap(), "ember");
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    let scroll = lab.scroll();
    let view = lab
        .s
        .view()
        .with_tree(|t| t.absolute(scroll.node()))
        .unwrap();
    // The page scrolled so that what is named `name` is near its top.
    let to = |role: Role, name: &str| {
        let r = lab.rect(lab.get(role, name).node);
        let offset = scroll.state().offset.1;
        scroll.scroll_to((0.0, (offset + r.y - view.y - 64.0).max(0.0)), false);
        settle(&lab.ui);
    };
    write("top");
    to(Role::RadioButton, tr("Pointing"));
    write("behaviour");
    // The panel on each edge.
    scroll.scroll_to((0.0, 0.0), false);
    let stage = island_page::stage().unwrap();
    let mut s = lab.stored();
    let edges = [
        (Template::Notch, Place::Top),
        (Template::Island, Place::TopRight),
        (Template::Bar, Place::Bottom),
        (Template::Corner, Place::BottomLeft),
    ];
    for (i, (template, place)) in edges.into_iter().enumerate() {
        s.overlay.template = template;
        s.overlay.place = place;
        stage.show(&s).unwrap();
        write(&format!("stage-{i}"));
    }
    // Its looks.
    let looks = [
        (Size::Small, Glass::Frosted, 10, None),
        (Size::Large, Glass::Solid, 28, Some("ember")),
        (Size::Large, Glass::Clear, 6, None),
        (Size::Medium, Glass::Liquid, 20, None),
        (Size::Medium, Glass::Satin, 14, None),
        (Size::Medium, Glass::Smoked, 28, None),
    ];
    for (i, (size, material, radius, theme)) in looks.into_iter().enumerate() {
        s.overlay.template = [Template::Notch, Template::Island][i % 2];
        s.overlay.place = Place::Top;
        s.island.size = size;
        s.island.material = material;
        s.island.radius = radius;
        s.themes.current = theme.map(str::to_owned);
        stage.show(&s).unwrap();
        write(&format!("look-{i}"));
    }
}
