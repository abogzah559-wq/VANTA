//! The Island page (`07` P9), in the app itself: a data folder of the
//! test's own, the settings window off the screen, the overlay and the
//! island off unless a test turns them on.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use vanta::home::{island, island_page, keys, overlay, pages};
use vanta::i18n::{tr, trf};
use vanta_core::bar_look::Glass;
use vanta_core::island::{Page, Size, Trigger, RADII};
use vanta_core::overlay::{Metric, Overlay, Place, Template};
use vanta_core::settings::Settings;
use vanta_core::shortcut::{Action, Shortcut};
use vanta_ui::clip;
use vanta_ui::layout::Rect;
use vanta_ui::widgets::{Access, Role, Widget};
use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};

use page_lab::*;

/// The app with the Island page open, its settings as `change` leaves
/// them.
fn open(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
    Lab::new(what, pages::island(), island_page::content(), change)
}

fn place_of(page: &str) -> String {
    trf("Place of {}", &[&tr(page)])
}

/// The island's pages on the page from the top, by the places of their
/// grips.
fn listed(lab: &Lab) -> Vec<String> {
    let mut grips: Vec<(Access, Rect)> = lab
        .elements()
        .into_iter()
        .filter(|(a, _)| a.role == Role::SpinButton)
        .collect();
    grips.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    grips.into_iter().map(|(a, _)| a.name).collect()
}

#[test]
fn the_pages_are_put_in_order_and_the_stage_shows_them() {
    let _only = common::exclusive();
    let lab = open("pages", |_| {});
    let stage = island_page::stage().unwrap();
    let shown = || lab.stored().island.shown();
    assert_eq!(listed(&lab).len(), Page::ALL.len());
    assert_eq!(stage.pages(), Page::ALL);
    assert_eq!(stage.page(), Some(Page::NowPlaying), "the one it opens on");

    // From the keyboard: the focus goes with the row.
    lab.focus(lab.get(Role::SpinButton, &place_of("Now playing")).node);
    lab.key(VK_DOWN);
    assert_eq!(shown()[..2], [Page::Volume, Page::NowPlaying]);
    assert_eq!(listed(&lab)[1], place_of("Now playing"));
    assert_eq!(stage.pages(), shown());
    lab.key(VK_END);
    assert_eq!(shown().last(), Some(&Page::NowPlaying));

    // Off: it keeps its place, the stage has no dot for it. On again: the
    // stage turns to it.
    lab.press(Role::Switch, "To-do", VK_SPACE);
    assert!(!shown().contains(&Page::Todo) && !lab.is_on("To-do"));
    assert_eq!(listed(&lab)[2], place_of("To-do"));
    assert_eq!(stage.pages(), shown());
    lab.key(VK_SPACE);
    assert!(shown().contains(&Page::Todo));
    assert_eq!(stage.page(), Some(Page::Todo));

    // The page it opens on, one that is off among them.
    lab.press(Role::Switch, "Devices", VK_SPACE);
    lab.press(Role::ComboBox, "Page it opens on", VK_END);
    let stored = lab.stored().island;
    assert_eq!(stored.first, *Page::ALL.last().unwrap());
    assert_eq!(stage.page(), Some(stored.first));
    while lab.stored().island.first != Page::Devices {
        lab.key(VK_UP);
    }
    assert!(lab.is_on("Devices"));
    assert_eq!(stage.page(), Some(Page::Devices));
}

#[test]
fn one_page_stays() {
    let _only = common::exclusive();
    let lab = open("one", |s| {
        for page in Page::ALL {
            s.island.set_on(page, page == Page::Mixer);
        }
    });
    let of = |name: &str| lab.get(Role::Switch, name);
    assert!(lab.is_on("App mixer") && !of("App mixer").enabled);
    assert_eq!(
        of("App mixer").description,
        tr("The island shows one page at least.")
    );
    assert_eq!(island_page::stage().unwrap().pages(), [Page::Mixer]);
    lab.press(Role::Switch, "System", VK_SPACE);
    assert!(of("App mixer").enabled);
    assert_eq!(of("App mixer").description, tr("Each app's own volume."));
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

    // The focus timer: its time on the stage once the slider settles.
    lab.press(Role::Slider, "Focus", VK_RIGHT);
    wait(&lab.ui, 600);
    assert_eq!(island().focus.focus, 30);
    assert_eq!(stage.page(), Some(Page::Focus));
    lab.press(Role::Slider, "Break", VK_RIGHT);
    wait(&lab.ui, 600);
    assert_eq!(island().focus.rest, 10);
    let says = lab.get(Role::Slider, "Break").value;
    assert_eq!(says.as_deref(), Some("10 minutes"));
}

/// The focus timer's times are on two pages, the widgets panel's too: a
/// change on one shows on the other.
#[test]
fn the_focus_timers_times_are_the_same_on_both_pages() {
    let _only = common::exclusive();
    let lab = Lab::new("times", pages::island(), vanta::home::content(), |_| {});
    let minutes = |page: usize| {
        lab.s.choose(page).unwrap();
        lab.rest();
        // The page before it leaves once it has faded.
        let both = || {
            lab.all(Role::Slider)
                .iter()
                .filter(|a| a.name == "Focus")
                .count()
                > 1
        };
        for _ in 0..100 {
            if !both() {
                break;
            }
            wait(&lab.ui, 50);
        }
        ["Focus", "Break"].map(|n| lab.get(Role::Slider, n).value.unwrap_or_default())
    };
    let change = |name: &str| {
        lab.focus(lab.get(Role::Slider, name).node);
        lab.key(VK_RIGHT);
        wait(&lab.ui, 600);
    };
    assert_eq!(minutes(pages::island()), ["25 minutes", "5 minutes"]);
    change("Break");
    assert_eq!(minutes(pages::aesthetics()), ["25 min", "10 min"]);
    let mut w = vanta::widgets::current();
    w.on = true;
    vanta::widgets::save(&w);
    vanta::home::aesthetics_widgets::shown_again();
    change("Focus");
    assert_eq!(minutes(pages::island()), ["30 minutes", "10 minutes"]);
    assert_eq!(lab.stored().island.focus.focus, 30);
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
    assert!(lab.find(Role::Switch, "To-do").is_some());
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

/// The Devices page's texts stand clear of the icons and the batteries
/// beside them, in both directions (in Arabic the names were drawn over
/// the icons).
#[test]
fn the_devices_names_stand_beside_their_icons() {
    let _only = common::exclusive();
    for language in ["en", "ar"] {
        let run = move || {
            let lab = open(&format!("devices-{language}"), |s| {
                s.language = language.into();
            });
            let stage = island_page::stage().unwrap();
            stage.turn_to(Page::Devices).unwrap();
            settle(&lab.ui);
            clip::watch(true);
            lab.ui.surfaces().redraw_all().unwrap();
            let drawn = clip::take();
            clip::watch(false);
            let rtl = language == "ar";
            // From the start edge: where a text's ink begins and ends.
            let span = |text: &str| {
                let d = drawn
                    .iter()
                    .find(|d| d.text == text)
                    .unwrap_or_else(|| panic!("{text} is not drawn"));
                let (from, to) = (d.ink.x, d.ink.x + d.ink.w);
                if rtl {
                    (d.room.w - to, d.room.w - from, d.room.w)
                } else {
                    (from, to, d.room.w)
                }
            };
            for name in ["Headset", "Mouse", "Keyboard"] {
                // The icon is 16 wide, 8 from it.
                let (from, to, w) = span(tr(name));
                assert!((23.0..27.0).contains(&from), "{language} {name}: {from}");
                assert!(to < w - 36.0 - 8.0 - 40.0, "{language} {name}: {to} of {w}");
            }
            for percent in [80, 45, 12].map(|n| trf("{}%", &[&n])) {
                let (from, to, w) = span(&percent);
                assert!(from > w - 36.0 - 1.0, "{language} {percent}: {from} of {w}");
                assert!(
                    (w - 3.0..=w + 1.0).contains(&to),
                    "{language} {percent}: {to} of {w}"
                );
            }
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
    to(Role::SpinButton, &place_of("Now playing"));
    write("pages");
    // One held between two others.
    let grip = |name: &str| lab.get(Role::SpinButton, &place_of(name)).node;
    let r = lab.rect(grip("Sound"));
    let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let row = lab.rect(grip("App mixer")).y - r.y;
    lab.mouse(WM_LBUTTONDOWN, true, at);
    lab.mouse(WM_MOUSEMOVE, true, (at.0, at.1 + row * 0.4));
    lab.mouse(WM_MOUSEMOVE, true, (at.0, at.1 + row * 1.3));
    write("drag");
    lab.key(VK_ESCAPE);
    lab.mouse(WM_LBUTTONUP, false, at);
    to(Role::RadioButton, tr("Pointing"));
    write("behaviour");
    to(Role::Slider, tr("Focus"));
    write("timer");
    // The panel's pages, one after the other, each on another edge.
    scroll.scroll_to((0.0, 0.0), false);
    let stage = island_page::stage().unwrap();
    let mut s = lab.stored();
    for (i, page) in Page::ALL.into_iter().enumerate() {
        let (template, place) = [
            (Template::Notch, Place::Top),
            (Template::Island, Place::TopRight),
            (Template::Bar, Place::Bottom),
            (Template::Corner, Place::BottomLeft),
        ][i % 4];
        s.overlay.template = template;
        s.overlay.place = place;
        stage.show(&s).unwrap();
        stage.turn_to(page).unwrap();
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
        stage.turn_to(Page::ALL[i]).unwrap();
        write(&format!("look-{i}"));
    }
}
