//! The Overlay page (`07` P9), in the app itself: a data folder of the
//! test's own, the settings window off the screen, the overlay off unless
//! a test turns it on.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::rc::Rc;
use std::time::Duration;

use vanta::home::settings::Content;
use vanta::home::{overlay, overlay_page, pages};
use vanta::i18n::{tr, trf};
use vanta_core::bar_look::Glass;
use vanta_core::overlay::{Compat, Metric, Place, Template};
use vanta_core::settings::Settings;
use vanta_ui::layout::{NodeId, Rect};
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::{Access, Drawing, Role, Widget};
use vanta_ui::window::{Window, WindowOptions};
use vanta_ui::Ui;
use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};

use page_lab::*;

/// The app with the Overlay page open, its settings as `change` leaves
/// them.
fn open(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
    Lab::new(what, pages::overlay(), overlay_page::content(), change)
}

/// The readings on the page from the top, by the places of their grips.
fn readings(lab: &Lab) -> Vec<String> {
    let mut grips: Vec<(Access, Rect)> = lab
        .elements()
        .into_iter()
        .filter(|(a, _)| a.role == Role::SpinButton)
        .collect();
    grips.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    for (i, (a, _)) in grips.iter().enumerate() {
        let says = trf("{} of {}", &[&(i + 1), &grips.len()]);
        assert_eq!(a.value.as_deref(), Some(says.as_str()), "{}", a.name);
    }
    grips.into_iter().map(|(a, _)| a.name).collect()
}

fn place_of(m: &str) -> String {
    trf("Place of {}", &[&tr(m)])
}

#[test]
fn a_shape_a_place_and_a_look_are_saved_and_the_stage_follows() {
    let _only = common::exclusive();
    let lab = open("look", |_| {});
    let stage = overlay_page::stage().unwrap();
    assert!(stage.plated());
    let chosen = || lab.get(Role::ComboBox, "Shape").value;
    assert_eq!(chosen().as_deref(), Some("Notch"));
    // A notch is at the middle of an edge.
    let offered = |name: &str| lab.get(Role::RadioButton, name).enabled;
    assert!(offered("Top") && offered("Bottom") && !offered("Middle"));
    assert!(offered("Centre") && !offered("Left") && !offered("Right"));

    lab.press(Role::ComboBox, "Shape", VK_HOME);
    for _ in 0..3 {
        lab.press(Role::ComboBox, "Shape", VK_DOWN);
    }
    assert_eq!(lab.stored().overlay.template, Template::Corner);
    assert_eq!(chosen().as_deref(), Some("Corner card"));
    assert_eq!(lab.stored().overlay.placed(), Place::TopLeft);
    assert!(offered("Left") && offered("Right") && !offered("Centre"));
    // The arrows skip what it may not be at.
    lab.press(Role::RadioButton, "Left", VK_RIGHT);
    assert_eq!(lab.stored().overlay.place, Place::TopRight);
    lab.press(Role::RadioButton, "Top", VK_RIGHT);
    assert_eq!(lab.stored().overlay.place, Place::BottomRight);
    // A pill may be anywhere but the middle of the screen.
    lab.press(Role::ComboBox, "Shape", VK_HOME);
    lab.press(Role::ComboBox, "Shape", VK_DOWN);
    assert_eq!(chosen().as_deref(), Some("Pill"));
    assert_eq!(lab.stored().overlay.place, Place::BottomRight);
    assert!(!offered("Centre") || offered("Middle"));

    // The sliders: a step at a time, saved when they settle.
    lab.press(Role::Slider, "Move left or right", VK_RIGHT);
    wait(&lab.ui, 600);
    assert_eq!(lab.stored().overlay.offset, [2, 0]);
    let moved = lab.get(Role::Slider, "Move left or right");
    assert_eq!(moved.value.as_deref(), Some("2 to the right"));
    let still = lab.get(Role::Slider, "Move up or down");
    assert_eq!(still.value.as_deref(), Some("In its place"));
    lab.press(Role::Slider, "Size", VK_END);
    wait(&lab.ui, 600);
    assert_eq!(lab.stored().overlay.scale, 150);
    assert!(stage.screen().unwrap() > 1.0, "a larger screen for it");

    lab.press(Role::ComboBox, "Material", VK_DOWN);
    assert_ne!(lab.stored().overlay.material, Glass::Solid);
    for (name, of) in [
        (
            "Only in games",
            (|s| s.overlay.in_games_only) as fn(&Settings) -> bool,
        ),
        ("Hidden from captures", |s| s.overlay.hidden_from_capture),
        ("Warning colours", |s| s.overlay.warnings),
    ] {
        let before = of(&lab.stored());
        assert_eq!(lab.is_on(name), before);
        lab.press(Role::Switch, name, VK_SPACE);
        assert_eq!(of(&lab.stored()), !before, "{name}");
        assert_eq!(lab.is_on(name), !before, "{name}");
    }
}

#[test]
fn the_readings_are_put_in_order_turned_on_and_coloured() {
    let _only = common::exclusive();
    let lab = open("readings", |s| {
        s.overlay.metrics = vec![Metric::Fps, Metric::Cpu, Metric::Gpu];
    });
    let metrics = || lab.stored().overlay.metrics;
    let first = readings(&lab);
    assert_eq!(first.len(), Metric::ALL.len());
    assert_eq!(
        first[..4],
        ["Frame rate", "CPU load", "GPU load", "1% low frame rate"].map(place_of)
    );

    // From the keyboard: the focus goes with the row.
    lab.focus(lab.get(Role::SpinButton, &place_of("Frame rate")).node);
    lab.key(VK_DOWN);
    assert_eq!(metrics(), [Metric::Cpu, Metric::Fps, Metric::Gpu]);
    assert_eq!(readings(&lab)[1], place_of("Frame rate"));
    lab.key(VK_UP);
    assert_eq!(readings(&lab), first);
    lab.key(VK_END);
    assert_eq!(metrics(), [Metric::Cpu, Metric::Gpu, Metric::Fps]);
    assert_eq!(readings(&lab)[14], place_of("Frame rate"));
    let node = lab.get(Role::SpinButton, &place_of("Frame rate")).node;
    let view = lab.s.view().with_tree(|t| t.absolute(lab.scroll().node()));
    let (at, view) = (lab.rect(node), view.unwrap());
    assert!(
        at.y >= view.y && at.y + at.h <= view.y + view.h,
        "in view: {at:?} in {view:?}"
    );
    lab.key(VK_HOME);
    assert_eq!(metrics(), [Metric::Fps, Metric::Cpu, Metric::Gpu]);

    // On: at the place it has; off: it stays there.
    lab.press(Role::Switch, "1% low frame rate", VK_SPACE);
    lab.focus(
        lab.get(Role::SpinButton, &place_of("1% low frame rate"))
            .node,
    );
    lab.key(VK_HOME);
    assert_eq!(
        metrics(),
        [Metric::Low, Metric::Fps, Metric::Cpu, Metric::Gpu]
    );
    lab.press(Role::Switch, "Frame rate", VK_SPACE);
    assert_eq!(metrics(), [Metric::Low, Metric::Cpu, Metric::Gpu]);
    assert_eq!(readings(&lab)[1], place_of("Frame rate"), "where it was");

    // Its colour: a popover over the page, the plate's own first.
    let button = trf("Colour of {}", &[&tr("CPU load")]);
    assert_eq!(
        lab.get(Role::Button, &button).description,
        "The plate's own"
    );
    lab.press(Role::Button, &button, VK_RETURN);
    assert_eq!(
        lab.get(Role::RadioButton, "The plate's own").selected,
        Some(true)
    );
    lab.key(VK_RIGHT);
    let blue = lab.stored().overlay.colour(Metric::Cpu);
    assert_eq!(blue, Some([96, 205, 255]));
    assert_eq!(lab.get(Role::Button, &button).description, "Blue");
    lab.key(VK_HOME);
    assert_eq!(lab.stored().overlay.colour(Metric::Cpu), None);
    lab.key(VK_ESCAPE);
    assert!(lab.find(Role::RadioButton, "The plate's own").is_none());

    // Minimal shows the frame rate alone: the list waits.
    lab.press(Role::ComboBox, "Shape", VK_END);
    lab.press(Role::ComboBox, "Shape", VK_UP);
    assert_eq!(lab.stored().overlay.template, Template::Minimal);
    assert!(!lab.get(Role::SpinButton, &place_of("CPU load")).enabled);
    assert!(!lab.get(Role::Switch, "CPU load").enabled);
    assert!(!lab.get(Role::Button, &button).enabled);
    assert!(
        lab.get(Role::Button, &trf("Colour of {}", &[&tr("Frame rate")]))
            .enabled
    );
    assert_eq!(metrics(), [Metric::Low, Metric::Cpu, Metric::Gpu], "kept");
}

#[test]
fn a_reading_is_dragged_to_its_place_and_the_page_scrolls_under_it() {
    let _only = common::exclusive();
    for language in ["en", "ar"] {
        // The next UI of a thread waits for the last one's queue.
        std::thread::spawn(move || drag(language)).join().unwrap();
    }
}

fn drag(language: &str) {
    let lab = open(&format!("drag-{language}"), |s| {
        s.language = language.into();
        s.overlay.metrics = vec![Metric::Fps, Metric::Cpu, Metric::Gpu];
    });
    let list = overlay_page::list().unwrap();
    let scroll = lab.scroll();
    let grip = |name: &str| lab.get(Role::SpinButton, &place_of(name)).node;
    let centre = |node: NodeId| {
        let r = lab.rect(node);
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    };
    let view = lab
        .s
        .view()
        .with_tree(|t| t.absolute(scroll.node()))
        .unwrap();
    // The first readings under the page's top.
    let at = lab.rect(grip("Frame rate")).y - view.y;
    scroll.scroll_to((0.0, at - 80.0), false);
    lab.rest();

    // Down by a little over a row, the order stays until it passes the
    // next row's middle.
    let from = centre(grip("Frame rate"));
    let row = centre(grip("CPU load")).1 - from.1;
    lab.mouse(WM_MOUSEMOVE, false, from);
    lab.mouse(WM_LBUTTONDOWN, true, from);
    lab.mouse(WM_MOUSEMOVE, true, (from.0, from.1 + row * 0.4));
    lab.rest();
    assert_eq!(list.lifted(), Some(0), "lifted");
    assert_eq!(list.order()[..3], [0, 1, 2]);
    lab.mouse(WM_MOUSEMOVE, true, (from.0, from.1 + row * 1.2));
    lab.rest();
    assert_eq!(list.order()[..3], [1, 0, 2]);
    assert_eq!(
        lab.stored().overlay.metrics,
        [Metric::Fps, Metric::Cpu, Metric::Gpu],
        "not saved while it is held"
    );
    // Escape puts it back.
    lab.key(VK_ESCAPE);
    assert_eq!(list.lifted(), None);
    assert_eq!(list.order()[..3], [0, 1, 2]);
    lab.mouse(WM_LBUTTONUP, false, (from.0, from.1 + row));
    lab.rest();

    // Let go, it is saved.
    let from = centre(grip("Frame rate"));
    lab.mouse(WM_LBUTTONDOWN, true, from);
    lab.mouse(WM_MOUSEMOVE, true, (from.0, from.1 + row * 0.4));
    lab.mouse(WM_MOUSEMOVE, true, (from.0, from.1 + row * 2.1));
    lab.rest();
    lab.mouse(WM_LBUTTONUP, false, (from.0, from.1 + row * 2.1));
    lab.rest();
    assert_eq!(
        lab.stored().overlay.metrics,
        [Metric::Cpu, Metric::Gpu, Metric::Fps]
    );
    assert_eq!(readings(&lab)[2], place_of("Frame rate"));

    // Held at the foot of the view, the page scrolls to the last place.
    let from = centre(grip("Frame rate"));
    let foot = view.y + view.h - 4.0;
    let before = scroll.state().offset.1;
    lab.mouse(WM_LBUTTONDOWN, true, from);
    lab.mouse(WM_MOUSEMOVE, true, (from.0, from.1 + row * 0.4));
    lab.mouse(WM_MOUSEMOVE, true, (from.0, foot));
    let last = Rc::new(list.clone());
    let there = lab
        .ui
        .run_until(
            move || last.order().last() == Some(&0),
            Duration::from_secs(10),
        )
        .unwrap();
    assert!(there, "the page scrolled to the list's foot");
    assert!(scroll.state().offset.1 > before + 100.0);
    lab.mouse(WM_LBUTTONUP, false, (from.0, foot));
    lab.rest();
    assert_eq!(readings(&lab)[14], place_of("Frame rate"));
    assert_eq!(
        lab.stored().overlay.metrics,
        [Metric::Cpu, Metric::Gpu, Metric::Fps]
    );
    // Nothing scrolls once it is let go.
    let rest = scroll.state().offset.1;
    wait(&lab.ui, 200);
    assert_eq!(scroll.state().offset.1, rest);
}

#[test]
fn a_game_has_a_rule_of_its_own() {
    let _only = common::exclusive();
    let lab = open("games", |s| {
        assert!(s.overlay.learn("learned.exe", Compat::LowImpact));
    });
    let rule = |exe: &str| trf("Overlay over {}", &[&exe]);
    let says = |exe: &str| {
        lab.elements()
            .iter()
            .any(|(a, _)| a.name.contains(exe) && a.description.contains("Found by the self-test"))
    };
    assert_eq!(
        lab.get(Role::ComboBox, &rule("learned.exe"))
            .value
            .as_deref(),
        Some("Low impact")
    );
    assert!(says("learned.exe"));

    // One added has the default until another is chosen.
    overlay_page::add_game(std::path::Path::new(r"C:\Games\Added.exe"));
    lab.rest();
    wait(&lab.ui, 300);
    assert_eq!(lab.stored().overlay.compat("added.exe"), Compat::Topmost);
    assert_eq!(
        lab.get(Role::ComboBox, &rule("added.exe")).value.as_deref(),
        Some("Over the game")
    );
    // Added again, it keeps its rule.
    lab.press(Role::ComboBox, &rule("added.exe"), VK_END);
    assert_eq!(lab.stored().overlay.compat("added.exe"), Compat::Off);
    overlay_page::add_game(std::path::Path::new(r"D:\Other\ADDED.EXE"));
    lab.rest();
    assert_eq!(lab.stored().overlay.compat("added.exe"), Compat::Off);
    assert_eq!(lab.stored().overlay.games.len(), 2);

    let remove = trf("{}, {}", &[&tr("Remove"), &"learned.exe"]);
    lab.press(Role::Button, &remove, VK_RETURN);
    wait(&lab.ui, 300);
    wait(&lab.ui, 300);
    assert!(lab.find(Role::ComboBox, &rule("learned.exe")).is_none());
    assert_eq!(lab.stored().overlay.games.len(), 1);
}

/// A level moved on the Alerts page is where the overlay's warning
/// colours start: the stage has it at once.
#[test]
fn a_level_of_the_alerts_reaches_the_stage() {
    use vanta::home::{alert_watch, alerts};
    let _only = common::exclusive();
    alert_watch::use_fake(Some(alert_watch::Fake {
        present: vec![vanta_core::alerts::Kind::CpuTemp],
        now: vanta_core::alerts::Now::default(),
    }));
    let both: Content = Rc::new(|b, making, index| {
        alerts::content()(b, making, index)?;
        overlay_page::content()(b, making, index)
    });
    let lab = Lab::new("levels", pages::overlay(), both, |_| {});
    let stage = overlay_page::stage().unwrap();
    let before = lab.stored().thresholds;
    lab.s.choose(pages::index_of("Alerts").unwrap()).unwrap();
    wait(&lab.ui, 300);
    settle(&lab.ui);
    lab.press(Role::Slider, "Warning level", VK_LEFT);
    let moved = || lab.stored().thresholds != before;
    assert!(lab.ui.run_until(moved, Duration::from_secs(5)).unwrap());
    lab.rest();
    assert_eq!(stage.settings().thresholds, lab.stored().thresholds);
    drop(lab);
    alert_watch::use_fake(None);
}

#[test]
fn the_switch_turns_the_overlay_on_and_off_and_follows_it() {
    let _only = common::exclusive();
    let lab = open("switch", |s| {
        // Read without the frame-rate service.
        s.overlay.metrics = vec![Metric::Cpu];
    });
    let name = "Performance overlay";
    assert!(!lab.is_on(name) && !overlay::on());
    lab.press(Role::Switch, name, VK_SPACE);
    assert!(lab.stored().overlay_enabled && overlay::on());
    // The shortcut's.
    lab.app.set_overlay(false).unwrap();
    lab.rest();
    assert!(!lab.is_on(name) && !overlay::on());
}

/// The page in both languages and themes, in `VANTA_SHOTS`'s folder:
/// `cargo test -p vanta --test overlay_page overlay_page_shots --
/// --ignored` (`VANTA_SHOTS_FEW`: two looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn overlay_page_shots() {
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

/// The README's picture: the plate with the page's made-up readings in a
/// corner of `scene.png`, which is in `VANTA_SHOTS` too.
#[test]
#[ignore = "the README's picture: VANTA_SHOTS=<folder>"]
fn readme_picture() {
    let dir = std::path::PathBuf::from(std::env::var_os("VANTA_SHOTS").expect("a folder"));
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let k = 1.25;
    let size = (1400.0 / k, 875.0 / k);
    let scene = image::open(dir.join("scene.png")).unwrap().into_rgba8();
    let scene = image::imageops::thumbnail(&scene, 1600, 900);
    let scene = image::imageops::crop_imm(&scene, 0, 25, 1400, 875).to_image();
    let mut bgra = scene.into_raw();
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let scene = Pixels {
        width: 1400,
        height: 875,
        bgra,
    };
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta overlay picture",
            size,
            position: Some(common::offscreen()),
            quiet: true,
            title_bar: None,
            scale: Some(k),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let holder = window.root();
    let paint: vanta_ui::surface::Paint =
        Box::new(move |dc, s| draw_pixels(dc, &scene, (0.0, 0.0, s.Width, s.Height)));
    let _behind = Drawing::on(&ui, k, holder, size, paint).unwrap();
    let mut s = Settings::default();
    s.overlay.template = Template::Corner;
    s.overlay.place = Place::TopLeft;
    s.overlay.material = Glass::Smoked;
    s.overlay.metrics = vec![
        Metric::Fps,
        Metric::Low,
        Metric::FrameTime,
        Metric::Cpu,
        Metric::CpuTemp,
        Metric::Gpu,
        Metric::GpuTemp,
        Metric::Vram,
        Metric::Ram,
    ];
    s.overlay.scale = 150;
    let _plate = overlay::staged_sample(&ui, holder, size, k, &s).unwrap();
    window.show(false);
    wait(&ui, 600);
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    std::fs::write(dir.join("overlay.bmp"), image.bmp()).unwrap();
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&look, |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.overlay.set_colour(Metric::Gpu, Some([108, 229, 168]));
        s.overlay.set_compat("cyberpunk2077.exe", Compat::Topmost);
        s.overlay.learn("nightreign.exe", Compat::LowImpact);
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
    let grip = |name: &str| lab.get(Role::SpinButton, &place_of(name)).node;
    to(Role::SpinButton, &place_of("Frame rate"));
    write("readings");
    // One held between two others.
    let r = lab.rect(grip("CPU load"));
    let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let row = lab.rect(grip("CPU temperature")).y - r.y;
    lab.mouse(WM_LBUTTONDOWN, true, at);
    lab.mouse(WM_MOUSEMOVE, true, (at.0, at.1 + row * 0.4));
    lab.mouse(WM_MOUSEMOVE, true, (at.0, at.1 + row * 1.3));
    write("drag");
    lab.key(VK_ESCAPE);
    lab.mouse(WM_LBUTTONUP, false, at);
    lab.press(
        Role::Button,
        &trf("Colour of {}", &[&tr("GPU load")]),
        VK_RETURN,
    );
    write("colour");
    lab.key(VK_ESCAPE);
    lab.s.window().focus(None, Some(false));
    to(Role::RadioButton, tr("Top"));
    write("position");
    lab.press(Role::Slider, tr("Move left or right"), VK_LEFT);
    for _ in 0..19 {
        lab.key(VK_LEFT);
    }
    wait(&lab.ui, 600);
    lab.s.window().focus(None, Some(false));
    to(Role::ComboBox, tr("Material"));
    write("look");
    scroll.scroll_to((0.0, 100_000.0), false);
    write("games");
    // Each shape on the stage.
    scroll.scroll_to((0.0, 0.0), false);
    lab.press(Role::ComboBox, tr("Shape"), VK_HOME);
    for file in [
        "stage-pill",
        "stage-strip",
        "stage-corner",
        "stage-minimal",
        "stage-vertical",
    ] {
        lab.press(Role::ComboBox, tr("Shape"), VK_DOWN);
        lab.s.window().focus(None, Some(false));
        scroll.scroll_to((0.0, 0.0), false);
        write(file);
    }
}
