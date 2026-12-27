//! The clock's pictures (`04` S2, `02` §12): each face beside his two
//! reference pictures at their pixel size, and every face in both
//! languages and modes. Drawn in windows off the screen by the bars' own
//! painter, at a time pinned to the reference's.
//!
//! `VANTA_SHOTS=<folder> cargo test -p vanta --test clock -- --ignored`

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta::home::clock;
use vanta_core::clock::{AmPm, Clock, DateForm, Face, Hours, Now};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::{Context, Drawing};
use vanta_ui::window::{Window, WindowOptions};
use vanta_ui::Ui;
use windows_numerics::Vector2;

/// His Large picture's moment: Saturday 6 December 2025, 17:23 (15
/// Jumada al-Akhirah 1447).
const SATURDAY: Now = Now {
    hour: 17,
    minute: 23,
    second: 0,
    weekday: 5,
    day: 6,
    month: 12,
    year: 2025,
    hijri: Some((15, 6, 1447)),
};

/// One face drawn `depth` DIP deep at `scale` pixels a DIP, on `back`,
/// its screen edge on the left (`outer_left`) or right; written as
/// `<name>.bmp`.
#[allow(clippy::too_many_arguments)]
fn draw(
    ui: &Rc<Ui>,
    out: &str,
    name: &str,
    theme: Theme,
    rtl: bool,
    scale: f32,
    depth: f32,
    outer_left: bool,
    back: [u8; 3],
) {
    let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
    let cx = Context::new(ui, theme, direction, scale).unwrap();
    let width = clock::width(&cx, depth);
    let window = Window::new(
        ui,
        &WindowOptions {
            title: "vanta clock picture",
            size: (width, depth),
            position: Some(common::offscreen()),
            quiet: true,
            theme,
            title_bar: None,
            scale: Some(scale),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let c = ui.compositor();
    let fill = c.CreateSpriteVisual().unwrap();
    let colour = windows::UI::Color {
        A: 255,
        R: back[0],
        G: back[1],
        B: back[2],
    };
    fill.SetBrush(&c.CreateColorBrushWithColor(colour).unwrap())
        .unwrap();
    fill.SetSize(Vector2 { X: width, Y: depth }).unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&fill)
        .unwrap();
    let holder = c.CreateContainerVisual().unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&holder)
        .unwrap();
    let paint_cx = Rc::clone(&cx);
    let drawing = Drawing::new(
        &cx,
        &holder,
        (width, depth),
        Box::new(move |dc, size| clock::paint(&paint_cx, dc, size.Height, outer_left)),
    )
    .unwrap();
    let glass = clock::glass(
        &cx,
        &holder,
        depth,
        outer_left,
        vanta_ui::glass::Backdrop::Window,
        drawing.visual(),
    )
    .unwrap();
    ui.run_until(|| false, Duration::from_millis(400)).unwrap();
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    std::fs::write(format!("{out}/{name}.bmp"), image.bmp()).unwrap();
    eprintln!("{name}: {} x {} px", image.width, image.height);
    drop(glass);
    drop(drawing);
    window.close();
}

#[test]
#[ignore = "writes pictures; run by hand"]
fn clock_shots() {
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("clock-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let ui = Ui::new().unwrap();
    clock::pin(Some(SATURDAY));

    // His Large picture: 88 px deep, Arabic, 24 hours, the bar on the
    // right (the screen's edge there), on its near-black glass.
    vanta::i18n::set_language("ar");
    clock::set(|c| {
        *c = Clock {
            hours: Hours::H24,
            ..Clock::default()
        };
    });
    draw(
        &ui,
        &out,
        "large-reference",
        Theme::Dark,
        true,
        88.0 / 48.0,
        48.0,
        false,
        [6, 8, 11],
    );

    // His flip picture: 11:45 PM, no date, the cards as large as his
    // (256 px: 34 DIP at 256/34 pixels a DIP), on black.
    vanta::i18n::set_language("en");
    clock::pin(Some(Now {
        hour: 23,
        minute: 45,
        ..SATURDAY
    }));
    clock::set(|c| {
        *c = Clock {
            face: Face::Flip,
            hours: Hours::H12,
            ampm: AmPm::Small,
            date: DateForm::Hidden,
            ..Clock::default()
        };
    });
    draw(
        &ui,
        &out,
        "flip-reference",
        Theme::Dark,
        false,
        256.0 / 34.0,
        48.0,
        false,
        [0, 0, 0],
    );

    // Every face, both languages and modes, at twice this laptop's bar.
    clock::pin(Some(SATURDAY));
    for (lang, rtl) in [("en", false), ("ar", true)] {
        vanta::i18n::set_language(lang);
        for (theme, mode, back) in [
            (Theme::Dark, "dark", [28, 28, 28]),
            (Theme::Light, "light", [238, 238, 238]),
        ] {
            for face in Face::ALL {
                clock::set(|c| {
                    *c = Clock {
                        face,
                        ..Clock::default()
                    };
                });
                let name = format!("{face:?}-{lang}-{mode}").to_lowercase();
                draw(&ui, &out, &name, theme, rtl, 2.0, 48.0, rtl, back);
            }
        }
    }
    clock::pin(None);
    clock::set(|c| *c = Clock::default());
}

/// Large in each font and weight that could be his picture's, at its
/// size, for the gate's measure (`large-<font>-<weight>`).
#[test]
#[ignore = "writes pictures; run by hand"]
fn large_candidates() {
    use vanta_core::clock::{Font, Weight};
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("clock-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let ui = Ui::new().unwrap();
    clock::pin(Some(SATURDAY));
    vanta::i18n::set_language("ar");
    for (family, short) in [
        ("Bahnschrift", "bahnschrift"),
        ("Segoe UI Variable Display", "segoe"),
    ] {
        for (weight, w) in [
            (Weight::Light, "300"),
            (Weight::Regular, "400"),
            (Weight::Auto, "auto"),
        ] {
            clock::set(|c| {
                *c = Clock {
                    hours: Hours::H24,
                    font: Font::Installed(family.to_owned()),
                    weight,
                    ..Clock::default()
                };
            });
            let name = format!("large-{short}-{w}");
            draw(
                &ui,
                &out,
                &name,
                Theme::Dark,
                true,
                88.0 / 48.0,
                48.0,
                false,
                [6, 8, 11],
            );
        }
    }
    clock::pin(None);
    clock::set(|c| *c = Clock::default());
}

/// The editor (Aesthetics → Clock) in each look, scrolled down to each
/// group's last rows (`editor-<group>-<look>`; a jump shows its row at the
/// view's foot), the bar's clock on with the Large face.
#[test]
#[ignore = "writes pictures; run by hand"]
fn clock_editor_shots() {
    use vanta::home::settings::{Place, SettingsWindow};
    const LOOKS: [(bool, &str); 4] = [
        (false, "en-dark"),
        (true, "ar-dark"),
        (false, "en-light"),
        (true, "ar-light"),
    ];
    const GROUPS: [(&str, &str); 7] = [
        ("Without the VANTA bar", "clock"),
        ("Time size", "time-1"),
        ("Time colour", "time-2"),
        ("Custom format", "date-1"),
        ("Date colour", "date-2"),
        ("Rounded ends", "bar"),
        ("Plate corners", "plate"),
    ];
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("clock-editor-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let ui = Ui::new().unwrap();
    clock::pin(Some(SATURDAY));
    clock::set(|c| *c = Clock::default());
    for (arabic, look) in LOOKS {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let theme = if look.ends_with("light") {
            Theme::Light
        } else {
            Theme::Dark
        };
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = SettingsWindow::new(
            &ui,
            theme,
            direction,
            Some(common::offscreen()),
            Place {
                page: vanta::home::pages::aesthetics(),
                collapsed: false,
            },
            vanta::home::aesthetics::content(),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        let rest = || {
            let motion = Rc::clone(ui.motion());
            ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
                .unwrap();
            ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        };
        rest();
        for (row, group) in GROUPS {
            let spot = s
                .with_index(|i| i.named(row, "Aesthetics"))
                .unwrap_or_else(|| panic!("{row} on the page"));
            s.jump(spot).unwrap();
            rest();
            let image = common::capture(window.hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{out}/editor-{group}-{look}.bmp"), image.bmp()).unwrap();
        }
        drop(s);
        window.close();
    }
    vanta::i18n::set_language("en");
    clock::pin(None);
}

/// Every face is a whole number of pixels wide at the scales Windows
/// offers: the bar lays out on whole pixels, and a clock ending inside one
/// stood a pixel past the screen's edge when docked (Large on 6 December
/// at 125 %: 143 DIP, 178.75 px).
#[test]
fn a_clock_is_whole_pixels_wide() {
    use vanta_core::clock::Face;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("clock-width-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let ui = Ui::new().unwrap();
    clock::pin(Some(SATURDAY));
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let cx = Context::new(&ui, Theme::Dark, Direction::Ltr, scale).unwrap();
        for face in Face::ALL {
            clock::set(|c| {
                *c = Clock {
                    face,
                    ..Clock::default()
                };
            });
            let px = clock::width(&cx, 48.0) * scale;
            assert!(
                (px - px.round()).abs() < 0.01,
                "{face:?} at {scale}: {px} px"
            );
        }
    }
    clock::pin(None);
    clock::set(|c| *c = Clock::default());
}
