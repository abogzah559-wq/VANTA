//! The island (`04` S4) on this computer's screen: with the overlay on,
//! its plate takes the pointer (it opens by it); the shortcut opens the
//! panel from the plate, over it, its pages turn round from either end,
//! and it closes back into the plate. Opened only by the shortcut, or
//! with the island off, the plate lets the pointer through again.
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanta::home::settings::no_options;
use vanta::home::App;
use vanta::home::{island, overlay};
use vanta_core::island::{Page, Trigger};
use vanta_core::overlay::{Metric, Overlay, Place, Template};
use vanta_ui::clip;
use vanta_ui::tokens::Theme;
use vanta_ui::window::{Window, WindowOptions};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, SetCursorPos,
    SetWindowPos, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, HWND_TOP, SM_CXSCREEN, SM_CYSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TRANSPARENT,
};

/// The data folder, the overlay on as an island at the top, the island
/// as `f` leaves it.
fn data(f: impl FnOnce(&mut vanta_core::settings::Settings)) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("island-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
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
    f(&mut s);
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

/// With `VANTA_ISLAND_SHOTS` set to a folder, the panel as it is, saved
/// there as `name` (the pages' look, reviewed by eye; never committed).
fn shot(hwnd: HWND, name: &str) {
    if let Ok(dir) = std::env::var("VANTA_ISLAND_SHOTS") {
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(Path::new(&dir).join(format!("{name}.bmp")), image.bmp()).unwrap();
    }
}

fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
    r
}

fn through(hwnd: HWND) -> bool {
    // SAFETY: a plain query.
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    ex & WS_EX_TRANSPARENT.0 != 0
}

/// Every surface drawn again, watched: its texts clipped at `scale`
/// (`02` §12), each said with `page`. Windows' names for the sound devices
/// are as long as Windows makes them: cut with an ellipsis, as in Windows'
/// own sound flyout, they are not counted.
fn clipped(app: &App, scale: f32, page: &str) -> Vec<String> {
    let sound = vanta_shell::audio::latest();
    let windows: Vec<&str> = (sound.output.devices.iter())
        .chain(&sound.input.devices)
        .map(|d| d.name.as_str())
        .collect();
    let ui = app.ui().unwrap();
    clip::watch(true);
    ui.surfaces().redraw_all().unwrap();
    let drawn = clip::take();
    clip::watch(false);
    drawn
        .iter()
        .filter(|d| d.clipped(scale) && !(d.cut && windows.contains(&d.text.as_str())))
        .map(|d| format!("{page}: {:?}{}", d.text, if d.cut { " cut" } else { "" }))
        .collect()
}

fn at(r: RECT) -> HWND {
    let centre = POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    };
    // SAFETY: a plain query.
    unsafe { WindowFromPoint(centre) }
}

#[test]
fn the_plate_opens_into_the_panel_and_closes_back() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data(|_| {});
    let lang = std::env::var("VANTA_ISLAND_LANG").unwrap_or_else(|_| "en".into());
    // The pictures show a list, one of three done (the reference's).
    let mut todos = vanta_core::island::Todos::default();
    if std::env::var("VANTA_ISLAND_SHOTS").is_ok() {
        let rows: [&str; 3] = if lang == "ar" {
            ["الاتصال بالبنك", "مراجعة التصميم الجديد", "نشر الفيديو"]
        } else {
            ["Call the bank", "Review the new layout", "Post the video"]
        };
        // Each goes on top: the last first.
        for r in rows.iter().rev() {
            todos.add(r);
        }
        todos.toggle(2);
    }
    todos.save(&dir).unwrap();
    vanta::i18n::set_language(&lang);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    turn_until(&app, Duration::from_secs(2), || false);
    assert!(island::on());
    let plate = overlay::window().unwrap().hwnd().unwrap();
    // Opened by the pointer, the plate takes it.
    assert!(!through(plate));
    let resting = rect(plate);
    let hit = at(resting);
    // SAFETY: plain queries.
    let (root, style) = unsafe {
        (
            GetAncestor(hit, GA_ROOT),
            GetWindowLongPtrW(plate, GWL_EXSTYLE),
        )
    };
    assert_eq!(
        hit, plate,
        "at the plate's middle: {:?} of {:?} (the plate's extended style {style:#x})",
        hit.0, root.0
    );

    // The shortcut opens the panel from the plate, over it; the plate lets
    // the pointer through to it.
    island::shortcut();
    assert!(island::is_open());
    let panel = island::panel_window().unwrap();
    assert!(panel.visible());
    turn_until(&app, Duration::from_millis(900), || false);
    let p = rect(panel.hwnd().unwrap());
    assert!(
        p.left <= resting.left && p.right >= resting.right,
        "{p:?} {resting:?}"
    );
    assert!(
        p.top <= resting.top && p.bottom > resting.bottom,
        "{p:?} {resting:?}"
    );
    assert!(through(plate));
    assert_eq!(at(resting), panel.hwnd().unwrap());
    assert_eq!(island::current(), Some(Page::NowPlaying));
    shot(panel.hwnd().unwrap(), &format!("{lang}-0"));
    let scale = panel.scale();
    let mut cut = clipped(&app, scale, "NowPlaying");

    // Its pages turn, round from either end; no page's text is clipped.
    for (i, page) in Page::ALL.iter().enumerate().skip(1) {
        island::turn(1);
        turn_until(&app, Duration::from_millis(120), || false);
        assert_eq!(island::current(), Some(*page));
        turn_until(&app, Duration::from_millis(400), || false);
        cut.extend(clipped(&app, scale, &format!("{page:?}")));
        if std::env::var("VANTA_ISLAND_SHOTS").is_ok() {
            turn_until(&app, Duration::from_millis(200), || false);
            shot(panel.hwnd().unwrap(), &format!("{lang}-{i}"));
        }
    }
    assert!(
        cut.is_empty(),
        "clipped at {scale} ({lang}):\n{}",
        cut.join("\n")
    );
    island::turn(1);
    assert_eq!(island::current(), Some(Page::NowPlaying));
    island::turn(-1);
    assert_eq!(island::current(), Some(Page::System));
    island::turn(1);

    // It closes back into the plate, which takes the pointer again.
    island::shortcut();
    assert!(!island::is_open());
    assert!(
        turn_until(&app, Duration::from_secs(2), || !panel.visible()),
        "still open"
    );
    assert!(overlay::window().is_some_and(|w| w.visible()));
    assert!(!through(plate));

    // Opened again while it closes, it grows back from where it is, on
    // the page it showed; opened after, on the first page.
    island::shortcut();
    turn_until(&app, Duration::from_millis(900), || false);
    island::turn(2);
    island::shortcut();
    turn_until(&app, Duration::from_millis(60), || false);
    assert!(panel.visible());
    island::shortcut();
    assert!(island::is_open());
    assert_eq!(island::current(), Some(Page::ALL[2]));
    turn_until(&app, Duration::from_millis(900), || false);
    assert!(through(plate));
    island::shortcut();
    assert!(
        turn_until(&app, Duration::from_secs(2), || !panel.visible()),
        "still open"
    );
    island::shortcut();
    assert_eq!(island::current(), Some(Page::NowPlaying));
    island::shortcut();
    assert!(turn_until(&app, Duration::from_secs(2), || !panel.visible()));

    // Opened only by the shortcut, the plate lets the pointer through.
    data(|s| s.island.trigger = Trigger::Shortcut);
    app.follow_overlay();
    turn_until(&app, Duration::from_millis(200), || false);
    assert!(through(overlay::window().unwrap().hwnd().unwrap()));
    island::shortcut();
    assert!(island::is_open());
    island::shortcut();

    // Off, it is gone and the plate is the overlay's alone.
    data(|s| s.island_enabled = false);
    app.follow_overlay();
    turn_until(&app, Duration::from_millis(200), || false);
    assert!(!island::on());
    assert!(through(overlay::window().unwrap().hwnd().unwrap()));
    island::shortcut();
    assert!(!island::is_open());
    let _ = dir;
    app.end();
}

/// Where the pointer was, given back when dropped.
struct Pointer(POINT);

impl Pointer {
    fn keep() -> Self {
        let mut at = POINT::default();
        // SAFETY: a valid place for the answer.
        unsafe { GetCursorPos(&mut at) }.unwrap();
        Self(at)
    }

    fn to(x: i32, y: i32) {
        // SAFETY: no memory is passed.
        unsafe { SetCursorPos(x, y) }.unwrap();
    }

    /// Away from the plate, at the screen's foot.
    fn away() {
        // SAFETY: plain queries.
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        Self::to(w / 2, h * 3 / 4);
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        Self::to(self.0.x, self.0.y);
    }
}

/// The pointer rests on the plate, or clicks it (the click is a message to
/// the window). The pointer is there too: Windows says when it is not.
fn on_plate(plate: HWND, click: bool) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    const WM_MOUSELEAVE: u32 = 0x02A3;
    let r = rect(plate);
    let (x, y) = ((r.right - r.left) / 2, (r.bottom - r.top) / 2);
    Pointer::to(r.left + x, r.top + y);
    let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
    let buttons = [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)];
    let moved = [(WM_MOUSELEAVE, 0), (WM_MOUSEMOVE, 0)];
    let all = moved
        .into_iter()
        .chain(buttons.into_iter().filter(|_| click));
    for (msg, keys) in all {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(plate, msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

/// What opens the island: the pointer resting on the plate, a click on
/// it, or the shortcut alone; and none of them while a game plays, unless
/// "Opens in games" is on.
#[test]
fn what_opens_it_is_what_was_chosen() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _back = Pointer::keep();
    Pointer::away();
    let dir = data(|s| s.island.trigger = Trigger::Hover);
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(
        turn_until(&app, Duration::from_secs(10), || overlay::window()
            .is_some_and(|w| w.visible())),
        "no plate"
    );
    let plate = || overlay::window().unwrap().hwnd().unwrap();
    let wait = |ms| turn_until(&app, Duration::from_millis(ms), || false);
    let shut = || {
        Pointer::away();
        if island::is_open() {
            island::shortcut();
        }
        assert!(turn_until(&app, Duration::from_secs(3), || {
            !island::is_open() && island::panel_window().is_none_or(|p| !p.visible())
        }));
    };

    // Rests on it: open once it stayed a moment.
    on_plate(plate(), false);
    assert!(!island::is_open(), "not at once");
    assert!(
        turn_until(&app, Duration::from_secs(2), island::is_open),
        "the pointer rests on it"
    );
    shut();

    // Clicked, and not by resting.
    data(|s| s.island.trigger = Trigger::Click);
    app.follow_overlay();
    on_plate(plate(), false);
    wait(600);
    assert!(!island::is_open(), "only a click opens it");
    on_plate(plate(), true);
    assert!(island::is_open(), "clicked");
    shut();

    // By the shortcut alone.
    data(|s| s.island.trigger = Trigger::Shortcut);
    app.follow_overlay();
    on_plate(plate(), true);
    wait(600);
    assert!(!island::is_open(), "only the shortcut opens it");
    island::shortcut();
    assert!(island::is_open());
    shut();

    // While a game plays: the plate lets the pointer through to it.
    for (in_games, trigger) in [
        (false, Trigger::Hover),
        (false, Trigger::Click),
        (true, Trigger::Hover),
        (true, Trigger::Click),
    ] {
        data(|s| {
            s.island.trigger = trigger;
            s.island.in_games = in_games;
        });
        app.follow_overlay();
        overlay::pretend_game(Some("a-game.exe"));
        assert_eq!(through(plate()), !in_games, "{trigger:?}");
        on_plate(plate(), trigger == Trigger::Click);
        wait(600);
        assert_eq!(island::is_open(), in_games, "{trigger:?} in a game");
        shut();
        overlay::pretend_game(None);
        assert!(!through(plate()), "the game ended");
    }
    let _ = dir;
    app.end();
}

/// A plain window of one colour over `r` (physical pixels), under the
/// island's windows (which are on top): what is behind the panel stays
/// still while it is measured.
fn still_behind(app: &App, r: RECT) -> Window {
    let ui = app.ui().unwrap();
    let m = 64;
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta island backdrop",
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
    let fill = c.CreateSpriteVisual().unwrap();
    let grey = windows::UI::Color {
        A: 255,
        R: 96,
        G: 96,
        B: 96,
    };
    fill.SetBrush(&c.CreateColorBrushWithColor(grey).unwrap())
        .unwrap();
    fill.SetRelativeSizeAdjustment(windows_numerics::Vector2 { X: 1.0, Y: 1.0 })
        .unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&fill)
        .unwrap();
    let hwnd = window.hwnd().unwrap();
    // SAFETY: a window of this thread, raised among those not on top.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap();
    }
    let beside = POINT {
        x: r.left - m / 2,
        y: r.bottom - 1,
    };
    // SAFETY: a plain query.
    let found = unsafe { GetAncestor(WindowFromPoint(beside), GA_ROOT) };
    assert_eq!(found, hwnd, "the backdrop is not in front");
    window
}

/// `04` S4's done-when: opening and closing is one continuous motion, no
/// frame over one refresh interval. For six seconds the panel opens and,
/// 200 ms into its way, closes, and 200 ms into that opens again, so what
/// it shows moves the whole time; a still window of one colour is behind
/// it, so nothing else changes there. Prints the lines `cargo xtask
/// measure --frames` judges (the panel's window on the screen, the span):
/// `cargo xtask measure --frames --no-guard --label island --run <island
/// test> opening_and_closing_keeps_the_frames --exact --ignored
/// --nocapture`.
#[test]
#[ignore = "moves the panel for six seconds; run under cargo xtask measure --frames"]
fn opening_and_closing_keeps_the_frames() {
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let dir = data(|_| {});
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_millis(200)).unwrap();
    let app = App::running().unwrap();
    app.follow_overlay();
    assert!(turn_until(&app, Duration::from_secs(10), || {
        overlay::window().is_some_and(|w| w.visible())
    }));
    turn_until(&app, Duration::from_secs(2), || false);
    // Made once, so its window is where it will be.
    island::shortcut();
    turn_until(&app, Duration::from_millis(900), || false);
    island::shortcut();
    turn_until(&app, Duration::from_secs(2), || false);
    let panel = island::panel_window().unwrap();
    let r = rect(panel.hwnd().unwrap());
    let behind = still_behind(&app, r);
    turn_until(&app, Duration::from_millis(500), || false);
    println!(
        "frames: area {} {} {} {}",
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top
    );
    island::shortcut();
    turn_until(&app, Duration::from_millis(50), || false);
    println!("frames: start");
    let ui = app.ui().unwrap();
    let (painted, started) = (ui.surfaces().redraws(), ui.motion().started());
    let began = Instant::now();
    let mut turns = 0;
    while began.elapsed() < Duration::from_secs(6) {
        turn_until(&app, Duration::from_millis(200), || false);
        island::shortcut();
        turns += 1;
    }
    println!("frames: stop");
    // What the UI thread did meanwhile: the motion is the compositor's.
    println!(
        "{turns} turns; {} surfaces painted, {} animations started",
        ui.surfaces().redraws() - painted,
        ui.motion().started() - started
    );
    if island::is_open() {
        island::shortcut();
    }
    assert!(turn_until(&app, Duration::from_secs(2), || !panel.visible()));
    behind.close();
    let _ = dir;
    app.end();
}
