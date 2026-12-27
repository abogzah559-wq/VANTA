//! The performance overlay (`04` S5) on this computer's screen: turned on,
//! its plate is a window of exactly its size, on top, never activated,
//! that the pointer passes through (with the island off: the island's
//! test has the pointer open it), painted with the readings it was asked
//! for; turned off by the Overview's switch or the shortcut, it goes and
//! the setting is saved.
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_numerics::{Vector2, Vector3};

use vanta::home::overlay;
use vanta::home::settings::no_options;
use vanta::home::App;
use vanta_core::bar_look::Glass;
use vanta_core::overlay::{Metric, Overlay, Place, Template};
use vanta_ui::glass::State;
use vanta_ui::tokens::Theme;
use vanta_ui::window::{Window, WindowOptions};
use windows::Win32::Foundation::{LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
    GetMonitorInfoW, MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, PostMessageW,
    SetWindowPos, WindowFromPoint, GWL_EXSTYLE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_NOSIZE, WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

/// The overlay's data folder, its settings as `o` (on, the island off).
fn data(o: Overlay) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("overlay-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let mut s = vanta_core::settings::load_settings(&dir);
    s.overlay_enabled = true;
    s.island_enabled = false;
    s.overlay = o;
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    dir
}

fn turn_until(app: &App, limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let at = Instant::now();
    while !done() {
        if at.elapsed() > limit {
            return false;
        }
        app.turn(Duration::from_millis(10)).unwrap();
    }
    true
}

/// The settings window goes while the overlay keeps the UI: what its pages
/// were drawn with goes back to Windows then, and again once the compositor
/// has let go of them. Kept, it was 9 MB, more after some rounds.
#[test]
fn the_settings_windows_memory_goes_while_the_overlay_stays() {
    let _only = common::exclusive();
    let _data = data(Overlay {
        template: Template::Island,
        place: Place::Top,
        metrics: vec![Metric::Cpu],
        ..Overlay::default()
    });
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let hwnd = app.settings().unwrap().window().hwnd();
    let ui = app.ui().unwrap();
    turn_until(&app, Duration::from_millis(300), || false);
    let before = ui.device().trims();
    let texts = || ui.text().unwrap().kept();
    assert!(texts() > 20, "the page's texts: {}", texts());
    // SAFETY: a message to a window of this thread.
    unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
    assert!(
        turn_until(&app, Duration::from_secs(5), || app.settings().is_none()),
        "the window stays"
    );
    assert_eq!(ui.device().trims(), before + 1);
    assert!(
        turn_until(&app, Duration::from_secs(5), || ui.device().trims()
            == before + 2),
        "not again"
    );
    assert!(texts() < 10, "{} texts kept for reuse", texts());
    app.quit();
    app.end();
}

#[test]
fn the_plate_is_a_window_of_its_size_that_the_pointer_passes_through() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data(Overlay {
        template: Template::Island,
        place: Place::Top,
        metrics: vec![Metric::Cpu, Metric::Ram],
        ..Overlay::default()
    });
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    // The processor's share needs two readings: its cell comes with the
    // second, a second later, and the plate grows to take it.
    let labels = || -> Vec<String> { overlay::painted().into_iter().map(|c| c.label).collect() };
    assert!(
        turn_until(&app, Duration::from_secs(5), || labels() == ["CPU", "RAM"]),
        "{:?}",
        labels()
    );
    // Still, the window is the plate.
    turn_until(&app, Duration::from_secs(2), || false);
    let window = overlay::window().unwrap();
    let hwnd = window.hwnd().unwrap();
    // SAFETY: plain queries of a window of this thread.
    let (ex, rect, dpi, screen) = unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).unwrap();
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        (ex, r, GetDpiForWindow(hwnd), mi.rcMonitor)
    };
    for style in [
        WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TOPMOST,
        WS_EX_NOACTIVATE,
        WS_EX_TRANSPARENT,
        WS_EX_LAYERED,
        WS_EX_TOOLWINDOW,
    ] {
        assert_eq!(ex & style.0, style.0, "style {:#x}", style.0);
    }
    // The island stands 6 DIP from the top, in the middle.
    let scale = dpi as f32 / 96.0;
    assert_eq!(rect.top - screen.top, (6.0 * scale).round() as i32);
    assert!(((rect.left - screen.left) - (screen.right - rect.right)).abs() <= 1);
    // The plate hugs its text: 5 DIP above and below the ink, so less than
    // a line and a half high; the readings asked for.
    let high = (rect.bottom - rect.top) as f32 / scale;
    assert!((14.0..30.0).contains(&high), "{high} DIP high");
    // The pointer passes through it to what is under it.
    let centre = POINT {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    };
    // SAFETY: a plain query.
    let under = unsafe { WindowFromPoint(centre) };
    assert_ne!(under, hwnd);

    // Kept out of recordings, or let in again, while it shows.
    let hidden = || {
        let mut how = 0;
        // SAFETY: a plain query of a window of this thread.
        unsafe { GetWindowDisplayAffinity(hwnd, &mut how) }.unwrap();
        how == WDA_EXCLUDEFROMCAPTURE.0
    };
    for keep_out in [true, false] {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.overlay.hidden_from_capture = keep_out;
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        app.follow_overlay();
        assert!(
            turn_until(&app, Duration::from_secs(3), || hidden() == keep_out),
            "hidden from capture: {keep_out}"
        );
    }

    // The Overview's switch turns it off, and that is saved.
    app.set_overlay(false).unwrap();
    assert!(overlay::window().is_none());
    assert!(!vanta_core::settings::load_settings(&dir).overlay_enabled);
    // The shortcut turns it on again (no game holds the pointer).
    overlay::shortcut();
    assert!(vanta_core::settings::load_settings(&dir).overlay_enabled);
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "not back"
    );
    overlay::shortcut();
    assert!(overlay::window().is_none());
    app.end();
}

// ------------------------------------------------------------ the gate's pictures

/// "Only in games": no plate while no game plays, the plate while one
/// does; turned off, it is there again without one.
#[test]
fn only_in_games_the_plate_waits_for_one() {
    let _only = common::exclusive();
    // The frame service of the lab, which does not run: never the user's.
    std::env::set_var("VANTA_FPS_INSTANCE", "lab");
    let only = |in_games_only| {
        data(Overlay {
            template: Template::Island,
            place: Place::Top,
            metrics: vec![Metric::Ram],
            in_games_only,
            ..Overlay::default()
        })
    };
    let dir = only(true);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    let shown = || overlay::window().is_some_and(|w| w.visible());
    let read = || overlay::readings().is_some();
    assert!(turn_until(&app, Duration::from_secs(10), read));
    turn_until(&app, Duration::from_millis(1500), || false);
    assert!(!shown(), "no game plays");
    overlay::pretend_game(Some("a-game.exe"));
    assert!(turn_until(&app, Duration::from_secs(3), shown), "in a game");
    overlay::pretend_game(None);
    assert!(
        turn_until(&app, Duration::from_secs(3), || !shown()),
        "the game ended"
    );
    only(false);
    app.follow_overlay();
    assert!(turn_until(&app, Duration::from_secs(3), shown), "always");
    let _ = dir;
    app.end();
}

fn rect(hwnd: windows::Win32::Foundation::HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
    r
}

/// A window of the test's own over `r` (physical pixels) and `m` round it,
/// right under the plate (and so on top of every other window), in four
/// upright stripes: light, blue, orange, dark, for glass to show what is
/// behind it.
fn backdrop(app: &App, r: RECT, m: i32) -> Window {
    let plate = overlay::window().unwrap().hwnd().unwrap();
    let ui = app.ui().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta overlay backdrop",
            size: (
                (r.right - r.left + 2 * m) as f32,
                (r.bottom - r.top + 2 * m) as f32,
            ),
            position: Some((r.left - m, r.top - m)),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: Some(1.0),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let c = ui.compositor();
    let (w, h) = (
        (r.right - r.left + 2 * m) as f32,
        (r.bottom - r.top + 2 * m) as f32,
    );
    let stripes = [(240, 240, 240), (48, 96, 192), (224, 160, 48), (24, 24, 24)];
    for (i, (red, g, b)) in stripes.into_iter().enumerate() {
        let fill = c.CreateSpriteVisual().unwrap();
        let colour = windows::UI::Color {
            A: 255,
            R: red,
            G: g,
            B: b,
        };
        fill.SetBrush(&c.CreateColorBrushWithColor(colour).unwrap())
            .unwrap();
        fill.SetSize(Vector2 { X: w / 4.0, Y: h }).unwrap();
        fill.SetOffset(Vector3 {
            X: i as f32 * w / 4.0,
            Y: 0.0,
            Z: 0.0,
        })
        .unwrap();
        window
            .root()
            .Children()
            .unwrap()
            .InsertAtTop(&fill)
            .unwrap();
    }
    let hwnd = window.hwnd().unwrap();
    // SAFETY: a window of this thread: moved so that its client area, not
    // Windows' title bar, lies over `r`, and put right under the plate.
    unsafe {
        let mut client = POINT::default();
        let _ = ClientToScreen(hwnd, &mut client);
        let at = rect(hwnd);
        SetWindowPos(
            hwnd,
            Some(plate),
            at.left + (r.left - m - client.x),
            at.top + (r.top - m - client.y),
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE,
        )
        .unwrap();
    }
    window
}

/// The screen's pixels over `r` (physical pixels): the plate and what is
/// under it, as composed.
fn screen(r: RECT) -> common::Image {
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: GDI objects made, used and released here; the bits read
    // while the section lives.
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
        let mut bgra =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        for px in bgra.chunks_mut(4) {
            px[3] = 255;
        }
        common::Image {
            width,
            height,
            bgra,
        }
    }
}

fn save(image: &common::Image, dir: &Path, name: &str) {
    std::fs::write(dir.join(format!("{name}.bmp")), image.bmp()).unwrap();
}

/// With `VANTA_OVERLAY_SHOTS` set to a folder, in `VANTA_OVERLAY_LANG`
/// (English by default): the island's plate as it grows to take the
/// processor's reading (`grow-<n>`, a picture whenever it changed), then
/// each template with 0.1.0's readings and the island's with each glass,
/// over a backdrop of the test's own. For the quality gate's review by
/// eye; never committed.
#[test]
#[ignore = "pictures for the review: VANTA_OVERLAY_SHOTS=<folder>"]
fn the_plates_pictured() {
    let Ok(out) = std::env::var("VANTA_OVERLAY_SHOTS") else {
        return;
    };
    let out = PathBuf::from(out);
    let lang = std::env::var("VANTA_OVERLAY_LANG").unwrap_or_else(|_| "en".into());
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Seen by the screen's copy (it is left out of it by default).
    let seen = Overlay {
        hidden_from_capture: false,
        ..Overlay::default()
    };
    let dir = data(Overlay {
        template: Template::Island,
        place: Place::Top,
        metrics: vec![Metric::Ram],
        ..seen.clone()
    });
    vanta::i18n::set_language(&lang);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );

    // The plate growing: the memory alone, then the processor asked for
    // too (its share comes with its second reading); a strip across the
    // top's middle, every 15 ms for 3.5 s, kept when it changed.
    turn_until(&app, Duration::from_millis(2000), || false);
    let first = rect(overlay::window().unwrap().hwnd().unwrap());
    let middle = (first.left + first.right) / 2;
    let strip = RECT {
        left: middle - 300,
        top: first.top - 8,
        right: middle + 300,
        bottom: first.bottom + 24,
    };
    let behind = backdrop(&app, strip, 0);
    let mut last: Option<Vec<u8>> = None;
    let mut kept = 0;
    let at = Instant::now();
    let mut asked = false;
    while at.elapsed() < Duration::from_millis(3500) && kept < 60 {
        if !asked && at.elapsed() > Duration::from_millis(300) {
            let mut s = vanta_core::settings::load_settings(&dir);
            s.overlay.metrics = vec![Metric::Cpu, Metric::Ram];
            vanta_core::settings::persist_settings(&dir, &s).unwrap();
            app.follow_overlay();
            asked = true;
        }
        app.turn(Duration::from_millis(15)).unwrap();
        let image = screen(strip);
        if last.as_ref() != Some(&image.bgra) {
            save(&image, &out, &format!("grow-{lang}-{kept:02}"));
            kept += 1;
            last = Some(image.bgra);
        }
    }
    drop(behind);

    let mut looks: Vec<(String, Overlay)> = Template::ALL
        .iter()
        .map(|t| {
            (
                format!("{t:?}").to_lowercase(),
                Overlay {
                    template: *t,
                    place: t.fit(Place::Top),
                    ..seen.clone()
                },
            )
        })
        .collect();
    for (name, template, place, scale) in [
        ("island-75", Template::Island, Place::Top, 75),
        ("island-150", Template::Island, Place::Top, 150),
        ("notch-bottom", Template::Notch, Place::Bottom, 100),
        ("corner-150", Template::Corner, Place::TopLeft, 150),
    ] {
        looks.push((
            name.to_string(),
            Overlay {
                template,
                place,
                scale,
                ..seen.clone()
            },
        ));
    }
    // Every reading this laptop has, in a row and in a card.
    let all = vec![
        Metric::Cpu,
        Metric::CpuTemp,
        Metric::CpuPower,
        Metric::Gpu,
        Metric::Vram,
        Metric::Ram,
        Metric::Network,
        Metric::Battery,
        Metric::Clock,
    ];
    for (name, template, place) in [
        ("island-all", Template::Island, Place::Top),
        ("vertical-all", Template::Vertical, Place::TopLeft),
    ] {
        looks.push((
            name.to_string(),
            Overlay {
                template,
                place,
                metrics: all.clone(),
                ..seen.clone()
            },
        ));
    }
    for glass in [
        Glass::Clear,
        Glass::Frosted,
        Glass::Liquid,
        Glass::Satin,
        Glass::Smoked,
    ] {
        looks.push((
            format!("island-{glass:?}").to_lowercase(),
            Overlay {
                template: Template::Island,
                place: Place::Top,
                material: glass,
                ..seen.clone()
            },
        ));
    }
    // SAFETY: plain queries (physical pixels: this thread is aware).
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    // Glass as Windows allows it (with transparency effects off, each
    // material's tint).
    for (name, o) in looks {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.overlay = o;
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        app.follow_overlay();
        // Minimal shows the frame rate alone: with no game, nothing.
        if !turn_until(&app, Duration::from_secs(5), || {
            overlay::window().is_some_and(|w| w.visible())
        }) {
            eprintln!("{name}: no plate");
            continue;
        }
        // Every reading in, and still.
        turn_until(&app, Duration::from_millis(2500), || false);
        let r = rect(overlay::window().unwrap().hwnd().unwrap());
        let behind = backdrop(&app, r, 24);
        turn_until(&app, Duration::from_millis(500), || false);
        let around = RECT {
            left: (r.left - 24).max(0),
            top: (r.top - 24).max(0),
            right: (r.right + 24).min(screen_w),
            bottom: (r.bottom + 24).min(screen_h),
        };
        save(&screen(around), &out, &format!("{name}-{lang}"));
        drop(behind);
    }

    // High contrast, drawn as Windows would draw it with it on: the
    // notch (its shoulders too) in the system's colours.
    let ui = app.ui().unwrap();
    ui.glass().unwrap().force(&ui, Some(State::HighContrast));
    let mut s = vanta_core::settings::load_settings(&dir);
    s.overlay = Overlay {
        template: Template::Notch,
        place: Place::Top,
        ..seen.clone()
    };
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    app.follow_overlay();
    turn_until(&app, Duration::from_millis(2500), || false);
    let r = rect(overlay::window().unwrap().hwnd().unwrap());
    let behind = backdrop(&app, r, 24);
    turn_until(&app, Duration::from_millis(500), || false);
    let around = RECT {
        left: (r.left - 24).max(0),
        top: 0,
        right: (r.right + 24).min(screen_w),
        bottom: r.bottom + 24,
    };
    save(&screen(around), &out, &format!("notch-contrast-{lang}"));
    drop(behind);
    ui.glass().unwrap().force(&ui, None);
    drop(ui);
    app.end();
}

/// With `VANTA_OVERLAY_HOLD` set to a number of seconds: the plate as the
/// overlay's own defaults have it, held that long, so a run beside it can
/// see how a game's frames reach the screen under it (`04` S5's present
/// mode). Shows nothing without it.
#[test]
#[ignore = "the plate held for a run beside it: VANTA_OVERLAY_HOLD=<seconds>"]
fn the_plate_held() {
    let Some(seconds) = std::env::var("VANTA_OVERLAY_HOLD")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    else {
        return;
    };
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // VANTA_OVERLAY_CAPTURE=1: a screen capture shows it (to look at it).
    data(Overlay {
        hidden_from_capture: std::env::var("VANTA_OVERLAY_CAPTURE").is_err(),
        ..Overlay::default()
    });
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    turn_until(&app, Duration::from_secs(seconds), || false);
    app.end();
}
