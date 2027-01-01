//! The island (`04` S4) on this computer's screen: it stands at the top of
//! the main screen whether the overlay is on or off, opens by what was
//! chosen and closes again, makes way for games, takes the overlay's
//! readings into its pill, and drops a direct message from a Discord of
//! the test's own.
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/fake_discord.rs"]
mod fake;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta::discord::client::Status;
use vanta::home::island_pages::{Changed, Front};
use vanta::home::island_rest::Glance;
use vanta::home::settings::no_options;
use vanta::home::tokens::island as t;
use vanta::home::App;
use vanta::home::{island, overlay};
use vanta_core::island::{Language, Page, Size, Trigger};
use vanta_core::overlay::{Metric, Overlay, Place, Template};
use vanta_core::settings::Settings;
use vanta_shell::media::Track;
use vanta_ui::clip;
use vanta_ui::tokens::Theme;
use vanta_ui::window::{Window, WindowOptions};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateBitmap, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
    HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::SystemServices::SS_BITMAP;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetAncestor, GetCursorPos, GetForegroundWindow,
    GetSystemMetrics, GetWindowRect, SendMessageW, SetCursorPos, SetWindowPos, WindowFromPoint,
    GA_ROOT, IMAGE_BITMAP, SM_CXSCREEN, SM_CYSCREEN, STM_SETIMAGE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, WINDOW_STYLE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

/// The data folder: the overlay off, the island on as `f` leaves it.
fn data(f: impl FnOnce(&mut Settings)) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("island-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &dir);
    let mut s = vanta_core::settings::load_settings(&dir);
    s.overlay_enabled = false;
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

/// The app with the island as `f` leaves it, its pill there and still.
struct Lab {
    app: std::rc::Rc<App>,
    _pointer: Pointer,
}

impl Lab {
    fn new(f: impl FnOnce(&mut Settings)) -> Self {
        // SAFETY: this thread's own awareness, for physical pixels.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _pointer = Pointer::keep();
        Pointer::away();
        data(f);
        vanta::i18n::set_language("en");
        App::start(no_options(), Duration::from_millis(200)).unwrap();
        let app = App::running().unwrap();
        app.follow_overlay();
        let lab = Self { app, _pointer };
        lab.wait(700);
        lab
    }

    fn set(&self, f: impl FnOnce(&mut Settings)) {
        data(f);
        self.app.follow_overlay();
        self.wait(500);
    }

    fn until(&self, limit: u64, mut done: impl FnMut() -> bool) -> bool {
        let at = Instant::now();
        while !done() {
            if at.elapsed() > Duration::from_millis(limit) {
                return false;
            }
            self.app.turn(Duration::from_millis(10)).unwrap();
        }
        true
    }

    fn wait(&self, ms: u64) {
        self.until(ms, || false);
    }

    /// The pointer away from it and the panel closed.
    fn shut(&self) {
        Pointer::away();
        if island::is_open() {
            island::close();
        }
        assert!(self.until(3000, island::rests), "it does not close");
    }

    fn end(self) {
        self.app.end();
    }
}

fn hwnd() -> HWND {
    island::window().unwrap().hwnd().unwrap()
}

/// With `VANTA_ISLAND_SHOTS` set to a folder, the island as it is, saved
/// there as `name` (its look, reviewed by eye; never committed).
fn shot(name: &str) {
    if let Ok(dir) = std::env::var("VANTA_ISLAND_SHOTS") {
        let image = common::capture(hwnd(), true).unwrap();
        std::fs::write(Path::new(&dir).join(format!("{name}.bmp")), image.bmp()).unwrap();
    }
}

fn rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
    r
}

/// The window the pointer finds at a point of the screen.
fn at(x: i32, y: i32) -> HWND {
    // SAFETY: a plain query.
    unsafe { WindowFromPoint(POINT { x, y }) }
}

/// Every surface drawn again, watched: its texts clipped at `scale`
/// (`02` §12). A long title runs by itself and is not counted.
fn clipped(app: &App, scale: f32) -> Vec<String> {
    let ui = app.ui().unwrap();
    clip::watch(true);
    ui.surfaces().redraw_all().unwrap();
    let drawn = clip::take();
    clip::watch(false);
    drawn
        .iter()
        .filter(|d| d.clipped(scale) && !d.cut)
        .map(|d| d.text.clone())
        .collect()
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

    /// Away from the island, at the screen's foot.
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

/// The pointer rests in the middle of what shows, or clicks there (the
/// click is a message to the window). The pointer is there too: Windows
/// says when it is not.
fn point(click: bool) {
    const WM_MOUSELEAVE: u32 = 0x02A3;
    let (r, w) = (island::place().unwrap(), rect(hwnd()));
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    Pointer::to(x, y);
    let at = (((y - w.top) as u16 as isize) << 16) | ((x - w.left) as u16 as isize);
    let buttons = [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)];
    let moved = [(WM_MOUSELEAVE, 0), (WM_MOUSEMOVE, 0)];
    let all = moved
        .into_iter()
        .chain(buttons.into_iter().filter(|_| click));
    for (msg, keys) in all {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd(), msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

/// Something plays, as far as the island knows.
fn play(title: &str) {
    let of = |s| Duration::from_secs(s);
    let shared = island::shared();
    *shared.track.borrow_mut() = Some(Track::sample(title, "Artist", "Player", of(40), of(200)));
    shared.changed(Changed::Media);
    island::refresh();
}

/// The overlay is off: the island is there all the same, in the middle of
/// the screen's top, no larger than it looks, and says the time.
#[test]
fn it_stands_by_itself_and_opens_with_its_key() {
    let _only = common::exclusive();
    let lab = Lab::new(|_| {});
    assert!(!overlay::on() && island::on() && island::shows());
    let window = island::window().unwrap();
    assert!(window.visible());
    let scale = window.scale();
    let pill = island::place().unwrap();
    // SAFETY: a plain query.
    let wide = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    assert!(
        ((pill.left + pill.right) / 2 - wide / 2).abs() <= 1,
        "{pill:?}"
    );
    assert_eq!(pill.bottom - pill.top, (t::PILL * scale).round() as i32);
    if island::shared().track.borrow().is_none() {
        let shown = island::resting().unwrap();
        assert!(matches!(shown.glance, Glance::Time(_)));
    }
    // Only the pill takes the pointer, not the window round it.
    lab.wait(900);
    let (x, y) = ((pill.left + pill.right) / 2, pill.top + 4);
    assert_eq!(at(x, y), hwnd());
    assert_ne!(at(x, pill.bottom + 8), hwnd());
    assert_ne!(at(pill.right + (20.0 * scale) as i32, y), hwnd());
    shot("rest");

    // The key: the panel, whole, on the first page.
    island::shortcut();
    assert!(island::is_open());
    lab.wait(900);
    assert_eq!(island::front(), Some(Front::Page(0)));
    assert_eq!(island::current(), Some(Page::Music));
    let open = island::place().unwrap();
    assert_eq!(
        open.right - open.left,
        2 * (t::WIDTH * scale / 2.0).round() as i32
    );
    assert_eq!(at(open.left + 8, open.top + 8), hwnd());
    assert_eq!(at(x, open.bottom - 8), hwnd());
    shot("music-nothing");
    // Its pages, round from the ends, each whole.
    for page in [Page::Discord, Page::Music, Page::Discord] {
        island::turn(1);
        assert_eq!(island::current(), Some(page));
        lab.wait(700);
        let cut = clipped(&lab.app, scale);
        assert!(cut.is_empty(), "clipped at {scale}: {cut:#?}");
    }
    shot("discord-none");

    // The key again: back into the pill.
    island::shortcut();
    assert!(!island::is_open());
    let since = Instant::now();
    assert!(lab.until(3000, island::rests), "it does not close");
    println!("closed in {} ms", since.elapsed().as_millis());
    lab.wait(400);
    assert_eq!(island::place(), Some(pill));
    assert_ne!(at(x, pill.bottom + 16), hwnd());

    // Opened again on its way back, it turns round.
    island::shortcut();
    lab.wait(900);
    island::shortcut();
    lab.wait(60);
    island::shortcut();
    assert!(island::is_open());
    lab.wait(900);
    assert_eq!(
        island::place().map(|r| r.right - r.left),
        Some(open.right - open.left)
    );
    lab.shut();

    // Hidden while it has nothing: its key opens it all the same.
    lab.set(|s| s.island.hide_idle = true);
    if island::shared().track.borrow().is_none() {
        assert!(!island::shows() && !island::window().unwrap().visible());
        island::shortcut();
        lab.wait(600);
        assert!(island::shows() && island::window().unwrap().visible());
        island::shortcut();
        lab.wait(900);
        assert!(!island::shows() && !island::window().unwrap().visible());
    }
    // Something plays: it is there.
    play("A song");
    lab.wait(600);
    assert!(island::shows());
    assert!(matches!(
        island::resting().unwrap().glance,
        Glance::Music { .. }
    ));
    shot("rest-music");

    // Off, it is gone.
    lab.set(|s| s.island_enabled = false);
    assert!(!island::on() && island::window().is_none());
    island::shortcut();
    assert!(!island::is_open());
    lab.end();
}

/// What opens the island: the pointer resting on the pill, a click on it,
/// or the shortcut alone. Opened by the pointer it closes a moment after
/// the pointer left it, whatever was clicked in it.
#[test]
fn what_opens_it_is_what_was_chosen() {
    let _only = common::exclusive();
    let lab = Lab::new(|s| s.island.trigger = Trigger::Hover);

    // Rests on it: open once it stayed a moment.
    point(false);
    assert!(!island::is_open(), "not at once");
    assert!(lab.until(2000, island::is_open), "the pointer rests on it");
    lab.wait(900);
    assert!(island::is_open(), "the pointer is on it");
    // Clicked inside, it stays while the pointer does, and goes with it.
    point(true);
    lab.wait(900);
    assert!(island::is_open(), "a click inside closes nothing");
    Pointer::away();
    // SAFETY: as Windows says it once the pointer left.
    unsafe { SendMessageW(hwnd(), 0x02A3, None, None) };
    lab.wait(200);
    assert!(island::is_open(), "not at once");
    assert!(
        lab.until(1500, || !island::is_open()),
        "the pointer left it"
    );
    lab.shut();

    // Clicked, and not by resting.
    lab.set(|s| s.island.trigger = Trigger::Click);
    point(false);
    lab.wait(600);
    assert!(!island::is_open(), "only a click opens it");
    point(true);
    assert!(island::is_open(), "clicked");
    lab.shut();

    // By the shortcut alone: the pill lets the pointer through.
    lab.set(|s| s.island.trigger = Trigger::Shortcut);
    let pill = island::place().unwrap();
    assert_ne!(at((pill.left + pill.right) / 2, pill.top + 4), hwnd());
    point(true);
    lab.wait(600);
    assert!(!island::is_open(), "only the shortcut opens it");
    island::shortcut();
    assert!(island::is_open());
    lab.wait(900);
    // Open it takes the pointer.
    assert_eq!(at((pill.left + pill.right) / 2, pill.top + 60), hwnd());
    lab.shut();
    assert_ne!(at((pill.left + pill.right) / 2, pill.top + 4), hwnd());
    lab.end();
}

/// A game in front: the island is not there unless it is to be, and its
/// key opens it all the same.
#[test]
fn it_makes_way_for_a_game() {
    let _only = common::exclusive();
    let lab = Lab::new(|s| s.overlay_enabled = true);
    for in_games in [false, true] {
        lab.set(|s| {
            s.overlay_enabled = true;
            s.island.in_games = in_games;
        });
        assert!(island::shows());
        // Without its first readings the overlay knows of no game.
        assert!(lab.until(8000, || overlay::readings().is_some()));
        overlay::pretend_game(Some("a-game.exe"));
        assert!(lab.until(3000, || island::shows() == in_games), "in a game");
        lab.wait(400);
        assert_eq!(island::shows(), in_games, "in a game");
        island::shortcut();
        assert!(island::is_open() && island::shows());
        lab.shut();
        assert_eq!(island::shows(), in_games, "closed over a game");
        overlay::pretend_game(None);
        assert!(lab.until(3000, island::shows), "the game ended");
    }
    lab.end();
}

/// An overlay at the same place sits in the pill and has no plate of its
/// own; anywhere else, or without the island, it has.
#[test]
fn an_overlay_at_its_place_sits_in_the_pill() {
    let _only = common::exclusive();
    let lab = Lab::new(|s| s.overlay_enabled = true);
    let own = || overlay::window().is_some_and(|w| w.visible());
    assert!(lab.until(8000, island::has_readings), "no readings");
    lab.wait(600);
    assert!(!own());
    let shown = island::resting().unwrap();
    assert!(shown.readings.is_some());
    let wide = |r: Option<RECT>| r.map_or(0, |r| r.right - r.left);
    let with = wide(island::place());
    shot("rest-readings");
    let cut = clipped(&lab.app, island::window().unwrap().scale());
    assert!(cut.is_empty(), "{cut:#?}");

    // Moved to a corner: both, each by itself.
    lab.set(|s| {
        s.overlay_enabled = true;
        s.overlay.place = Place::TopLeft;
    });
    assert!(lab.until(8000, own), "no plate");
    assert!(!island::has_readings() && island::shows());
    assert!(wide(island::place()) < with);

    // Back, and the island off: the plate stands at the top.
    lab.set(|s| s.overlay_enabled = true);
    assert!(lab.until(8000, island::has_readings));
    lab.set(|s| {
        s.overlay_enabled = true;
        s.island_enabled = false;
    });
    assert!(lab.until(8000, own), "no plate without the island");

    // And the overlay off: the island by itself.
    lab.set(|_| {});
    assert!(island::shows() && !island::has_readings() && !overlay::on());
    lab.end();
}

/// A direct message drops from the pill, in the panel's place, and goes by
/// itself; while the user has the panel open it waits.
#[test]
fn a_direct_message_drops_from_it_and_goes() {
    const ID: &str = "300000000000000001";
    const ROOM: &str = "400000000000000001";
    let _only = common::exclusive();
    let pipes = fake::pipes();
    // The room is a direct message's.
    let world = fake::World {
        kinds: [(ROOM.to_owned(), 1)].into(),
        ..fake::World::default()
    };
    let discord = fake::Discord::start(&pipes, 0, world);
    let web = Arc::new(fake::FakeWeb::default());
    let vault = fake::signed_in(1, fake::ME);
    island::use_discord(move |_| fake::setup(&pipes, &web, &vault));
    let lab = Lab::new(|s| s.island.discord.client_id = ID.to_owned());
    let status = || island::shared().discord.borrow().status;
    assert!(
        lab.until(5000, || status() == Status::Connected),
        "{:?}",
        status()
    );
    let pill = island::place().unwrap();
    let say = |n: &str, text: &str| {
        discord.tell("NOTIFICATION_CREATE", fake::message(ROOM, n, "Noor", text));
    };

    say("500000000000000001", "Are you on tonight?");
    assert!(lab.until(3000, || island::front() == Some(Front::Message)));
    lab.wait(900);
    shot("message");
    let scale = island::window().unwrap().scale();
    let there = island::place().unwrap();
    assert_eq!(
        there.bottom - there.top,
        (t::MESSAGE * scale).round() as i32
    );
    let cut = clipped(&lab.app, scale);
    assert!(cut.is_empty(), "{cut:#?}");
    // It goes by itself.
    assert!(lab.until(6000, || !island::is_open()), "it stays");
    lab.wait(900);
    assert_eq!(island::place(), Some(pill));

    // The user has the panel open: after it.
    island::shortcut();
    lab.wait(600);
    say("500000000000000002", "And now?");
    lab.wait(600);
    assert_eq!(island::front(), Some(Front::Page(0)));
    island::shortcut();
    assert!(lab.until(3000, || island::front() == Some(Front::Message)));
    // A click sends it away.
    lab.wait(600);
    point(true);
    assert!(!island::is_open());
    lab.shut();

    // None are wanted.
    lab.set(|s| {
        s.island.discord.client_id = ID.to_owned();
        s.island.discord.messages = false;
    });
    say("500000000000000003", "Hello?");
    lab.wait(800);
    assert!(!island::is_open());

    // In a call while nothing plays: the call's page, not the first one.
    let people = [fake::person(fake::ME, "Alex")];
    discord.join(fake::channel("400000000000000002", "Lounge", &people));
    let call = || island::shared().discord.borrow().call.is_some();
    assert!(lab.until(3000, call), "no call");
    *island::shared().track.borrow_mut() = None;
    island::shortcut();
    assert_eq!(island::current(), Some(Page::Discord));
    lab.shut();
    play("A song");
    island::shortcut();
    assert_eq!(island::current(), Some(Page::Music));
    lab.end();
}

/// The parts of the panel that lie on one another.
fn overlapping() -> Vec<String> {
    let all = island::elements();
    assert!(all.len() > 3, "nothing shows: {all:?}");
    let mut out = Vec::new();
    for (i, (a, r)) in all.iter().enumerate() {
        for (b, o) in &all[i + 1..] {
            let wide = (r.x + r.w).min(o.x + o.w) - r.x.max(o.x);
            let high = (r.y + r.h).min(o.y + o.h) - r.y.max(o.y);
            if wide > 0.5 && high > 0.5 {
                out.push(format!("{} on {}", a.name, b.name));
            }
        }
    }
    out
}

/// In both of its languages nothing of a page lies on anything else.
#[test]
fn no_part_of_a_page_is_on_another() {
    let _only = common::exclusive();
    for language in [Language::English, Language::Arabic] {
        let lab = Lab::new(|s| s.island.language = language);
        play("A title that is far too long for the room it has beside the buttons");
        island::shortcut();
        lab.wait(900);
        assert_eq!(island::current(), Some(Page::Music));
        let on = overlapping();
        assert!(on.is_empty(), "{language:?}: {on:#?}");
        island::turn(1);
        lab.wait(600);
        let on = overlapping();
        assert!(on.is_empty(), "{language:?}: {on:#?}");
        lab.shut();
        lab.end();
    }
}

/// Opened with its key it takes the keys, and gives the front back to the
/// window that had it: whoever wrote there goes on writing.
#[test]
fn closed_it_gives_the_front_back() {
    let _only = common::exclusive();
    let lab = Lab::new(|_| {});
    let ui = lab.app.ui().unwrap();
    let other = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta island other",
            size: (320.0, 200.0),
            position: Some((40, 300)),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    other.show(true);
    other.take_foreground();
    lab.wait(300);
    // SAFETY: a plain query.
    let front = || unsafe { GetForegroundWindow() };
    if front() != other.hwnd().unwrap() {
        // Windows lets no program in the background take the front.
        println!("not in front: nothing to give back");
        other.close();
        return lab.end();
    }
    island::shortcut();
    lab.wait(600);
    assert_eq!(front(), hwnd());
    island::shortcut();
    lab.wait(200);
    assert_eq!(front(), other.hwnd().unwrap());
    lab.shut();
    other.close();
    lab.end();
}

/// While the pill takes another size what is under it still gets the
/// pointer: the rest of its window is not there.
#[test]
fn a_pill_that_grows_covers_nothing_else() {
    let _only = common::exclusive();
    let lab = Lab::new(|_| {});
    let pill = island::place().unwrap();
    let (x, y) = ((pill.left + pill.right) / 2, pill.bottom + 40);
    assert_ne!(at(x, y), hwnd());
    play("Something");
    for _ in 0..8 {
        assert_ne!(at(x, y), hwnd());
        lab.wait(25);
    }
    // And the panel, which does cover it, is there.
    island::shortcut();
    lab.wait(900);
    assert_eq!(at(x, y), hwnd());
    lab.shut();
    assert_ne!(at(x, y), hwnd());
    lab.end();
}

/// A plain window of one colour over `r` (physical pixels), under the
/// island's (which is on top): what is behind the panel stays still while
/// it is measured.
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
            position: Some((r.left - m, r.top)),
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
    // SAFETY: a window of this thread, over every other one: whoever gets
    // the front back stays under it.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(self::hwnd()),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap();
    }
    // SAFETY: a plain query.
    let found = unsafe { GetAncestor(at(r.left - m / 2, r.bottom - 1), GA_ROOT) };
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
    let lab = Lab::new(|_| {});
    // Made once, so everything it shows is drawn.
    island::shortcut();
    lab.wait(900);
    island::shortcut();
    lab.wait(1500);
    let r = rect(hwnd());
    let behind = still_behind(&lab.app, r);
    lab.wait(500);
    println!(
        "frames: area {} {} {} {}",
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top
    );
    island::shortcut();
    lab.wait(50);
    println!("frames: start");
    let ui = lab.app.ui().unwrap();
    let (painted, started) = (ui.surfaces().redraws(), ui.motion().started());
    let began = Instant::now();
    let mut turns = 0;
    while began.elapsed() < Duration::from_secs(6) {
        lab.wait(200);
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
    lab.shut();
    behind.close();
    lab.end();
}

/// A picture over `r` (physical pixels) in a window of its own, under the
/// island: what its glass is over.
struct Scenery(HWND, HGDIOBJ, RECT);

impl Scenery {
    fn new(picture: &Path, (w, h): (i32, i32)) -> Self {
        // SAFETY: a plain query.
        let screen = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let left = (screen - w) / 2;
        let r = RECT {
            left,
            top: 0,
            right: left + w,
            bottom: h,
        };
        let all = image::open(picture).unwrap().into_rgba8();
        // As wide as the window, from its top.
        let high = all.height() * w as u32 / all.width();
        let all = image::imageops::thumbnail(&all, w as u32, high);
        let mut bits: Vec<u8> = all
            .rows()
            .take(h as usize)
            .flat_map(|row| row.flat_map(|p| [p.0[2], p.0[1], p.0[0], 255]))
            .collect();
        bits.resize((w * h * 4) as usize, 0);
        // SAFETY: a picture of ours in a plain window of this thread, both
        // taken away when it is dropped.
        unsafe {
            let bitmap = CreateBitmap(w, h, 1, 32, Some(bits.as_ptr().cast()));
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                windows::core::w!("STATIC"),
                windows::core::w!("vanta island scenery"),
                WS_POPUP | WS_VISIBLE | WINDOW_STYLE(SS_BITMAP.0),
                left,
                0,
                w,
                h,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            SendMessageW(
                hwnd,
                STM_SETIMAGE,
                Some(WPARAM(IMAGE_BITMAP.0 as usize)),
                Some(LPARAM(bitmap.0 as isize)),
            );
            // Over every other window, whoever gets the front back.
            SetWindowPos(
                hwnd,
                Some(self::hwnd()),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
            .unwrap();
            Self(hwnd, bitmap.into(), r)
        }
    }

    /// What the screen shows there now.
    fn take(&self, to: &Path) {
        let r = self.2;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut bits = vec![0u8; (w * h * 4) as usize];
        // SAFETY: GDI objects made, used and given back here; the buffer is
        // as large as the picture asked for.
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, bitmap.into());
            BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).unwrap();
            SelectObject(dc, old);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            GetDIBits(
                dc,
                bitmap,
                0,
                h as u32,
                Some(bits.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        }
        for p in bits.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            p[3] = 255;
        }
        image::RgbaImage::from_raw(w as u32, h as u32, bits)
            .unwrap()
            .save(to)
            .unwrap();
    }
}

impl Drop for Scenery {
    fn drop(&mut self) {
        // SAFETY: both are this thread's own.
        unsafe {
            let _ = DestroyWindow(self.0);
            let _ = DeleteObject(self.1);
        }
    }
}

/// Every look of it over a picture, beside the references: the pill at
/// rest, with a song and in a call; the two pages, a message, and the same
/// in Arabic. `VANTA_ISLAND_SHOTS` is the folder they go to; in it are
/// `behind.png`, `cover.png` and `faces.png` (four faces in a row).
#[test]
#[ignore = "takes pictures of the screen"]
fn it_poses_over_a_picture() {
    const CLIENT: &str = "100000000000000001";
    const ROOM: &str = "400000000000000001";
    let dir = PathBuf::from(std::env::var("VANTA_ISLAND_SHOTS").expect("the pictures' folder"));
    let _only = common::exclusive();
    let pipes = fake::pipes();
    let world = fake::World {
        kinds: [(ROOM.to_owned(), 1)].into(),
        ..fake::World::default()
    };
    let discord = fake::Discord::start(&pipes, 0, world);
    let web = Arc::new(fake::FakeWeb::default());
    let faces = image::open(dir.join("faces.png")).unwrap();
    *web.pictures.lock().unwrap() = (0..4)
        .map(|i| {
            let side = faces.height();
            let mut out = std::io::Cursor::new(Vec::new());
            let face = faces.crop_imm(i * side, 0, side, side);
            face.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        })
        .collect();
    let vault = fake::signed_in(1, fake::ME);
    island::use_discord(move |_| fake::setup(&pipes, &web, &vault));
    let cover = image::open(dir.join("cover.png")).unwrap().into_rgba8();
    let cover = vanta_shell::icons::IconImage {
        width: cover.width(),
        height: cover.height(),
        bgra: cover
            .pixels()
            .flat_map(|p| [p.0[2], p.0[1], p.0[0], p.0[3]])
            .collect(),
    };
    let people = |names: [&str; 4]| {
        let ids = [
            fake::ME,
            "300000000000000002",
            "300000000000000003",
            "300000000000000004",
        ];
        let all: Vec<_> = ids
            .iter()
            .zip(names)
            .map(|(i, n)| fake::person(i, n))
            .collect();
        fake::channel("400000000000000002", "Lounge", &all)
    };
    let song = |title: &str, artist: &str| {
        let of = |s| Duration::from_secs(s);
        let shared = island::shared();
        *shared.track.borrow_mut() = Some(Track::sample(title, artist, "Player", of(68), of(214)));
        *shared.art.borrow_mut() = Some(vanta::home::island_parts::image(&cover));
        shared.changed(Changed::Media);
        island::refresh();
    };
    for (language, code, title, artist, names, said) in [
        (
            Language::English,
            "en",
            "Somewhere After Sunset",
            "Violet Harbor",
            ["Alex", "Noor", "Sam", "Mia"],
            "Are you joining the next round?",
        ),
        (
            Language::Arabic,
            "ar",
            "بعد الغروب",
            "مرفأ البنفسج",
            ["أنت", "نور", "سامي", "ليلى"],
            "تدخل معنا الجولة الجاية؟",
        ),
    ] {
        let lab = Lab::new(|s| {
            s.island.discord.client_id = CLIENT.to_owned();
            s.island.language = language;
            s.island.trigger = Trigger::Click;
            s.island.size = Size::Large;
        });
        let scenery = Scenery::new(&dir.join("behind.png"), (1280, 420));
        let took = |name: &str| {
            lab.wait(900);
            scenery.take(&dir.join(format!("{code}-{name}.png")));
        };
        // With a click: a key would show where the next one goes.
        let open = || {
            point(true);
            assert!(island::is_open());
            Pointer::away();
        };
        let status = || island::shared().discord.borrow().status;
        assert!(lab.until(5000, || status() == Status::Connected));
        took("rest-time");
        song(title, artist);
        took("rest-music");
        open();
        took("music");
        lab.shut();
        discord.join(people(names));
        for who in [fake::ME, "300000000000000003"] {
            discord.tell(
                "SPEAKING_START",
                serde_json::json!({"channel_id": "400000000000000002", "user_id": who}),
            );
        }
        lab.wait(7300);
        took("rest-call");
        open();
        if island::current() != Some(Page::Discord) {
            island::turn(1);
        }
        took("call");
        lab.shut();
        discord.join(serde_json::Value::Null);
        let id = if code == "en" {
            "500000000000000001"
        } else {
            "500000000000000002"
        };
        discord.tell(
            "NOTIFICATION_CREATE",
            fake::message(ROOM, id, names[1], said),
        );
        assert!(lab.until(3000, || island::front() == Some(Front::Message)));
        took("message");
        drop(scenery);
        lab.end();
    }
}
