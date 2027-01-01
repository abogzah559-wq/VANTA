//! Themes (`04` S6) on this computer's screen: the overlay's plate shows
//! the chosen theme; another theme cross-fades in 240 ms; a video theme
//! plays only while the island is open (none plays while it rests, nor
//! with reduced motion); high contrast shows none; no theme leaves the
//! glass as it was; a theme goes out to a file and comes back in.
#![cfg(windows)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/samples.rs"]
mod samples;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanta::home::settings::no_options;
use vanta::home::App;
use vanta::home::{island, overlay, theme};
use vanta_core::overlay::{Metric, Overlay, Place, Template};

/// The data folder: the overlay on as an island at the top, the island
/// on, the theme `current`, the samples the tests use among the user's. Its name has a space, a `#` and Arabic
/// letters, as a user's folder may: the loop is played from a file in it.
fn data(current: Option<&str>) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes data #1 بيانات");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    for id in ["aurora", "cobalt", "dune", "ember"] {
        samples::theme(&dir, id);
    }
    let mut s = vanta_core::settings::load_settings(&dir);
    s.overlay_enabled = true;
    s.overlay = Overlay {
        template: Template::Island,
        place: Place::Top,
        metrics: vec![Metric::Cpu, Metric::Ram],
        ..Overlay::default()
    };
    s.island_enabled = true;
    s.island = vanta_core::island::Island::default();
    s.themes.current = current.map(str::to_owned);
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    dir
}

fn turn_until(app: &App, limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let at = Instant::now();
    while !done() {
        if at.elapsed() > limit {
            return false;
        }
        app.turn(Duration::from_millis(5)).unwrap();
    }
    true
}

#[test]
fn a_theme_cross_fades_and_its_video_plays_only_while_the_island_is_open() {
    let _only = common::exclusive();
    let dir = data(Some("cobalt"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    // The plate shows the theme's still; nothing plays while it rests.
    let p = theme::probe();
    assert_eq!(p.theme.as_deref(), Some("cobalt"));
    assert_eq!(p.showing, 1, "{p:?}");
    assert_eq!(p.playing, 0, "{p:?}");
    turn_until(&app, Duration::from_millis(500), || false);
    assert_eq!(theme::probe().playing, 0);

    // Open, the island plays the loop; its first frame comes over the
    // still.
    island::shortcut();
    assert!(island::is_open());
    let p = theme::probe();
    if common::server::server() {
        eprintln!("a server plays no video: the still stays");
        assert_eq!(p.showing, 2, "{p:?}");
        // Windows refuses the player at once, or it starts and never has
        // a frame.
        assert_eq!(p.video_shown, 0, "{p:?}");
        return;
    }
    assert_eq!((p.showing, p.playing), (2, 1), "{p:?}");
    assert!(
        turn_until(&app, Duration::from_secs(5), || theme::probe().video_shown
            == 1),
        "the video never showed: {:?}",
        theme::probe()
    );

    // The loop fills the panel: no band above or below it (a video drawn
    // into a surface of another shape is letterboxed). Cobalt is blue.
    turn_until(&app, Duration::from_millis(400), || false);
    let shot = common::capture(island::panel_window().unwrap().hwnd().unwrap(), true).unwrap();
    let x = shot.width * 3 / 4;
    let lit = |y: i32| shot.rgb(x, y).iter().any(|&c| c > 10);
    let top = (0..shot.height).find(|&y| lit(y)).unwrap();
    let bottom = (0..shot.height).rev().find(|&y| lit(y)).unwrap();
    for y in (top + 3..top + 16).chain(bottom - 16..bottom - 3) {
        let px = shot.rgb(x, y);
        assert!(px[2] > 30, "row {y} of the panel's {top}..{bottom}: {px:?}");
    }

    // Reduced motion: the still, and the loop again after.
    let ui = app.ui().unwrap();
    ui.motion().force_reduced(Some(true));
    assert_eq!(theme::probe().playing, 0);
    ui.motion().force_reduced(Some(false));
    assert_eq!(theme::probe().playing, 1);
    ui.motion().force_reduced(None);
    drop(ui);

    // Closed, the player goes with the panel.
    island::shortcut();
    let panel = island::panel_window().unwrap();
    assert!(turn_until(&app, Duration::from_secs(2), || !panel.visible()));
    assert_eq!(theme::probe().playing, 0);

    // Another theme cross-fades in 240 ms.
    data(Some("ember"));
    app.follow_overlay();
    assert_eq!(theme::probe().theme.as_deref(), Some("ember"));
    assert!(turn_until(&app, Duration::from_secs(2), || {
        theme::last_fade().is_some()
    }));
    let took = theme::last_fade().unwrap();
    eprintln!("the cross-fade took {took:?}");
    assert!(
        took >= Duration::from_millis(240) && took < Duration::from_millis(240 + 120),
        "the cross-fade took {took:?}"
    );

    // No theme: the glass again.
    data(None);
    app.follow_overlay();
    let p = theme::probe();
    assert_eq!((p.theme.as_deref(), p.showing), (None, 0), "{p:?}");
    let _ = dir;
    app.end();
}

/// The open island's scrim is the plate's colour, made for the panel as it
/// grows from the plate at rest: when the plate grows (more readings) and
/// the panel stays the same, the scrim follows the plate's new size.
#[test]
fn the_open_island_s_scrim_follows_its_resting_plate() {
    let _only = common::exclusive();
    let dir = data(Some("ember"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    let rest = || {
        theme::probe()
            .sizes
            .into_iter()
            .find(|(p, _)| *p == theme::Place::Island)
            .map(|(_, s)| s[0])
    };
    let width = || overlay::window().map(|w| w.size().0);
    let toggle = |open: bool| {
        island::shortcut();
        assert_eq!(island::is_open(), open);
        if !open {
            let panel = island::panel_window().unwrap();
            assert!(turn_until(&app, Duration::from_secs(2), || !panel.visible()));
        }
    };
    toggle(true);
    let before = rest().expect("the panel's backing");
    // It grows from the plate in the plate's colour.
    let scrims = theme::probe().scrims;
    let of = |place| scrims.iter().find(|(p, _)| *p == place).map(|(_, c)| *c);
    assert!(of(theme::Place::Island).is_some());
    assert_eq!(of(theme::Place::Island), of(theme::Place::Plate));
    toggle(false);
    // Two readings more: a wider plate, the same panel.
    let plate = width();
    let mut s = vanta_core::settings::load_settings(&dir);
    s.overlay.metrics = vec![Metric::Cpu, Metric::Gpu, Metric::Ram, Metric::Clock];
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(5), || width() != plate),
        "the plate kept its size"
    );
    turn_until(&app, Duration::from_millis(600), || false);
    toggle(true);
    let after = rest().unwrap();
    assert!(after.0 > before.0 + 20.0, "{before:?} then {after:?}");
    toggle(false);
    app.end();
}

/// Windows' high contrast shows no theme: the plate takes the system's
/// colours, and the theme comes back when it ends; a UI made again (the
/// overlay off, then on) is watched as the first was.
#[test]
fn high_contrast_shows_no_theme() {
    use vanta::home::overlay_face::colours;
    use vanta_ui::glass::State;
    let _only = common::exclusive();
    data(Some("ember"));
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    for round in 0..2 {
        app.follow_overlay();
        assert!(
            turn_until(&app, Duration::from_secs(10), || overlay::window()
                .is_some_and(|w| w.visible())),
            "no plate"
        );
        assert_eq!(theme::probe().showing, 1, "round {round}");
        let ui = app.ui().unwrap();
        let glass = ui.glass().unwrap();
        glass.force(&ui, Some(State::HighContrast));
        assert_eq!(theme::probe().showing, 0, "round {round}");
        assert!(theme::chosen_look(theme::Place::Clock, [173; 3]).is_none());
        assert!(colours::high_contrast(), "round {round}");
        glass.force(&ui, None);
        assert_eq!(theme::probe().showing, 1, "round {round}");
        assert!(theme::chosen_look(theme::Place::Clock, [173; 3]).is_some());
        assert!(!colours::high_contrast() || glass.state() == State::HighContrast);
        drop((glass, ui));
        // The overlay off: the UI goes; on again, another is made.
        app.set_overlay(false).unwrap();
        assert!(turn_until(&app, Duration::from_secs(5), || app
            .ui()
            .is_none()));
        app.set_overlay(true).unwrap();
    }
    app.end();
}

/// With `VANTA_THEME_SHOTS` set to a folder, in `VANTA_THEME_LANG`
/// (English by default): every theme there is (the eight, and the
/// personal pack when it is in `_dev`) behind the island's plate, the
/// notch, the bar template, the open island and the clock's plate; and
/// the island's plate with no theme. With `VANTA_THEME_GLASS` set, glass
/// is drawn as glass whatever Windows allows now. For the quality gate's
/// review by eye; never committed.
#[test]
#[ignore = "pictures for the review: VANTA_THEME_SHOTS=<folder>"]
fn the_themes_pictured() {
    use std::rc::Rc;
    use vanta::home::clock;
    use vanta_core::overlay::Overlay;
    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::widgets::{Context, Drawing};
    use vanta_ui::window::{Window, WindowOptions};
    use windows_numerics::Vector2;

    let Ok(out) = std::env::var("VANTA_THEME_SHOTS") else {
        return;
    };
    let out = PathBuf::from(out);
    let lang = std::env::var("VANTA_THEME_LANG").unwrap_or_else(|_| "en".into());
    let only = std::env::var("VANTA_THEME_ONLY").ok();
    let _only = common::exclusive();
    let save = |image: common::Image, name: &str| {
        std::fs::write(out.join(format!("{name}-{lang}.bmp")), image.bmp()).unwrap();
    };
    let dir = data(None);
    let set = |current: Option<&str>, o: Overlay| {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.themes.current = current.map(str::to_owned);
        s.overlay = Overlay {
            hidden_from_capture: false,
            metrics: vec![Metric::Cpu, Metric::Gpu, Metric::Ram, Metric::Clock],
            ..o
        };
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
    };
    // The options no sample takes: the halftone
    // screen over Dune (smooth: Ember's own art is a halftone already),
    // Aurora's vignette.
    let mine = dir.join("themes");
    std::fs::create_dir_all(&mine).unwrap();
    for (from, to, edit) in [
        (
            "dune",
            "dune-halftone",
            (|t| t.halftone = true) as fn(&mut vanta_core::theme::Theme),
        ),
        ("aurora", "aurora-vignette", |t| t.vignette = 0.6),
    ] {
        let file = theme::find(from).unwrap().file;
        rewritten(&file, &mine.join(format!("{to}.vantatheme")), |t| {
            t.id = to.into();
            edit(t);
        });
    }
    vanta::i18n::set_language(&lang);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    let ids: Vec<Option<String>> = std::iter::once(None)
        .chain(
            vanta::home::theme::all()
                .into_iter()
                .map(|f| Some(f.theme.id))
                .filter(|id| {
                    only.as_ref()
                        .is_none_or(|o| id.as_deref() == Some(o.as_str()))
                }),
        )
        .collect();
    let plate = |template: Template, place: Place| Overlay {
        template,
        place,
        ..Overlay::default()
    };
    for id in &ids {
        let name = id.clone().unwrap_or_else(|| "none".into());
        for (what, o) in [
            ("island", plate(Template::Island, Place::Top)),
            ("notch", plate(Template::Notch, Place::Top)),
            ("bar", plate(Template::Bar, Place::Top)),
        ] {
            set(id.as_deref(), o);
            app.follow_overlay();
            if std::env::var("VANTA_THEME_GLASS").is_ok() {
                let ui = app.ui().unwrap();
                ui.glass()
                    .unwrap()
                    .force(&ui, Some(vanta_ui::glass::State::Glass));
            }
            if !turn_until(&app, Duration::from_secs(5), || {
                overlay::window().is_some_and(|w| w.visible())
            }) {
                eprintln!("{name} {what}: no plate");
                continue;
            }
            // Every reading in, the cross-fade done.
            turn_until(&app, Duration::from_millis(2500), || false);
            let hwnd = overlay::window().unwrap().hwnd().unwrap();
            save(
                common::capture(hwnd, true).unwrap(),
                &format!("{name}-{what}"),
            );
            if what == "island" {
                island::shortcut();
                turn_until(&app, Duration::from_millis(1500), || false);
                if let Some(panel) = island::panel_window() {
                    save(
                        common::capture(panel.hwnd().unwrap(), true).unwrap(),
                        &format!("{name}-open"),
                    );
                }
                island::shortcut();
                turn_until(&app, Duration::from_millis(800), || false);
            }
        }
        // The clock's glass plate on a bar 48 DIP deep, dark and light, at
        // 1.5 pixels a DIP, off the screen.
        clock::set(|c| {
            c.plate = vanta_core::clock::Plate::Glass(vanta_core::bar_look::Glass::Frosted)
        });
        for (mode, back, tag) in [
            (Theme::Dark, 28, "clock"),
            (Theme::Light, 238, "clock-light"),
        ] {
            let ui = app.ui().unwrap();
            let rtl = lang == "ar";
            let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
            let cx = Context::new(&ui, mode, direction, 1.5).unwrap();
            let depth = 48.0;
            let width = clock::width(&cx, depth);
            let window = Window::new(
                &ui,
                &WindowOptions {
                    title: "vanta theme clock picture",
                    size: (width, depth),
                    position: Some(common::offscreen()),
                    quiet: true,
                    theme: mode,
                    title_bar: None,
                    scale: Some(1.5),
                    ..WindowOptions::default()
                },
            )
            .unwrap();
            let c = ui.compositor();
            let fill = c.CreateSpriteVisual().unwrap();
            fill.SetBrush(
                &c.CreateColorBrushWithColor(windows::UI::Color {
                    A: 255,
                    R: back,
                    G: back,
                    B: back,
                })
                .unwrap(),
            )
            .unwrap();
            fill.SetSize(Vector2 { X: width, Y: depth }).unwrap();
            let root = window.root().Children().unwrap();
            root.InsertAtTop(&fill).unwrap();
            let holder = c.CreateContainerVisual().unwrap();
            root.InsertAtTop(&holder).unwrap();
            let paint_cx = Rc::clone(&cx);
            let drawing = Drawing::new(
                &cx,
                &holder,
                (width, depth),
                Box::new(move |dc, size| clock::paint(&paint_cx, dc, size.Height, rtl)),
            )
            .unwrap();
            let glass = clock::glass(
                &cx,
                &holder,
                depth,
                rtl,
                vanta_ui::glass::Backdrop::Window,
                drawing.visual(),
            )
            .unwrap();
            turn_until(&app, Duration::from_millis(600), || false);
            save(
                common::capture(window.hwnd().unwrap(), true).unwrap(),
                &format!("{name}-{tag}"),
            );
            drop(glass);
            drop(drawing);
            window.close();
        }
    }
    set(None, Overlay::default());
    app.end();
    for to in ["dune-halftone", "aurora-vignette"] {
        let _ = std::fs::remove_file(mine.join(format!("{to}.vantatheme")));
    }
}

/// VANTA brings no theme: a PC that wore one of 0.2.4's wears none, and the
/// user's own of that name stays.
#[test]
fn a_theme_that_went_leaves_the_surfaces_without_one() {
    let _only = common::exclusive();
    for (id, here) in [("signal", false), ("ember", true), ("mine", false)] {
        let dir = data(Some(id));
        App::start(no_options(), Duration::from_millis(200)).unwrap();
        let app = App::running().unwrap();
        app.follow_overlay();
        let current = vanta_core::settings::load_settings(&dir).themes.current;
        // One of the user's that cannot be read now is still the choice.
        let stays = here || id == "mine";
        assert_eq!(current.as_deref(), stays.then_some(id));
        assert_eq!(theme::find(id).is_some(), here);
        app.end();
    }
    data(None);
}

/// A theme goes out alone in its own file and comes back in: one that is
/// there already is refused, one that is not is added, and a file that is
/// not a theme is refused.
#[test]
fn a_theme_exports_and_imports() {
    let _only = common::exclusive();
    let dir = data(None);
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes-out");
    std::fs::create_dir_all(&out).unwrap();
    let ember = theme::find("ember").expect("taken in").theme;

    // Out: the one theme, its media and its still.
    let file = out.join("ember.vantatheme");
    theme::export("ember", &file).unwrap();
    let pack = theme::read_pack(&file).unwrap();
    assert_eq!(pack.themes, vec![ember.clone()]);
    // In again: it is there already.
    assert!(theme::import(&file)
        .unwrap_err()
        .to_string()
        .contains("ember"));

    // The same, called something else: added.
    let mine = out.join("mine.vantatheme");
    rewritten(&file, &mine, |t| t.id = "mine".into());
    let kept = dir.join("themes").join("mine.vantatheme");
    let _ = std::fs::remove_file(&kept);
    assert_eq!(theme::import(&mine).unwrap(), vec!["mine".to_owned()]);
    assert!(kept.exists());
    let found = theme::find("mine").expect("imported");
    assert_eq!(found.theme.grid, ember.grid);

    // Not a theme.
    let bad = out.join("bad.vantatheme");
    std::fs::write(&bad, b"not a zip").unwrap();
    assert!(theme::import(&bad).is_err());
    std::fs::remove_file(&kept).unwrap();
}

/// Two themes of one file: neither is written over when the other comes
/// again, and each that is taken away can be put back.
#[test]
fn two_themes_of_one_file_do_not_cost_each_other() {
    let _only = common::exclusive();
    let _dir = data(None);
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes-two");
    std::fs::create_dir_all(&out).unwrap();
    let ember = out.join("ember.vantatheme");
    theme::export("ember", &ember).unwrap();
    let (one, both) = (out.join("one.vantatheme"), out.join("both.vantatheme"));
    rewritten(&ember, &one, |t| t.id = "two-first".into());
    rewritten_pack(&ember, &both, |p| {
        p.themes[0].id = "two-first".into();
        let mut second = p.themes[0].clone();
        second.id = "two-second".into();
        p.themes.push(second);
    });
    let mine = || {
        let all = theme::all().into_iter().map(|f| f.theme.id);
        let mut mine: Vec<String> = all.filter(|id| id.starts_with("two-")).collect();
        mine.sort();
        mine
    };
    for id in mine() {
        drop(theme::remove(&id).unwrap());
    }
    theme::import(&both).unwrap();
    assert_eq!(mine(), ["two-first", "two-second"]);

    // Both taken away; the first for good, the second put back.
    let first = theme::remove("two-first").unwrap();
    let second = theme::remove("two-second").unwrap();
    assert!(mine().is_empty());
    drop(first);
    second.put_back().unwrap();
    assert_eq!(mine(), ["two-second"]);

    // The first alone again: its file's name is the other's.
    theme::import(&one).unwrap();
    assert_eq!(mine(), ["two-first", "two-second"]);
    for id in mine() {
        drop(theme::remove(&id).unwrap());
    }
}

/// The theme file `from` written again to `to`, its (first) theme changed
/// by `edit`.
fn rewritten(from: &Path, to: &Path, edit: impl Fn(&mut vanta_core::theme::Theme)) {
    rewritten_pack(from, to, |p| edit(&mut p.themes[0]));
}

/// The same, with all its themes.
fn rewritten_pack(from: &Path, to: &Path, edit: impl Fn(&mut vanta_core::theme::Pack)) {
    use std::io::{Read, Write};
    let mut from = zip::ZipArchive::new(std::fs::File::open(from).unwrap()).unwrap();
    let mut to = zip::ZipWriter::new(std::fs::File::create(to).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..from.len() {
        let mut entry = from.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "theme.json" {
            let mut p =
                vanta_core::theme::Pack::read(std::str::from_utf8(&bytes).unwrap()).unwrap();
            edit(&mut p);
            bytes = p.write().into_bytes();
        }
        to.start_file(name, options).unwrap();
        to.write_all(&bytes).unwrap();
    }
    to.finish().unwrap();
}
