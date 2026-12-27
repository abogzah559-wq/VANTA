//! The weather (`04` S3, `02` §12): Full beside his reference picture at
//! its pixel size, every style in both languages and modes, the pictures
//! of every condition by day and night, the popover and the editor; drawn
//! off the screen by the bar's own painters, from Open-Meteo's answer kept
//! in the tests' data, pinned ten minutes after it was read.
//!
//! `VANTA_SHOTS=<folder> cargo test -p vanta --test weather -- --ignored`
//!
//! Its width and its popover's opening run with the other tests.

#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta::home::{weather, weather_icons, weather_pop};
use vanta_core::weather::{self as model, Condition, Place, Style, Unit, Weather};
use vanta_ui::layout::{Direction, Rect};
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::{Context, Drawing};
use vanta_ui::window::{Window, WindowOptions};
use vanta_ui::Ui;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, GetWindowRect, SM_CYSCREEN};
use windows_numerics::{Vector2, Vector3};

const ANSWER: &str = include_str!("../../../crates/vanta-core/tests/data/open-meteo-forecast.json");
/// When the kept answer was read (its `current.time`), and the moment the
/// pictures show.
const READ: i64 = 1_797_319_800;
const NOW: i64 = READ + 600;
/// His reference's backdrop, read from its corners.
const HIS_BACK: [u8; 3] = [18, 24, 44];

/// The place the kept answer is for.
fn riyadh() -> Place {
    Place {
        name: "Riyadh".into(),
        region: "Riyadh Region, Saudi Arabia".into(),
        latitude: 24.71,
        longitude: 46.69,
        mine: false,
    }
}

/// The kept answer shows from now on; as his reference (26 °C, partly
/// cloudy, by day) when `reference`.
fn pin(reference: bool) {
    let mut f = model::parse_forecast(ANSWER, &riyadh(), READ).unwrap();
    if reference {
        f.now.celsius = 26.0;
        f.now.condition = Condition::PartlyCloudy;
        f.now.day = true;
    }
    weather::pin(Some((f, NOW)));
}

/// The weather on, in `style`, for the kept answer's place, in °C.
fn set(style: Style) {
    weather::set(|w| {
        *w = Weather {
            on: true,
            style,
            place: Some(riyadh()),
            unit: Unit::Celsius,
            ..Weather::default()
        };
    });
}

fn data_dir(name: &str) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: `r` is ours.
    unsafe { GetWindowRect(hwnd, &mut r) }.unwrap();
    r
}

/// The weather drawn `depth` DIP deep at `scale` pixels a DIP on `back`,
/// as the bar draws it; written as `<name>.bmp`.
#[allow(clippy::too_many_arguments)]
fn draw(
    ui: &Rc<Ui>,
    out: &str,
    name: &str,
    theme: Theme,
    rtl: bool,
    scale: f32,
    depth: f32,
    back: [u8; 3],
) {
    let direction = if rtl { Direction::Rtl } else { Direction::Ltr };
    let cx = Context::new(ui, theme, direction, scale).unwrap();
    let width = weather::width(&cx, depth);
    let window = Window::new(
        ui,
        &WindowOptions {
            title: "vanta weather picture",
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
    let root = window.root().Children().unwrap();
    root.InsertAtTop(&fill).unwrap();
    let holder = c.CreateContainerVisual().unwrap();
    // Faded as the bar shows it.
    if weather::faded() {
        holder.SetOpacity(weather::FADED).unwrap();
    }
    root.InsertAtTop(&holder).unwrap();
    let paint_cx = Rc::clone(&cx);
    let text = Drawing::new(
        &cx,
        &holder,
        (width, depth),
        Box::new(move |dc, size| weather::paint(&paint_cx, dc, size.Height)),
    )
    .unwrap();
    let picture = weather::picture_at(&cx, depth).map(|(x, y, size)| {
        let paint_cx = Rc::clone(&cx);
        let d = Drawing::new(
            &cx,
            &holder,
            (size, size),
            Box::new(move |dc, s| weather::paint_picture(&paint_cx, dc, s.Width)),
        )
        .unwrap();
        d.visual()
            .SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
            .unwrap();
        d
    });
    let glass = weather::glass(&cx, &holder, depth, vanta_ui::glass::Backdrop::Window).unwrap();
    ui.run_until(|| false, Duration::from_millis(400)).unwrap();
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    std::fs::write(format!("{out}/{name}.bmp"), image.bmp()).unwrap();
    eprintln!("{name}: {} x {} px", image.width, image.height);
    drop((glass, picture, text));
    window.close();
}

#[test]
#[ignore = "writes pictures; run by hand"]
fn weather_shots() {
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    data_dir("weather-data");
    let ui = Ui::new().unwrap();

    // His reference: 99 px deep (a 48-DIP bar at 99/48), Arabic words on
    // his taskbar, which runs left to right, Full, on his picture's
    // backdrop; then as VANTA lays it out in Arabic.
    pin(true);
    vanta::i18n::set_language("ar");
    set(Style::Full);
    draw(
        &ui,
        &out,
        "full-reference",
        Theme::Dark,
        false,
        99.0 / 48.0,
        48.0,
        HIS_BACK,
    );
    draw(
        &ui,
        &out,
        "full-reference-rtl",
        Theme::Dark,
        true,
        99.0 / 48.0,
        48.0,
        HIS_BACK,
    );

    // Every style, both languages and modes, at twice this laptop's bar;
    // then a reading over an hour old, and none.
    for (lang, rtl) in [("en", false), ("ar", true)] {
        vanta::i18n::set_language(lang);
        for (theme, mode, back) in [
            (Theme::Dark, "dark", [28, 28, 28]),
            (Theme::Light, "light", [238, 238, 238]),
        ] {
            for style in [Style::Full, Style::Compact, Style::Text, Style::Icon] {
                set(style);
                let name = format!("{style:?}-{lang}-{mode}").to_lowercase();
                draw(&ui, &out, &name, theme, rtl, 2.0, 48.0, back);
            }
            set(Style::Full);
            let f = model::parse_forecast(ANSWER, &riyadh(), READ).unwrap();
            weather::pin(Some((f, READ + model::USABLE as i64 + 60)));
            draw(
                &ui,
                &out,
                &format!("gone-{lang}-{mode}"),
                theme,
                rtl,
                2.0,
                48.0,
                back,
            );
            weather::set(|w| w.place = None);
            draw(
                &ui,
                &out,
                &format!("nowhere-{lang}-{mode}"),
                theme,
                rtl,
                2.0,
                48.0,
                back,
            );
            pin(true);
        }
    }
    vanta::i18n::set_language("en");
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// Every condition by day (top row) and night (bottom), 48 DIP each at
/// twice this laptop's scale, on a dark and a light bar.
#[test]
#[ignore = "writes pictures; run by hand"]
fn weather_picture_shots() {
    const SIZE: f32 = 48.0;
    const ROOM: f32 = 64.0;
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (theme, mode, back) in [
        (Theme::Dark, "dark", [28u8, 28, 28]),
        (Theme::Light, "light", [238, 238, 238]),
    ] {
        let cx = Context::new(&ui, theme, Direction::Ltr, 2.0).unwrap();
        let size = (ROOM * Condition::ALL.len() as f32, ROOM * 2.0);
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta weather pictures",
                size,
                position: Some(common::offscreen()),
                quiet: true,
                theme,
                title_bar: None,
                scale: Some(2.0),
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
        fill.SetSize(Vector2 {
            X: size.0,
            Y: size.1,
        })
        .unwrap();
        let root = window.root().Children().unwrap();
        root.InsertAtTop(&fill).unwrap();
        let holder = c.CreateContainerVisual().unwrap();
        root.InsertAtTop(&holder).unwrap();
        let light = theme == Theme::Light;
        let sheet = Drawing::new(
            &cx,
            &holder,
            size,
            Box::new(move |dc, _| {
                let inset = (ROOM - SIZE) / 2.0;
                for (i, condition) in Condition::ALL.into_iter().enumerate() {
                    for (row, day) in [(0.0, true), (1.0, false)] {
                        let at = (ROOM * i as f32 + inset, ROOM * row + inset);
                        weather_icons::paint(dc, condition, day, light, at, SIZE)?;
                    }
                }
                Ok(())
            }),
        )
        .unwrap();
        ui.run_until(|| false, Duration::from_millis(400)).unwrap();
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{out}/pictures-{mode}.bmp"), image.bmp()).unwrap();
        drop(sheet);
        window.close();
    }
}

/// The popover over a weather 120 DIP wide at 100 DIP along a bar near
/// the screen's foot, in each language and mode, as the screen shows it
/// (`popover-<lang>-<mode>`), over a plain backdrop of the test's own
/// (its glass shows what is behind it: nothing of the screen's); then
/// with no reading, the last 4 h old (`popover-none-<lang>`).
#[test]
#[ignore = "writes pictures; run by hand"]
fn weather_popover_shots() {
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    data_dir("weather-popover-data");
    let ui = Ui::new().unwrap();
    pin(false);
    set(Style::Full);
    for lang in ["en", "ar"] {
        vanta::i18n::set_language(lang);
        for (theme, mode, back) in [
            (Theme::Dark, "dark", [32u8, 40, 64]),
            (Theme::Light, "light", [214, 222, 236]),
        ] {
            let bar = bar_window(&ui, true);
            let backdrop = backdrop_window(&ui, &bar, back);
            let _ends = Ends;
            let at = Rect::new(100.0, 0.0, 120.0, 48.0);
            weather_pop::toggle_in(&bar, at, theme);
            rest(&ui);
            let popup = weather_pop::popup_window().expect("its window");
            let image = grab(rect_of(popup.visual_hwnd().unwrap()));
            std::fs::write(format!("{out}/popover-{lang}-{mode}.bmp"), image.bmp()).unwrap();
            weather_pop::end();
            rest(&ui);
            backdrop.close();
            bar.close();
        }
    }
    let f = model::parse_forecast(ANSWER, &riyadh(), READ).unwrap();
    weather::pin(Some((f, READ + 4 * 3600)));
    for lang in ["en", "ar"] {
        vanta::i18n::set_language(lang);
        let bar = bar_window(&ui, true);
        let backdrop = backdrop_window(&ui, &bar, [32, 40, 64]);
        let _ends = Ends;
        weather_pop::toggle_in(&bar, Rect::new(100.0, 0.0, 120.0, 48.0), Theme::Dark);
        rest(&ui);
        let popup = weather_pop::popup_window().expect("its window");
        let image = grab(rect_of(popup.visual_hwnd().unwrap()));
        std::fs::write(format!("{out}/popover-none-{lang}.bmp"), image.bmp()).unwrap();
        weather_pop::end();
        rest(&ui);
        backdrop.close();
        bar.close();
    }
    vanta::i18n::set_language("en");
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// The editor (Aesthetics → Weather) in each look, at each group's last
/// row, with places found listed under the search
/// (`editor-<group>-<look>`).
#[test]
#[ignore = "writes pictures; run by hand"]
fn weather_editor_shots() {
    use vanta::home::settings::{Place as PagePlace, SettingsWindow};
    const LOOKS: [(bool, &str); 4] = [
        (false, "en-dark"),
        (true, "ar-dark"),
        (false, "en-light"),
        (true, "ar-light"),
    ];
    const GROUPS: [(&str, &str); 4] = [
        ("City", "weather"),
        ("Temperature size", "found"),
        ("Condition colour", "text"),
        ("Plate corners", "plate"),
    ];
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    data_dir("weather-editor-data");
    let ui = Ui::new().unwrap();
    pin(true);
    set(Style::Full);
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
            PagePlace {
                page: vanta::home::pages::aesthetics(),
                collapsed: false,
            },
            vanta::home::aesthetics::content(),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        rest(&ui);
        let found = vec![
            riyadh(),
            Place {
                name: "Riyadh".into(),
                region: "Northern Province, Sierra Leone".into(),
                latitude: 8.95,
                longitude: -11.37,
                mine: false,
            },
        ];
        vanta::home::aesthetics_weather::found("Riyadh", found).unwrap();
        for (row, group) in GROUPS {
            // The weather's rows come after the clock's of the same name
            // (its plate's).
            let spot = s
                .with_index(|i| i.find(row).into_iter().max())
                .unwrap_or_else(|| panic!("{row} on the page"));
            s.jump(spot).unwrap();
            rest(&ui);
            let image = common::capture(window.hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{out}/editor-{group}-{look}.bmp"), image.bmp()).unwrap();
        }
        drop(s);
        window.close();
    }
    vanta::i18n::set_language("en");
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// The screen's `r` as it shows now, physical pixels.
fn grab(r: RECT) -> common::Image {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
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
        BitBlt(
            dc,
            0,
            0,
            width,
            height,
            Some(screen),
            r.left,
            r.top,
            SRCCOPY | CAPTUREBLT,
        )
        .unwrap();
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
    }
}

fn rest(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
        .unwrap();
    ui.run_until(|| false, Duration::from_millis(300)).unwrap();
}

/// The popover's host goes when the test ends, passed or not: left to the
/// thread's end, its window would go after the UI's own.
struct Ends;

impl Drop for Ends {
    fn drop(&mut self) {
        weather_pop::end();
    }
}

/// A window standing for a bar 48 DIP deep: off the screen for pictures,
/// or `on_screen` near the main screen's foot, where the popover opens over
/// it as over the bar (off the screen, Windows keeps it on one).
fn bar_window(ui: &Rc<Ui>, on_screen: bool) -> Window {
    let position = if on_screen {
        // SAFETY: a plain query.
        let high = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (200, high - 200)
    } else {
        common::offscreen()
    };
    Window::new(
        ui,
        &WindowOptions {
            title: "vanta weather bar",
            size: (400.0, 48.0),
            position: Some(position),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap()
}

/// A plain window filled with `back` over the room above `bar` where the
/// popover opens, under it.
fn backdrop_window(ui: &Rc<Ui>, bar: &Window, back: [u8; 3]) -> Window {
    let b = rect_of(bar.hwnd().unwrap());
    let s = bar.scale();
    let (w, h) = (800.0, 680.0);
    let window = Window::new(
        ui,
        &WindowOptions {
            title: "vanta weather backdrop",
            size: (w, h),
            position: Some((b.left - (200.0 * s) as i32, b.top - (h * s) as i32)),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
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
    fill.SetSize(Vector2 { X: w, Y: h }).unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&fill)
        .unwrap();
    rest(ui);
    window
}

/// What each number and colour of the editor changes in the drawing,
/// beside the same weather with the first values.
#[test]
fn every_number_of_the_editor_is_in_the_drawing() {
    use vanta::home::clock_face::Mark;
    use vanta_core::bar_look::Glass;
    use vanta_core::clock::Plate;
    let _only = common::exclusive();
    data_dir("weather-numbers");
    vanta::i18n::set_language("en");
    pin(true);
    let ui = Ui::new().unwrap();
    let cx = Context::new(&ui, Theme::Dark, Direction::Ltr, 1.0).unwrap();
    let plain = Weather {
        on: true,
        style: Style::Full,
        place: Some(riyadh()),
        unit: Unit::Celsius,
        plate: Plate::Glass(Glass::Solid),
        ..Weather::default()
    };
    let draw = |w: &Weather| weather::as_if(w, || weather::lay(&cx, 48.0));
    // The temperature's and the condition's size and colour.
    let texts = |l: &weather::Laid| -> Vec<(f32, [u8; 3])> {
        let one = |m: &Mark| match m {
            Mark::Text { ty, rgb, .. } => Some((ty.size, *rgb)),
            _ => None,
        };
        l.drawn.marks.iter().filter_map(one).collect()
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let first = draw(&plain);
    let was = texts(&first);
    assert_eq!(was.len(), 2);
    let picture = |l: &weather::Laid| l.picture.expect("a picture").2;

    let large = draw(&Weather {
        size: 130,
        ..plain.clone()
    });
    assert!(near(texts(&large)[0].0, was[0].0 * 1.3) && near(texts(&large)[1].0, was[1].0));
    assert!(near(picture(&large), picture(&first) * 1.3));
    let words = draw(&Weather {
        words_size: 80,
        ..plain.clone()
    });
    assert!(near(texts(&words)[0].0, was[0].0) && near(texts(&words)[1].0, was[1].0 * 0.8));
    let coloured = draw(&Weather {
        temperature_colour: Some([200, 30, 40]),
        words_colour: Some([30, 160, 70]),
        ..plain.clone()
    });
    assert_eq!(texts(&coloured)[0].1, [200, 30, 40]);
    assert_eq!(texts(&coloured)[1].1, [30, 160, 70]);
    assert!(was.iter().all(|t| t.1 == was[0].1), "the bar's own colour");

    let (_, _, _, tall, r) = first.drawn.plate.expect("a plate");
    let roomy = draw(&Weather {
        plate_padding: plain.plate_padding + 2,
        ..plain.clone()
    });
    let room = roomy.drawn.plate.expect("a plate").3;
    // As far as the bar lets it.
    assert!(near(room, (tall + 4.0).min(42.0)), "{tall} {room}");
    assert!(room > tall);
    let sharp = draw(&Weather {
        plate_radius: 0,
        ..plain.clone()
    });
    assert!(near(sharp.drawn.plate.expect("a plate").4, 0.0) && r > 0.0);
    let none = draw(&Weather {
        plate: Plate::None,
        ..plain.clone()
    });
    assert!(none.drawn.plate.is_none());
    let clock = weather::as_clock(&Weather {
        plate_colour: Some([12, 34, 56]),
        ..plain
    });
    let fill = vanta::home::clock_face::plate_fill(&clock, true);
    assert_eq!(fill.0, [12, 34, 56]);
    weather::pin(None);
}

/// Every style is a whole number of pixels wide at the scales Windows
/// offers: the bar lays out on whole pixels (the clock's rule, S2).
#[test]
fn a_weather_is_whole_pixels_wide() {
    data_dir("weather-width-data");
    let ui = Ui::new().unwrap();
    pin(true);
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
        let cx = Context::new(&ui, Theme::Dark, Direction::Ltr, scale).unwrap();
        for style in [Style::Full, Style::Compact, Style::Text, Style::Icon] {
            set(style);
            let px = weather::width(&cx, 48.0) * scale;
            assert!(
                (px - px.round()).abs() < 0.01,
                "{style:?} at {scale}: {px} px"
            );
        }
    }
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// A click on the weather opens the popover over it, in its middle and
/// past the bar's inner side; a second click closes it.
#[test]
fn the_popover_opens_over_the_weather_and_closes_again() {
    let _only = common::exclusive();
    data_dir("weather-popover-test-data");
    let ui = Ui::new().unwrap();
    pin(false);
    set(Style::Full);
    let bar = bar_window(&ui, true);
    let _ends = Ends;
    rest(&ui);
    let at = Rect::new(100.0, 0.0, 120.0, 48.0);
    weather_pop::toggle(&bar, at);
    rest(&ui);
    assert!(weather_pop::is_open(), "a click left it closed");
    let popup = weather_pop::popup_window().expect("its window");
    let r = rect_of(popup.hwnd().unwrap());
    let b = rect_of(bar.hwnd().unwrap());
    let s = bar.scale();
    let middle = b.left + ((at.x + at.w / 2.0) * s).round() as i32;
    assert!(
        ((r.left + r.right) / 2 - middle).abs() <= 1,
        "its middle at {}, the weather's {middle}",
        (r.left + r.right) / 2
    );
    assert!(
        r.bottom <= b.top || r.top >= b.bottom,
        "it covers the bar: {r:?} over {b:?}"
    );
    weather_pop::toggle(&bar, at);
    rest(&ui);
    assert!(!weather_pop::is_open(), "a second click left it open");
    weather_pop::end();
    bar.close();
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// Full in each font and weight that could be his picture's (Windows'
/// own weather), at its size, for the gate's measure
/// (`full-<font>-<weight>`).
#[test]
#[ignore = "writes pictures; run by hand"]
fn full_candidates() {
    use vanta_core::clock::{Font, Weight};
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    data_dir("weather-candidates-data");
    let ui = Ui::new().unwrap();
    pin(true);
    vanta::i18n::set_language("ar");
    for (family, short) in [
        ("Bahnschrift", "bahnschrift"),
        ("Segoe UI", "segoe"),
        ("Segoe UI Variable Text", "segoe-text"),
        ("Segoe UI Variable Display", "segoe-display"),
    ] {
        for (weight, w) in [(Weight::Regular, "400"), (Weight::Light, "300")] {
            set(Style::Full);
            weather::set(|s| {
                s.font = Font::Installed(family.to_owned());
                s.weight = weight;
            });
            let name = format!("full-{short}-{w}");
            draw(
                &ui,
                &out,
                &name,
                Theme::Dark,
                false,
                99.0 / 48.0,
                48.0,
                HIS_BACK,
            );
        }
    }
    vanta::i18n::set_language("en");
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
}

/// In Arabic the picture leads at the right and both lines end at its
/// side: mirrored twice, they had started there and ended away from it.
#[test]
fn arabic_lines_end_at_the_picture() {
    use vanta::home::clock_face::{measurer, Mark};
    let _only = common::exclusive();
    data_dir("weather-arabic-data");
    let ui = Ui::new().unwrap();
    pin(true);
    vanta::i18n::set_language("ar");
    set(Style::Full);
    let cx = Context::new(&ui, Theme::Dark, Direction::Rtl, 1.0).unwrap();
    let laid = weather::lay(&cx, 48.0);
    let (picture, _, _) = laid.picture.expect("Full has a picture");
    let measure = measurer(
        &weather::as_clock(&weather::settings()),
        Rc::clone(&cx.text),
        true,
    );
    let ends: Vec<f32> = laid
        .drawn
        .marks
        .iter()
        .filter_map(|m| match m {
            Mark::Text { text, x, ty, .. } => Some(x + measure(text, *ty).width),
            _ => None,
        })
        .collect();
    vanta::i18n::set_language("en");
    weather::pin(None);
    weather::set(|w| *w = Weather::default());
    assert_eq!(ends.len(), 2, "the temperature and the condition");
    assert!(
        (ends[0] - ends[1]).abs() < 0.5,
        "the lines end at {ends:?}, not together"
    );
    assert!(
        ends[0] < picture && picture - ends[0] < 16.0,
        "the lines end at {ends:?}, the picture starts at {picture}"
    );
}

/// The whole path on this machine, against Open-Meteo itself: a city
/// found by its name in each language, its forecast read, kept in the data
/// folder and drawn; the popover opened over a bar on the screen
/// (`live-<lang>.bmp`, `live-popover-<lang>.bmp`).
#[test]
#[ignore = "asks Open-Meteo; run by hand"]
fn weather_live() {
    let out = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    data_dir("weather-live-data");
    let ui = Ui::new().unwrap();
    weather::start(&ui);
    // Someone shows it: the refresh runs.
    let heard = weather::listen(|| true);
    // Read afresh once; the second place is the same spot, its reading
    // the first's.
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("weather-live-data")
        .join("weather.json");
    let _ = std::fs::remove_file(&path);
    for (lang, query, rtl) in [("en", "Riyadh", false), ("ar", "الرياض", true)] {
        vanta::i18n::set_language(lang);
        let found = Rc::new(std::cell::RefCell::new(None));
        let into = Rc::clone(&found);
        weather::search(query, move |r| *into.borrow_mut() = Some(r));
        let seen = Rc::clone(&found);
        ui.run_until(move || seen.borrow().is_some(), Duration::from_secs(20))
            .unwrap();
        let places = found
            .borrow_mut()
            .take()
            .expect("an answer in 20 s")
            .expect("places");
        let place = places.first().expect("one place at least").clone();
        println!(
            "{lang}: {} places; first {} ({})",
            places.len(),
            place.name,
            place.region
        );
        assert!((place.latitude - 24.7).abs() < 0.5 && (place.longitude - 46.7).abs() < 0.5);
        weather::set(|w| {
            *w = Weather {
                on: true,
                style: Style::Full,
                place: Some(place.clone()),
                unit: Unit::Celsius,
                ..Weather::default()
            };
        });
        let spot = place.spot();
        let kept = path.clone();
        ui.run_until(
            move || kept.exists() && weather::reading().is_some_and(|f| f.spot == spot),
            Duration::from_secs(20),
        )
        .unwrap();
        let f = weather::reading().expect("a reading in 20 s");
        let hours = f.next_hours(weather::unix_now());
        println!(
            "{lang}: now {}°C {:?}, {} hours, {} days, read {}",
            f.now.celsius,
            f.now.condition,
            hours.len(),
            f.days.len(),
            weather::here(f.read)
        );
        assert!((-40.0..60.0).contains(&f.now.celsius));
        assert_eq!(hours.len(), model::HOURS);
        assert_eq!(f.days.len(), 7);
        assert!(path.exists(), "the reading kept in the data folder");
        draw(
            &ui,
            &out,
            &format!("live-{lang}"),
            Theme::Dark,
            rtl,
            2.0,
            48.0,
            [32, 32, 32],
        );
        let bar = bar_window(&ui, true);
        let _ends = Ends;
        weather_pop::toggle_in(&bar, Rect::new(100.0, 0.0, 120.0, 48.0), Theme::Dark);
        rest(&ui);
        let popup = weather_pop::popup_window().expect("its window");
        let image = grab(rect_of(popup.visual_hwnd().unwrap()));
        std::fs::write(format!("{out}/live-popover-{lang}.bmp"), image.bmp()).unwrap();
        weather_pop::end();
        rest(&ui);
        bar.close();
    }
    weather::forget(heard);
    vanta::i18n::set_language("en");
    weather::set(|w| *w = Weather::default());
}
