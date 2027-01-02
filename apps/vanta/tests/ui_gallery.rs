//! The UI toolkit's Gallery on the real compositor: the Motion page comes
//! to rest with nothing painted, nothing started and its counter at 0 and
//! 0, in full and in reduced motion, after every card was set moving; its
//! switches change the motion, the theme and the language; the keyboard
//! alone reaches and invokes everything in it. The Glass page slides its
//! pattern until a card is chosen and says what state glass is in; by hand,
//! what glass costs the graphics card (`glass_gpu_cost`). The Icons page
//! draws its icons and rests; the Micro page's cards answer the pointer
//! and the keyboard, left to right and right to left, and come to rest.
#![cfg(windows)]
// The budget's measures and the keys are Win32 calls.
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta::ui_gallery::{Gallery, Options, Which};
use vanta_ui::glass::State;
use vanta_ui::icon::Icon;
use vanta_ui::layout::Rect;
use vanta_ui::tokens::micro::{ARROW_STEP, MAGNETIC};
use vanta_ui::tokens::widget::RING_STROKE;
use vanta_ui::tokens::{Theme, BG_BASE};
use vanta_ui::widgets::{Access, Checked, Role};
use vanta_ui::{Ui, Window};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetKeyboardState, VK_BACK, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_NEXT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindow,
    IsWindowVisible, PeekMessageW, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON, HTMINBUTTON,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, MSG, PM_REMOVE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_ACTIVATE, WM_CHAR, WM_CONTEXTMENU, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_NCMOUSEMOVE, WM_SETFOCUS, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};

const AT_REST: &str = "Redraws: 0/s · Animations: 0/s";
const AT_REST_AR: &str = "إعادة الرسم: 0/ث · الحركات: 0/ث";

/// What the counter reads at rest in the page's language.
fn at_rest(arabic: bool) -> &'static str {
    if arabic {
        AT_REST_AR
    } else {
        AT_REST
    }
}

fn open(ui: &Rc<Ui>, arabic: bool, theme: Theme) -> Gallery {
    open_on(ui, arabic, theme, Which::Motion)
}

fn open_on(ui: &Rc<Ui>, arabic: bool, theme: Theme, page: Which) -> Gallery {
    Gallery::open(
        ui,
        Options {
            arabic,
            theme,
            page,
            corner: Some(common::offscreen()),
            scale: None,
        },
    )
    .unwrap()
}

fn centre(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// Runs until the counter is no longer read.
fn rest(ui: &Ui, gallery: &Gallery) {
    let g = gallery.clone();
    assert!(
        ui.run_until(move || !g.counting(), Duration::from_secs(8))
            .unwrap(),
        "still counting: {}",
        gallery.reading()
    );
}

/// Until nothing moves (at most 2 s).
fn still(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
        .unwrap();
}

/// Nothing is painted or started for a while.
fn quiet(ui: &Ui) {
    let (drawn, started) = (ui.surfaces().redraws(), ui.motion().started());
    ui.run_until(|| false, Duration::from_millis(1500)).unwrap();
    assert_eq!(ui.surfaces().redraws(), drawn, "painted at rest");
    assert_eq!(ui.motion().started(), started, "started at rest");
    assert_eq!(ui.motion().running(), 0);
}

#[test]
fn the_motion_page_comes_to_rest_with_nothing_drawn_or_running() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let gallery = open(&ui, false, Theme::Dark);
    rest(&ui, &gallery);
    assert_eq!(gallery.reading(), AT_REST);
    quiet(&ui);

    for reduced in [false, true] {
        // The page is built again for the note that says which.
        ui.motion().force_reduced(Some(reduced));
        rest(&ui, &gallery);
        for card in gallery.cards() {
            let (x, y) = centre(card);
            gallery.click(x, y).unwrap();
        }
        assert!(ui.motion().running() > 0, "set moving");
        let g = gallery.clone();
        assert!(
            ui.run_until(move || g.reading() != AT_REST, Duration::from_secs(2))
                .unwrap(),
            "the counter shows it"
        );
        rest(&ui, &gallery);
        assert_eq!(gallery.reading(), AT_REST);
        quiet(&ui);
    }
    ui.motion().force_reduced(None);
}

#[test]
fn the_switches_change_the_motion_the_theme_and_the_language() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let gallery = open(&ui, false, Theme::Dark);
    let click = |r: Rect| {
        let (x, y) = centre(r);
        gallery.click(x, y).unwrap();
    };
    assert_eq!(ui.motion().forced(), None);
    for want in [Some(true), Some(false), None] {
        click(gallery.switches()[0]);
        assert_eq!(ui.motion().forced(), want);
    }

    // The window's background, near its corner.
    let corner = |theme: Theme| {
        ui.run_until(|| false, Duration::from_millis(200)).unwrap();
        let image = common::capture(gallery.window().hwnd().unwrap(), true).unwrap();
        let got = image.rgb(4, 4);
        let want = BG_BASE.get(theme);
        let want = [want.r, want.g, want.b].map(|v| (v * 255.0).round() as i32);
        assert!(
            got.iter()
                .zip(want)
                .all(|(&g, w)| (i32::from(g) - w).abs() <= 2),
            "{theme:?}: {got:?}"
        );
    };
    corner(Theme::Dark);
    click(gallery.switches()[1]);
    corner(Theme::Light);

    // Right to left: the switches go to the other side, the counter reads
    // Arabic.
    let (w, _) = gallery.window().size();
    assert!(gallery.switches()[2].x > w / 2.0);
    click(gallery.switches()[2]);
    assert!(vanta::i18n::is_arabic());
    assert!(gallery.switches()[2].x < w / 2.0);
    assert!(
        gallery.reading().contains("إعادة الرسم"),
        "{}",
        gallery.reading()
    );
    click(gallery.switches()[2]);
    assert!(!vanta::i18n::is_arabic());
    rest(&ui, &gallery);
}

/// The keyboard, as the window hears it.
struct Keys(Window);

impl Keys {
    fn send(&self, msg: u32, wparam: usize, lparam: isize) {
        let hwnd = self.0.hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
    }

    /// The window has the keyboard focus.
    fn focus(&self) {
        self.send(WM_SETFOCUS, 0, 0);
    }

    fn press(&self, vk: u16) {
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        self.send(WM_KEYUP, usize::from(vk), 1 | (1 << 30) | (1 << 31));
    }

    /// Alt down and up on its own.
    fn alt(&self) {
        let alt = 1 | (1 << 29);
        self.send(WM_SYSKEYDOWN, 0x12, alt);
        self.send(WM_SYSKEYUP, 0x12, alt | (1 << 30) | (1 << 31));
    }

    fn char(&self, c: char) {
        self.send(WM_CHAR, c as usize, 1);
    }

    /// `vk` with Shift held (in this thread's key state only).
    fn shifted(&self, vk: u16) {
        self.holding(VK_SHIFT.0, vk);
    }

    /// `vk` with Ctrl held.
    fn ctrl(&self, vk: u16) {
        self.holding(VK_CONTROL.0, vk);
    }

    fn holding(&self, modifier: u16, vk: u16) {
        let mut before = [0u8; 256];
        // SAFETY: the state is this thread's own; both arrays are 256
        // bytes.
        unsafe {
            GetKeyboardState(&mut before).unwrap();
            let mut held = before;
            held[usize::from(modifier)] = 0x80;
            SetKeyboardState(&held).unwrap();
        }
        self.press(vk);
        // SAFETY: as above.
        unsafe { SetKeyboardState(&before).unwrap() };
    }

    /// The context menu asked for with the secondary button at (`x`, `y`)
    /// DIPs, or from the keyboard (none).
    fn context(&self, at: Option<(f32, f32)>) {
        let lparam = match at {
            Some(at) => self.on_screen(at),
            None => -1,
        };
        self.send(WM_CONTEXTMENU, 0, lparam);
    }

    /// The wheel turned by `delta` (120 a notch, away from the user up)
    /// with the pointer at (`x`, `y`) DIPs.
    fn wheel(&self, at: (f32, f32), delta: i16) {
        self.send(
            WM_MOUSEWHEEL,
            (delta as u16 as usize) << 16,
            self.on_screen(at),
        );
    }

    /// (`x`, `y`) DIPs in the window as a message's point on the screen.
    fn on_screen(&self, (x, y): (f32, f32)) -> isize {
        let s = self.0.scale();
        let mut p = POINT {
            x: (x * s).round() as i32,
            y: (y * s).round() as i32,
        };
        // SAFETY: converts a point of this thread's window.
        let _ = unsafe { ClientToScreen(self.0.hwnd().unwrap(), &mut p) };
        ((p.y as u16 as isize) << 16) | (p.x as u16 as isize)
    }

    /// The primary button held down at (`x`, `y`) DIPs, or let go.
    fn button(&self, (x, y): (f32, f32), down: bool) {
        if down {
            self.send(WM_LBUTTONDOWN, 1, self.at(x, y));
        } else {
            self.send(WM_LBUTTONUP, 0, self.at(x, y));
        }
    }

    /// The pointer comes to (`x`, `y`) DIPs and stays: the real pointer is
    /// elsewhere, so the leave Windows posts at once is dropped (pictures
    /// only).
    fn point(&self, (x, y): (f32, f32)) {
        self.send(WM_MOUSEMOVE, 0, self.at(x, y));
        let hwnd = self.0.hwnd().unwrap();
        let mut msg = MSG::default();
        // SAFETY: takes this window's posted WM_MOUSELEAVE off the queue.
        unsafe { while PeekMessageW(&mut msg, Some(hwnd), 0x02A3, 0x02A3, PM_REMOVE).as_bool() {} }
    }

    /// What Windows learns is at (`x`, `y`) DIPs (`WM_NCHITTEST`).
    fn hit(&self, at: (f32, f32)) -> u32 {
        let hwnd = self.0.hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        let r = unsafe {
            SendMessageW(
                hwnd,
                WM_NCHITTEST,
                Some(WPARAM(0)),
                Some(LPARAM(self.on_screen(at))),
            )
        };
        r.0 as u32
    }

    /// The pointer comes over the window's own title bar at (`x`, `y`)
    /// DIPs and stays, as Windows tells it (`WM_NCMOUSEMOVE`); the leave
    /// Windows posts at once is dropped (as [`Keys::point`]).
    fn over_frame(&self, at: (f32, f32)) {
        let hit = self.hit(at);
        self.send(WM_NCMOUSEMOVE, hit as usize, self.on_screen(at));
        let hwnd = self.0.hwnd().unwrap();
        let mut msg = MSG::default();
        // SAFETY: takes this window's posted WM_NCMOUSELEAVE off the queue.
        unsafe { while PeekMessageW(&mut msg, Some(hwnd), 0x02A2, 0x02A2, PM_REMOVE).as_bool() {} }
    }

    /// A click on the window's own title bar at (`x`, `y`) DIPs, as Windows
    /// sends it: down on the frame, up in the client area (the window
    /// holds the pointer while a button is pressed).
    fn click_frame(&self, at: (f32, f32)) {
        let hit = self.hit(at);
        self.send(WM_NCLBUTTONDOWN, hit as usize, self.on_screen(at));
        self.send(WM_LBUTTONUP, 0, self.at(at.0, at.1));
    }

    fn at(&self, x: f32, y: f32) -> isize {
        let s = self.0.scale();
        let (x, y) = ((x * s).round() as i32, (y * s).round() as i32);
        ((y as u16 as isize) << 16) | (x as u16 as isize)
    }

    /// The focus ring is round `r`.
    fn ringed(&self, r: Rect) -> bool {
        self.0.ring().is_some_and(|ring| {
            ring.x < r.x
                && ring.y < r.y
                && ring.x + ring.w > r.x + r.w
                && ring.y + ring.h > r.y + r.h
        })
    }
}

/// F1.5's acceptance: the keyboard alone reaches and invokes everything in
/// the Gallery. Tab walks the switches and then the cards, the ring round
/// each, and round again; Shift+Tab goes back; Enter and Space invoke, and
/// the focus stays where it was when the page is built again; Alt shows an
/// access key for each, and typing one invokes its card.
#[test]
fn the_keyboard_alone_walks_the_gallery() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let gallery = open(&ui, false, Theme::Dark);
    rest(&ui, &gallery);
    let keys = Keys(gallery.window().clone());
    let all = || {
        gallery
            .switches()
            .into_iter()
            .chain(gallery.cards())
            .collect::<Vec<_>>()
    };
    keys.focus();
    assert_eq!(gallery.window().ring(), None, "no ring before a key");
    for (i, r) in all().into_iter().enumerate() {
        keys.press(VK_TAB.0);
        assert!(
            keys.ringed(r),
            "Tab {}: {:?} round {r:?}",
            i + 1,
            gallery.window().ring()
        );
    }
    keys.press(VK_TAB.0);
    assert!(keys.ringed(all()[0]), "round again");
    keys.shifted(VK_TAB.0);
    assert!(
        keys.ringed(*all().last().unwrap()),
        "Shift+Tab: back to the last"
    );
    keys.press(VK_TAB.0);

    // Enter on the motion switch: the next motion; the page is built
    // again and the focus stays on the switch.
    for want in [Some(true), Some(false), None] {
        keys.press(VK_RETURN.0);
        assert_eq!(ui.motion().forced(), want);
        assert!(keys.ringed(gallery.switches()[0]));
    }

    // Space on the theme switch.
    keys.press(VK_TAB.0);
    keys.press(VK_SPACE.0);
    ui.run_until(|| false, Duration::from_millis(200)).unwrap();
    let image = common::capture(gallery.window().hwnd().unwrap(), true).unwrap();
    let light = BG_BASE.get(Theme::Light);
    let want = [light.r, light.g, light.b].map(|v| (v * 255.0).round() as i32);
    let got = image.rgb(4, 4);
    assert!(
        got.iter()
            .zip(want)
            .all(|(&g, w)| (i32::from(g) - w).abs() <= 2),
        "light: {got:?}"
    );
    assert!(keys.ringed(gallery.switches()[1]));

    // Enter on the language switch: right to left, the focus on it.
    keys.press(VK_TAB.0);
    keys.press(VK_RETURN.0);
    assert!(vanta::i18n::is_arabic());
    assert!(keys.ringed(gallery.switches()[2]));

    // Past the page switch (the Glass page has its own test), Enter on
    // each card sets it moving, in the same order right to left.
    keys.press(VK_TAB.0);
    assert!(keys.ringed(gallery.switches()[3]));
    for (i, card) in gallery.cards().into_iter().enumerate() {
        keys.press(VK_TAB.0);
        assert!(keys.ringed(card), "card {i}");
        let started = ui.motion().started();
        keys.press(VK_RETURN.0);
        assert!(ui.motion().started() > started, "card {i} set moving");
    }
    rest(&ui, &gallery);

    // Alt: a key for each of the eight, all different; typing the
    // springs card's (Arabic now) invokes it and hides them.
    keys.alt();
    let tips = gallery.window().access_keys();
    assert_eq!(tips.len(), 8, "{tips:?}");
    let distinct: HashSet<String> = tips
        .iter()
        .map(|(k, _)| k.to_lowercase().collect())
        .collect();
    assert_eq!(distinct.len(), 8, "{tips:?}");
    let started = ui.motion().started();
    keys.char(tips[4].0);
    assert!(gallery.window().access_keys().is_empty());
    assert!(
        ui.motion().started() > started,
        "the springs card set moving"
    );
    assert!(keys.ringed(gallery.cards()[0]));
    keys.alt();
    assert!(!gallery.window().access_keys().is_empty());
    keys.press(VK_ESCAPE.0);
    assert!(gallery.window().access_keys().is_empty(), "Esc hides them");

    // Nothing is left running or painting.
    rest(&ui, &gallery);
    quiet(&ui);
    vanta::i18n::set_language("en");
}

/// F1.6's page: six plates over a pattern that slides on the compositor,
/// with nothing painted or started for it; a card stops it and starts it
/// again; with reduced motion it starts stopped; the note follows glass's
/// state. Composition effects: run in the lab machine first.
#[test]
fn the_glass_page_slides_its_pattern_until_a_card_is_chosen() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let gallery = open(&ui, false, Theme::Dark);
    rest(&ui, &gallery);
    assert_eq!(gallery.glass_playing(), None);
    let click = |r: Rect| {
        let (x, y) = centre(r);
        gallery.click(x, y).unwrap();
    };
    click(gallery.switches()[3]);
    assert_eq!(gallery.cards().len(), 6);
    assert_eq!(gallery.glass_playing(), Some(true));
    rest(&ui, &gallery);
    assert_eq!(gallery.reading(), AT_REST);
    quiet(&ui);

    for want in [false, true] {
        click(gallery.cards()[2]);
        assert_eq!(gallery.glass_playing(), Some(want));
    }
    rest(&ui, &gallery);
    // Stopped, it stays stopped when the page is built again.
    click(gallery.cards()[2]);
    click(gallery.switches()[1]);
    assert_eq!(gallery.glass_playing(), Some(false), "built again");
    click(gallery.switches()[1]);
    click(gallery.cards()[2]);
    assert_eq!(gallery.glass_playing(), Some(true));
    rest(&ui, &gallery);

    ui.motion().force_reduced(Some(true));
    rest(&ui, &gallery);
    assert_eq!(gallery.glass_playing(), Some(false), "reduced: stopped");
    click(gallery.cards()[0]);
    assert_eq!(gallery.glass_playing(), Some(true));
    rest(&ui, &gallery);

    // Without glass in Windows, the page is built again with the note
    // that says so; and back.
    let note = |state: State| {
        match state {
        State::Glass => "Windows' transparency effects are on: each glass plate blurs what is behind it.",
        State::Fallback => {
            "Windows' transparency effects are off, so each glass material is its tint, nearly opaque."
        }
        State::HighContrast => "High contrast is on: system colours and no glass.",
    }
    };
    let glass = ui.glass().unwrap();
    let windows = glass.state();
    for state in [State::Fallback, State::HighContrast, windows] {
        glass.force(&ui, (state != windows).then_some(state));
        let g = gallery.clone();
        let want = note(state);
        assert!(
            ui.run_until(move || g.note() == Some(want), Duration::from_secs(2))
                .unwrap(),
            "{state:?}: {:?}",
            gallery.note()
        );
    }

    // The page switch goes on round the pages: Icons, Micro, the widgets'
    // (no cards), Motion.
    let mut round = vec![4, 8];
    round.extend(Which::ALL.iter().filter(|w| w.widgets()).map(|_| 0));
    round.push(4);
    for cards in round {
        click(gallery.switches()[3]);
        assert_eq!(gallery.glass_playing(), None);
        assert_eq!(gallery.cards().len(), cards);
    }
    assert!(gallery.micro().is_none());
    rest(&ui, &gallery);
    ui.motion().force_reduced(None);
}

/// How many physical pixels in `r` (DIPs) stand out from the card under
/// them: brighter than half white in the dark theme.
fn ink(image: &common::Image, scale: f32, r: Rect) -> usize {
    let (x0, y0) = ((r.x * scale) as i32, (r.y * scale) as i32);
    let (x1, y1) = (((r.x + r.w) * scale) as i32, ((r.y + r.h) * scale) as i32);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| image.rgb(x, y).iter().any(|&v| v > 128))
        .count()
}

/// F1.7's Icons page: the set drawn from its start edge, each language its
/// own way round, with nothing painted or started once it rests.
#[test]
fn the_icons_page_draws_the_set_and_comes_to_rest() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for arabic in [false, true] {
        let gallery = open_on(&ui, arabic, Theme::Dark, Which::Icons);
        rest(&ui, &gallery);
        assert_eq!(gallery.reading(), at_rest(arabic));
        quiet(&ui);
        let cards = gallery.cards();
        assert_eq!(cards.len(), 4);
        assert!(gallery.micro().is_none());
        let image = common::capture(gallery.window().hwnd().unwrap(), true).unwrap();
        let scale = gallery.window().scale();
        // The set's first icon: its first row, at the card's start edge
        // (the card's padding in from it), and nothing at the other end of
        // the row's first cell.
        let set = cards[0];
        let top = set.y + 80.0;
        let start = if arabic {
            set.x + set.w - 40.0
        } else {
            set.x + 20.0
        };
        let first = Rect::new(start, top + 6.0, 20.0, 20.0);
        assert!(ink(&image, scale, first) > 20, "{arabic}: the first icon");
        // Four to a row: the last row's first cell holds an icon, its
        // fourth one only when the row is full, and nothing is drawn
        // under the last row.
        let rows = Icon::ALL.len().div_ceil(4);
        let full = Icon::ALL.len().is_multiple_of(4);
        let cell = (set.w - 40.0) / 4.0;
        // The page scrolls: the set's end is brought into view first.
        let (_, height) = gallery.window().size();
        let (image, set) = if top + rows as f32 * 32.0 + 12.0 > height {
            let keys = Keys(gallery.window().clone());
            for _ in 0..8 {
                keys.wheel((set.x + set.w / 2.0, height * 0.75), -360);
                still(&ui);
            }
            ui.run_until(|| false, Duration::from_millis(200)).unwrap();
            let set = gallery.cards()[0];
            let image = common::capture(gallery.window().hwnd().unwrap(), true).unwrap();
            (image, set)
        } else {
            (image, set)
        };
        let top = set.y + 80.0;
        assert!(
            top + rows as f32 * 32.0 + 12.0 <= height,
            "{arabic}: the set's end in view"
        );
        let last_row = top + (rows - 1) as f32 * 32.0;
        let fourth = if arabic {
            set.x + 20.0
        } else {
            set.x + 20.0 + 3.0 * cell
        };
        let end = ink(&image, scale, Rect::new(fourth, last_row, cell, 32.0));
        assert_eq!(end > 20, full, "{arabic}: the end of the last row");
        // The whole cell, its name too: an icon alone can be nearly empty
        // (wifi-low).
        let first_cell = if arabic {
            set.x + set.w - 20.0 - cell
        } else {
            set.x + 20.0
        };
        let first_of_last = Rect::new(first_cell, last_row, cell, 32.0);
        assert!(ink(&image, scale, first_of_last) > 20, "{arabic}");
        let under = Rect::new(set.x + 20.0, last_row + 32.0, set.w - 40.0, 12.0);
        assert_eq!(ink(&image, scale, under), 0, "{arabic}: under the set");
        drop(gallery);
    }
    vanta::i18n::set_language("en");
}

/// F1.7's Micro page: each card's micro-interaction answers the pointer
/// and the keyboard, and everything comes to rest with nothing painted or
/// started. Composition effects: run in the lab machine first.
#[test]
fn the_micro_page_answers_the_pointer_and_the_keyboard() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for arabic in [false, true] {
        let gallery = open_on(&ui, arabic, Theme::Dark, Which::Micro);
        rest(&ui, &gallery);
        assert_eq!(gallery.reading(), at_rest(arabic));
        quiet(&ui);
        let cards = gallery.cards();
        assert_eq!(cards.len(), 8);
        let keys = Keys(gallery.window().clone());
        let state = || gallery.micro().unwrap();
        let click = |r: Rect| {
            let (x, y) = centre(r);
            gallery.click(x, y).unwrap();
        };
        let away = (4.0, 4.0);

        // Icon morph: a click turns each icon into its pair, and back.
        let icons = state().icons;
        click(cards[0]);
        assert_ne!(state().icons, icons);
        still(&ui);
        click(cards[0]);
        assert_eq!(state().icons, icons);

        // Slide arrow: forward under the pointer, back when it leaves.
        keys.point(centre(cards[1]));
        assert_eq!(state().arrow, ARROW_STEP, "{arabic}");
        keys.point(away);
        assert_eq!(state().arrow, 0.0);

        // Shake: a click is a refused action.
        click(cards[2]);
        assert_eq!(state().refused, 1);

        // Pulse ring: a click records, another stops.
        click(cards[3]);
        assert!(state().recording);
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        click(cards[3]);
        assert!(!state().recording);

        // Hold to confirm: a click is refused; held, it is confirmed, and
        // the click that ends the hold leaves it so; a later click starts
        // again.
        click(cards[4]);
        assert_eq!(state().refused, 2);
        assert!(!state().held);
        let (x, y) = centre(cards[4]);
        keys.point((x, y));
        keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
        let g = gallery.clone();
        assert!(ui
            .run_until(move || g.micro().unwrap().held, Duration::from_secs(3))
            .unwrap());
        keys.send(WM_LBUTTONUP, 0, keys.at(x, y));
        assert!(state().held);
        assert_eq!(state().refused, 2);
        click(cards[4]);
        assert!(!state().held);

        // Slide to confirm: dragged part of the way it springs back;
        // dragged to the end (left, right to left) it is confirmed.
        let r = cards[5];
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h - 40.0);
        let forward = if arabic { -1.0 } else { 1.0 };
        keys.point((x, y));
        keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
        keys.send(WM_MOUSEMOVE, 1, keys.at(x + forward * 60.0, y));
        let part = state().slid;
        assert!(part > 0.2 && part < 0.6, "{arabic}: {part}");
        keys.send(WM_LBUTTONUP, 0, keys.at(x + forward * 60.0, y));
        assert!(!state().slide_confirmed);
        still(&ui);
        assert_eq!(state().slid, 0.0);
        keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
        keys.send(WM_MOUSEMOVE, 1, keys.at(x - forward * 30.0, y));
        assert_eq!(state().slid, 0.0, "not back past the start");
        keys.send(WM_MOUSEMOVE, 1, keys.at(x + forward * 400.0, y));
        assert_eq!(state().slid, 1.0);
        keys.send(WM_LBUTTONUP, 0, keys.at(x + forward * 400.0, y));
        assert!(state().slide_confirmed);
        click(cards[5]);
        assert!(!state().slide_confirmed, "a click starts it again");
        still(&ui);
        // A click on it before then is refused.
        click(cards[5]);
        assert_eq!(state().refused, 3);

        // Magnetic: the pointer near a button's end edge pulls it that way
        // (nearly 3 DIP); off the buttons they go back.
        let r = cards[6];
        let buttons = gallery.micro_buttons();
        assert_eq!(buttons.len(), 4);
        // The start button is at the start edge: right, right to left.
        assert_eq!(buttons[0].x > buttons[3].x, arabic);
        let left = if arabic { buttons[3] } else { buttons[0] };
        keys.point((left.x + left.w - 2.0, left.y + left.h / 2.0));
        let pulled = state().pulled;
        let which = if arabic { 3 } else { 0 };
        assert!(
            pulled[which].0 > 2.0 && pulled[which].0 <= MAGNETIC,
            "{pulled:?}"
        );
        assert!(pulled
            .iter()
            .enumerate()
            .all(|(i, p)| i == which || *p == (0.0, 0.0)));
        keys.point((r.x + 4.0, r.y + 4.0));
        still(&ui);
        assert!(state().pulled.iter().all(|p| *p == (0.0, 0.0)));

        // Glare: the light's middle follows the pointer.
        let r = cards[7];
        keys.point((r.x + 50.0, r.y + 60.0));
        let (gx, gy) = state().glare;
        assert!(
            (gx - 50.0).abs() < 1.0 && (gy - 60.0).abs() < 1.0,
            "{gx} {gy}"
        );
        keys.point(away);

        // The keyboard: Enter on the morph card, Space held on the hold
        // card, the arrows on the slide card. (The focus is where the last
        // click left it.)
        keys.focus();
        for tab in 0.. {
            keys.press(VK_TAB.0);
            if keys.ringed(cards[0]) {
                break;
            }
            assert!(tab < 12, "Tab reaches the first card");
        }
        keys.press(VK_RETURN.0);
        assert_ne!(state().icons, icons);
        for _ in 0..4 {
            keys.press(VK_TAB.0);
        }
        assert!(keys.ringed(cards[4]));
        keys.press(VK_RETURN.0);
        assert_eq!(state().refused, 4, "Enter alone is refused");
        keys.send(WM_KEYDOWN, usize::from(VK_SPACE.0), 1);
        let g = gallery.clone();
        assert!(ui
            .run_until(move || g.micro().unwrap().held, Duration::from_secs(3))
            .unwrap());
        keys.send(WM_KEYUP, usize::from(VK_SPACE.0), 1 | (1 << 30) | (1 << 31));
        assert!(state().held);
        keys.press(VK_TAB.0);
        assert!(keys.ringed(cards[5]));
        let (ahead, back) = if arabic {
            (VK_LEFT.0, VK_RIGHT.0)
        } else {
            (VK_RIGHT.0, VK_LEFT.0)
        };
        keys.press(ahead);
        keys.press(ahead);
        keys.press(back);
        assert_eq!(state().slid, 0.25);
        for _ in 0..3 {
            keys.press(ahead);
        }
        assert!(state().slide_confirmed);
        // The go button's arrow comes forward with the focus ring.
        for _ in 0..4 {
            keys.shifted(VK_TAB.0);
        }
        assert!(keys.ringed(cards[1]));
        assert_eq!(state().arrow, ARROW_STEP);
        keys.press(VK_TAB.0);
        assert_eq!(state().arrow, 0.0);

        rest(&ui, &gallery);
        assert_eq!(gallery.reading(), at_rest(arabic));
        quiet(&ui);
        drop(gallery);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// A live widget of a widgets' page, by the name assistive technology
/// reads, and where it is.
fn find(gallery: &Gallery, name: &str) -> (Access, Rect) {
    gallery
        .access()
        .into_iter()
        .find(|(a, _)| a.name == name)
        .unwrap_or_else(|| panic!("no {name:?}"))
}

fn value(gallery: &Gallery, name: &str) -> f64 {
    find(gallery, name).0.range.expect("a range").value
}

/// F1.8: each widgets' page is built in both languages and both themes and
/// comes to rest, its counter at 0 and 0; at rest nothing is painted or
/// started (forever animations run in the compositor, started once).
#[test]
fn the_widget_pages_come_to_rest() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, _) in LOOKS {
        for page in Which::ALL.into_iter().filter(|w| w.widgets()) {
            let gallery = open_on(&ui, arabic, theme, page);
            rest(&ui, &gallery);
            assert_eq!(gallery.reading(), at_rest(arabic), "{page:?}");
            assert!(!gallery.access().is_empty(), "{page:?}");
            if !arabic && theme == Theme::Dark {
                quiet(&ui);
            }
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.8: a progress ring fills from the top, clockwise; right to left,
/// anticlockwise. The try-it ring, 40 % full, covers the quarter after the
/// top and the one after that (to 144°), and leaves the other side empty:
/// the left, or the right right to left.
#[test]
fn a_progress_ring_fills_from_the_top() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Progress);
        rest(&ui, &g);
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        // Square: the ring, not the bar beside it at the same value.
        let (_, r) = g
            .access()
            .into_iter()
            .find(|(a, r)| {
                a.range.is_some_and(|v| (v.value - 0.4).abs() < 1e-6) && (r.w - r.h).abs() < 0.5
            })
            .expect("the try-it ring");
        let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
        let scale = g.window().scale();
        let (x, y) = centre(r);
        let d = (r.w - RING_STROKE) / 2.0 * std::f32::consts::FRAC_1_SQRT_2;
        // The accent (#7C6CFF): blue, not grey, round the point.
        let accent = |px: f32, py: f32| {
            (-1..=1).any(|k| {
                let [red, _, blue] =
                    image.rgb(((px * scale) as i32) + k, ((py * scale) as i32) + k);
                blue > 180 && red < 170
            })
        };
        let (before, after) = if arabic {
            (x + d, x - d)
        } else {
            (x - d, x + d)
        };
        assert!(
            !accent(before, y - d),
            "{arabic}: the quarter before the top"
        );
        assert!(accent(after, y - d), "{arabic}: the quarter after the top");
        assert!(accent(after, y + d), "{arabic}: the quarter after that");
        assert!(!accent(before, y + d), "{arabic}: the far side");
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F3.2: a busy bar's crossing part shows only on its track: never past
/// either end, as it comes in and as it leaves, left to right and right to
/// left. The Bars card's bars are pictures only (not in the accessibility
/// tree): the full one is the accent's run as long as the try-it bar, and
/// the busy bar is the next track under it, its ends the same.
#[test]
fn a_busy_bar_shows_only_on_its_track() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let accent = |image: &common::Image, x: i32, y: i32| {
        let [red, _, blue] = image.rgb(x, y);
        blue > 180 && red < 170
    };
    // The track or the accent, not the card under them.
    let drawn = |image: &common::Image, x: i32, y: i32| image.rgb(x, y)[0] > 35;
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Progress);
        rest(&ui, &g);
        let scale = g.window().scale();
        let (_, tried) = g
            .access()
            .into_iter()
            .find(|(a, r)| a.role == Role::ProgressBar && r.w > 4.0 * r.h)
            .expect("the try-it bar");
        let long = (tried.w * scale).round() as i32;
        let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
        let mut full = None;
        'rows: for y in 0..image.height {
            let mut x = 0;
            while x < image.width {
                if accent(&image, x, y) {
                    let from = x;
                    while x < image.width && accent(&image, x, y) {
                        x += 1;
                    }
                    if (x - from - long).abs() <= 3 {
                        full = Some((from, x, y));
                        break 'rows;
                    }
                }
                x += 1;
            }
        }
        let (left, right, top) = full.expect("the full bar");
        let middle = (left + right) / 2;
        let gap = (top + 2..top + 200)
            .find(|&y| !drawn(&image, middle, y))
            .expect("the full bar's foot");
        let rows: Vec<i32> = (gap..gap + 200)
            .skip_while(|&y| !drawn(&image, middle, y))
            .take_while(|&y| drawn(&image, middle, y))
            .collect();
        let y = rows[rows.len() / 2];
        let mut seen = 0;
        // Two sweeps' worth of pictures.
        for _ in 0..30 {
            ui.run_until(|| false, Duration::from_millis(100)).unwrap();
            let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
            if (left + 2..right - 2).any(|x| accent(&image, x, y)) {
                seen += 1;
            }
            for x in (left - 12..left - 1).chain(right + 1..right + 12) {
                assert!(
                    !accent(&image, x, y),
                    "{arabic}: the bar's colour at {x}, its track {left}..{right}"
                );
            }
        }
        assert!(seen > 0, "{arabic}: the crossing part was never seen");
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.8: the widgets answer the pointer and the keyboard, left to right
/// and right to left.
#[test]
fn the_widgets_answer_the_pointer_and_the_keyboard() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let click = |g: &Gallery, r: Rect| {
        let (x, y) = centre(r);
        g.click(x, y).unwrap();
    };
    // One Gallery at a time: two on one thread would count each other's
    // counter as painting.
    let checked = |g: &Gallery, name: &str| find(g, name).0.checked;
    let selected = |g: &Gallery, name: &str| find(g, name).0.selected;

    // Switches and check boxes: a click turns them over; the check box
    // over three turns them all on, and is mixed when they differ.
    let g = open_on(&ui, false, Theme::Dark, Which::Choices);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    assert_eq!(checked(&g, "Start with Windows"), Some(Checked::On));
    click(&g, find(&g, "Start with Windows").1);
    assert_eq!(checked(&g, "Start with Windows"), Some(Checked::Off));
    click(&g, find(&g, "All notifications").1);
    for name in ["All notifications", "Temperatures", "Updates", "Game mode"] {
        assert_eq!(checked(&g, name), Some(Checked::On), "{name}");
    }
    click(&g, find(&g, "Updates").1);
    assert_eq!(checked(&g, "All notifications"), Some(Checked::Mixed));
    // Space turns the focused one over; Enter does not.
    keys.press(VK_SPACE.0);
    assert_eq!(checked(&g, "Updates"), Some(Checked::On));
    keys.press(VK_RETURN.0);
    assert_eq!(checked(&g, "Updates"), Some(Checked::On));
    assert_eq!(checked(&g, "All notifications"), Some(Checked::On));
    // Radio buttons: a click chooses; the arrow keys move the choice.
    click(&g, find(&g, "Dark").1);
    assert_eq!(selected(&g, "Dark"), Some(true));
    keys.press(VK_DOWN.0);
    assert_eq!(selected(&g, "Light"), Some(true));
    assert_eq!(selected(&g, "Dark"), Some(false));
    keys.press(VK_DOWN.0);
    assert_eq!(selected(&g, "As in Windows"), Some(true), "round again");
    rest(&ui, &g);

    drop(g);

    // Segments and tabs: a click chooses; the arrows, Home and End move;
    // the panel under the tabs shows the chosen tab's line.
    let g = open_on(&ui, false, Theme::Dark, Which::Segments);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    assert_eq!(selected(&g, "Week"), Some(true));
    click(&g, find(&g, "Month").1);
    assert_eq!(selected(&g, "Month"), Some(true));
    keys.press(VK_LEFT.0);
    assert_eq!(selected(&g, "Week"), Some(true));
    keys.press(VK_HOME.0);
    assert_eq!(selected(&g, "Day"), Some(true));
    keys.press(VK_END.0);
    assert_eq!(selected(&g, "Month"), Some(true));
    let panel = |g: &Gallery, line: &str| g.access().iter().any(|(a, _)| a.name == line);
    assert!(panel(&g, "The language and starting with Windows"));
    click(&g, find(&g, "Shortcuts").1);
    assert_eq!(selected(&g, "Shortcuts"), Some(true));
    assert_eq!(selected(&g, "General"), Some(false));
    assert!(panel(&g, "The keys that open each part of VANTA"));
    assert!(!panel(&g, "The language and starting with Windows"));
    rest(&ui, &g);

    drop(g);

    // Values: a slider jumps to the click and steps with the keys; a
    // double click puts it back; a range's thumbs never cross; a stepper's
    // + and − parts and keys; a slide to confirm springs back short of its
    // end, refuses a click and is confirmed by the keys, and stays so.
    let g = open_on(&ui, false, Theme::Dark, Which::Values);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let (_, r) = find(&g, "Volume");
    g.click(r.x + 10.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, "Volume"), 0.0);
    keys.press(VK_RIGHT.0);
    assert_eq!(value(&g, "Volume"), 10.0);
    keys.press(VK_END.0);
    assert_eq!(value(&g, "Volume"), 100.0);
    let end = (r.x + r.w - 10.0, r.y + r.h / 2.0);
    g.click(end.0, end.1).unwrap();
    g.click(end.0, end.1).unwrap();
    assert_eq!(value(&g, "Volume"), 50.0, "a double click");
    let (_, r) = find(&g, "From");
    g.click(r.x + 10.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, "From"), 20.0);
    keys.press(VK_END.0);
    assert_eq!(value(&g, "From"), 75.0, "up to the other thumb");
    assert_eq!(value(&g, "To"), 75.0);
    let (_, r) = find(&g, "Fans");
    g.click(r.x + r.w - 8.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, "Fans"), 4.0);
    g.click(r.x + 8.0, r.y + r.h / 2.0).unwrap();
    g.click(r.x + 8.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, "Fans"), 2.0);
    keys.press(VK_UP.0);
    assert_eq!(value(&g, "Fans"), 3.0);
    keys.press(VK_HOME.0);
    assert_eq!(value(&g, "Fans"), 0.0);
    let reset = "Reset everything";
    let (a, r) = find(&g, reset);
    assert_eq!(a.role, Role::Slider);
    assert_eq!(
        a.range.map(|r| (r.min, r.max, r.step)),
        Some((0.0, 100.0, 25.0))
    );
    let thumb = (r.x + 20.0, r.y + r.h / 2.0);
    keys.point(thumb);
    keys.button(thumb, true);
    keys.send(WM_MOUSEMOVE, 1, keys.at(thumb.0 + 60.0, thumb.1));
    let part = value(&g, reset);
    assert!(part > 20.0 && part < 40.0, "{part}");
    keys.button((thumb.0 + 60.0, thumb.1), false);
    still(&ui);
    assert_eq!(value(&g, reset), 0.0, "springs back");
    // A click alone shakes the thumb and leaves it where it is.
    g.click(thumb.0, thumb.1).unwrap();
    still(&ui);
    assert_eq!(value(&g, reset), 0.0);
    keys.press(VK_RETURN.0);
    assert_eq!(value(&g, reset), 0.0, "nor Enter");
    for want in [25.0, 50.0, 75.0, 100.0] {
        keys.press(VK_RIGHT.0);
        assert_eq!(value(&g, reset), want);
    }
    still(&ui);
    keys.press(VK_LEFT.0);
    g.click(thumb.0, thumb.1).unwrap();
    still(&ui);
    assert_eq!(value(&g, reset), 100.0, "confirmed, it stays");
    rest(&ui, &g);

    drop(g);

    // Progress: the bar and the ring follow the slider; the spinner shows
    // only after its delay, and goes when the wait is over.
    let g = open_on(&ui, false, Theme::Dark, Which::Progress);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let (_, r) = find(&g, "Progress");
    g.click(r.x + r.w - 10.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, "Progress"), 100.0);
    let copying: Vec<f64> = g
        .access()
        .into_iter()
        .filter(|(a, _)| a.name == "Copying")
        .map(|(a, _)| a.range.unwrap().value)
        .collect();
    assert_eq!(copying, [1.0, 1.0]);
    click(&g, find(&g, "Load").1);
    let loading = |g: &Gallery| g.access().iter().any(|(a, _)| a.name == "Loading");
    let h = g.clone();
    assert!(ui
        .run_until(move || loading(&h), Duration::from_secs(1))
        .unwrap());
    let h = g.clone();
    assert!(ui
        .run_until(move || !loading(&h), Duration::from_secs(5))
        .unwrap());
    rest(&ui, &g);

    drop(g);

    // Labels: a chip turns over; a tooltip comes after a rest, moves to
    // the next button at once, and Escape hides it.
    let g = open_on(&ui, false, Theme::Dark, Which::Labels);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    assert_eq!(checked(&g, "Graphics card"), Some(Checked::Off));
    click(&g, find(&g, "Graphics card").1);
    assert_eq!(checked(&g, "Graphics card"), Some(Checked::On));
    let (_, pause) = find(&g, "Pause");
    keys.point(centre(pause));
    assert_eq!(g.tooltip(), None, "not at once");
    ui.run_until(|| false, Duration::from_millis(700)).unwrap();
    let first = g.tooltip().expect("a tooltip");
    assert!(first.y >= pause.y + pause.h, "{first:?} under {pause:?}");
    let (_, play) = find(&g, "Play");
    keys.point(centre(play));
    ui.run_until(|| false, Duration::from_millis(50)).unwrap();
    let moved = g.tooltip().expect("still a tooltip");
    // Off every screen, Windows brings both into the nearest work area at
    // its start edge (F1.11; `popup.rs` tests where a tooltip goes by an
    // element on the screen): it changed to the next button's, in there.
    let work = work_in_window(&g);
    assert_ne!(moved, first, "moved to the next button");
    assert!(
        moved.x >= work.x && moved.x + moved.w <= work.x + work.w,
        "{moved:?} in {work:?}"
    );
    keys.press(VK_ESCAPE.0);
    assert_eq!(g.tooltip(), None);
    keys.point((4.0, 4.0));
    rest(&ui, &g);

    drop(g);

    // Settings: a row is pressed anywhere to turn its switch over, and the
    // switch is read with the row's caption; a disclosure shows what it
    // holds.
    let g = open_on(&ui, false, Theme::Dark, Which::Settings);
    rest(&ui, &g);
    let (a, r) = find(&g, "Start with Windows");
    assert_eq!(a.checked, Some(Checked::On));
    assert_eq!(
        a.description,
        "VANTA starts beside the clock when you sign in"
    );
    g.click(r.x - 200.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(checked(&g, "Start with Windows"), Some(Checked::Off));
    let (a, header) = find(&g, "Advanced");
    assert_eq!(a.expanded, Some(false));
    click(&g, header);
    assert_eq!(find(&g, "Advanced").0.expanded, Some(true));
    let (_, log) = find(&g, "Keep a log file");
    assert!(log.y >= header.y + header.h, "{log:?} under {header:?}");
    click(&g, log);
    assert_eq!(checked(&g, "Keep a log file"), Some(Checked::On));
    click(&g, header);
    assert_eq!(find(&g, "Advanced").0.expanded, Some(false));
    rest(&ui, &g);

    drop(g);

    // Right to left: the arrows of a slider turn round.
    let g = open_on(&ui, true, Theme::Dark, Which::Values);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let volume = vanta::i18n::tr("Volume");
    let (_, r) = find(&g, volume);
    g.click(r.x + 10.0, r.y + r.h / 2.0).unwrap();
    assert_eq!(value(&g, volume), 100.0, "the start is on the right");
    keys.press(VK_RIGHT.0);
    assert_eq!(value(&g, volume), 90.0);
    // A slide to confirm goes left: its keys turn round, and a drag to the
    // left end confirms it.
    let reset = vanta::i18n::tr("Reset everything");
    let (_, r) = find(&g, reset);
    let thumb = (r.x + r.w - 20.0, r.y + r.h / 2.0);
    g.click(thumb.0, thumb.1).unwrap();
    keys.press(VK_RIGHT.0);
    assert_eq!(value(&g, reset), 0.0, "not back past the start");
    keys.press(VK_LEFT.0);
    assert_eq!(value(&g, reset), 25.0);
    still(&ui);
    keys.point(thumb);
    keys.button(thumb, true);
    keys.send(WM_MOUSEMOVE, 1, keys.at(thumb.0 - 60.0, thumb.1));
    keys.send(WM_MOUSEMOVE, 1, keys.at(thumb.0 - 400.0, thumb.1));
    keys.button((thumb.0 - 400.0, thumb.1), false);
    still(&ui);
    assert_eq!(value(&g, reset), 100.0);
    rest(&ui, &g);
    drop(g);
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// Whether a live widget named `name` is there (an open popup's).
fn shows(g: &Gallery, name: &str) -> bool {
    g.access().iter().any(|(a, _)| a.name == name)
}

/// The work area of the monitor nearest the Gallery's window, in the
/// window's DIPs.
fn work_in_window(g: &Gallery) -> Rect {
    let hwnd = g.window().hwnd().expect("a window");
    let s = g.window().scale();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut origin = POINT::default();
    // SAFETY: plain queries of this thread's window; the structure says
    // its size.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    let w = info.rcWork;
    Rect::new(
        (w.left - origin.x) as f32 / s,
        (w.top - origin.y) as f32 / s,
        (w.right - w.left) as f32 / s,
        (w.bottom - w.top) as f32 / s,
    )
}

/// F1.9: a field takes text and says when it is wrong; a search field
/// empties on Escape; a select's list opens, moves and chooses, and a
/// letter chooses with it closed; a combo box narrows its list as it is
/// typed in; a menu's check item turns over and its submenu opens from the
/// keyboard; a context menu opens at the pointer and from the keyboard; a
/// dialog is as wide as Windows' and holds the page until it is answered,
/// its danger action only when held; a toast comes and goes when dragged
/// away.
#[test]
fn the_fields_lists_and_dialogs_answer() {
    let _only = common::exclusive();
    let _pointer = common::Pointer::away();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let value = |g: &Gallery, name: &str| find(g, name).0.value.unwrap_or_default();

    let g = open_on(&ui, false, Theme::Dark, Which::Fields);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    click_on(&g, "Profile name");
    type_in(&keys, "Quiet");
    assert_eq!(value(&g, "Profile name"), "Quiet");
    keys.ctrl(u16::from(b'A'));
    keys.press(VK_BACK.0);
    settle(&ui);
    assert_eq!(value(&g, "Profile name"), "");
    assert_eq!(
        find(&g, "Profile name").0.description,
        "A profile needs a name."
    );
    type_in(&keys, "Q");
    settle(&ui);
    assert_eq!(
        find(&g, "Profile name").0.description,
        "For example, Quiet evening",
        "the note goes"
    );
    click_on(&g, "Search the settings");
    type_in(&keys, "fan");
    assert_eq!(value(&g, "Search the settings"), "fan");
    keys.press(VK_ESCAPE.0);
    assert_eq!(value(&g, "Search the settings"), "");
    // The text area: Enter starts a line; Up goes to the line above, in
    // the same place.
    click_on(&g, "Quick notes");
    type_in(&keys, "milk");
    keys.press(VK_RETURN.0);
    type_in(&keys, "eggs");
    assert_eq!(value(&g, "Quick notes"), "milk\neggs");
    keys.press(VK_UP.0);
    type_in(&keys, "!");
    assert_eq!(value(&g, "Quick notes"), "milk!\neggs");
    keys.press(VK_DOWN.0);
    keys.press(VK_HOME.0);
    type_in(&keys, "+");
    assert_eq!(value(&g, "Quick notes"), "milk!\n+eggs");
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);

    let g = open_on(&ui, false, Theme::Dark, Which::Lists);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    // The select: its list opens on the chosen option; Down and Enter
    // choose the next.
    assert_eq!(value(&g, "Position"), "Top right");
    click_on(&g, "Position");
    settle(&ui);
    assert_eq!(find(&g, "Position").0.expanded, Some(true));
    assert_eq!(find(&g, "Top right").0.selected, Some(true));
    keys.press(VK_DOWN.0);
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(value(&g, "Position"), "Bottom left");
    assert_eq!(find(&g, "Position").0.expanded, Some(false));
    // Closed, a letter chooses the next option it starts.
    keys.char('t');
    assert_eq!(value(&g, "Position"), "Top left");
    keys.char('t');
    assert_eq!(value(&g, "Position"), "Top right");
    // The combo box: typing narrows the list; Down and Enter choose.
    click_on(&g, "Font");
    type_in(&keys, "cas");
    settle(&ui);
    let options: Vec<String> = g
        .access()
        .into_iter()
        .filter(|(a, _)| a.role == Role::ListItem)
        .map(|(a, _)| a.name)
        .collect();
    assert_eq!(options, ["Cascadia Code"]);
    keys.press(VK_DOWN.0);
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(value(&g, "Font"), "Cascadia Code");
    assert!(!shows(&g, "Cascadia Code"), "the list closed");
    // The menu: a check item turns over and the menu closes; the submenu
    // opens from the keyboard.
    click_on(&g, "More");
    settle(&ui);
    assert_eq!(find(&g, "Show the overlay").0.checked, Some(Checked::On));
    click_on(&g, "Show the overlay");
    settle(&ui);
    assert!(!shows(&g, "Show the overlay"), "the menu closed");
    click_on(&g, "More");
    settle(&ui);
    assert_eq!(find(&g, "Show the overlay").0.checked, Some(Checked::Off));
    for _ in 0..6 {
        keys.press(VK_DOWN.0);
    }
    keys.press(VK_RIGHT.0);
    settle(&ui);
    assert_eq!(find(&g, "Readings").0.expanded, Some(true));
    assert!(shows(&g, "Frame rate"));
    keys.press(VK_LEFT.0);
    settle(&ui);
    assert!(!shows(&g, "Frame rate"), "Left closes the submenu");
    assert!(shows(&g, "Readings"));
    keys.press(VK_ESCAPE.0);
    settle(&ui);
    assert!(!shows(&g, "Readings"));
    // The context menu: from the pointer, and from the keyboard. The test's
    // window is off every screen: Windows brings a menu from it into the
    // nearest work area, at its start edge, as it brings its own (F1.11;
    // `popup.rs` tests where menus go by elements on the screen).
    let work = work_in_window(&g);
    let inside = |r: Rect| {
        r.x >= work.x
            && r.y >= work.y
            && r.x + r.w <= work.x + work.w
            && r.y + r.h <= work.y + work.h
    };
    let (_, row) = find(&g, "Quiet evening");
    keys.context(Some(centre(row)));
    settle(&ui);
    let (_, duplicate) = find(&g, "Duplicate");
    assert!(
        inside(duplicate) && duplicate.x - work.x < 16.0,
        "{duplicate:?} at the start of {work:?}"
    );
    keys.press(VK_ESCAPE.0);
    settle(&ui);
    assert!(!shows(&g, "Duplicate"));
    click(&g, row);
    keys.context(None);
    settle(&ui);
    let (_, duplicate) = find(&g, "Duplicate");
    assert!(inside(duplicate), "{duplicate:?} in {work:?}");
    keys.press(VK_ESCAPE.0);
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);

    let g = open_on(&ui, false, Theme::Dark, Which::Dialogs);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    // The popover opens under its button and a click elsewhere closes it.
    let (_, fans) = find(&g, "Fans");
    click(&g, fans);
    settle(&ui);
    let open: Vec<(Access, Rect)> = g
        .access()
        .into_iter()
        .filter(|(a, _)| a.name == "Fans" && a.role == Role::Group)
        .collect();
    assert_eq!(open.len(), 1, "the popover");
    assert!(
        open[0].1.y > fans.y + fans.h,
        "{:?} under {fans:?}",
        open[0].1
    );
    g.click(1000.0, 700.0).unwrap();
    settle(&ui);
    assert_eq!(
        g.access().iter().filter(|(a, _)| a.name == "Fans").count(),
        1
    );
    // A dialog: as wide as Windows' (320 to 548), centred; the page under
    // it takes nothing; Escape closes it.
    click_on(&g, "Restore defaults");
    settle(&ui);
    let (d, r) = find(&g, "Restore the default settings?");
    assert_eq!(d.role, Role::Dialog);
    assert!((320.0..=548.0).contains(&r.w), "{r:?}");
    let (w, _) = g.window().size();
    assert!(
        (r.x + r.w / 2.0 - w / 2.0).abs() < 1.0,
        "{r:?} centred in {w}"
    );
    click(&g, fans);
    settle(&ui);
    assert_eq!(
        g.access().iter().filter(|(a, _)| a.name == "Fans").count(),
        1,
        "the page under a dialog takes no click"
    );
    keys.press(VK_ESCAPE.0);
    settle(&ui);
    assert!(!shows(&g, "Restore the default settings?"));
    // Its danger action: a click does nothing; held, it is chosen.
    click_on(&g, "Delete profile");
    settle(&ui);
    let (_, delete) = find(&g, "Hold to delete");
    click(&g, delete);
    settle(&ui);
    assert!(
        shows(&g, "Delete the “Quiet evening” profile?"),
        "a click does not delete"
    );
    keys.point(centre(delete));
    keys.button(centre(delete), true);
    wait(&ui, 900);
    keys.button(centre(delete), false);
    settle(&ui);
    assert!(
        !shows(&g, "Delete the “Quiet evening” profile?"),
        "held, it is chosen"
    );
    // A toast: it comes, and dragged a third of its width to the end it
    // goes.
    click_on(&g, "Saved");
    settle(&ui);
    let (t, r) = find(&g, "Clip saved");
    assert_eq!(t.role, Role::Status);
    assert!(
        r.y + r.h > 600.0 && r.x + r.w > w - 40.0,
        "{r:?} at the bottom end"
    );
    let from = (r.x + 40.0, r.y + r.h / 2.0);
    keys.point(from);
    keys.button(from, true);
    keys.send(WM_MOUSEMOVE, 1, keys.at(from.0 + 60.0, from.1));
    keys.send(WM_MOUSEMOVE, 1, keys.at(from.0 + r.w / 2.0, from.1));
    keys.button((from.0 + r.w / 2.0, from.1), false);
    settle(&ui);
    assert!(!shows(&g, "Clip saved"), "dragged away");
    // A critical one is an alert and stays.
    click_on(&g, "Critical");
    settle(&ui);
    assert_eq!(find(&g, "The fan service stopped").0.role, Role::Alert);
    keys.point((4.0, 4.0));
    wait(&ui, 6000);
    assert!(shows(&g, "The fan service stopped"), "it stays");
    drop(g);
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// The rows of the Long lists page's list named `name` that are made, with
/// where they are.
fn made(g: &Gallery, starts: &str) -> Vec<(Access, Rect)> {
    g.access()
        .into_iter()
        .filter(|(a, _)| a.name.starts_with(starts))
        .collect()
}

/// The name of what has the focus.
fn focused(g: &Gallery) -> String {
    let node = g.window().focused().expect("a node has the focus");
    g.access()
        .into_iter()
        .find(|(a, _)| a.node == node)
        .map(|(a, _)| a.name)
        .unwrap_or_default()
}

/// F1.9: the Long lists page makes only the rows near the view, a screen
/// before and after those on show, and as the wheel goes, the rows where it
/// went; the current row stays made. The list is one tab stop: a click
/// makes a row current, the keys move it (Down, Page Down, End, Home) and
/// bring it into view, and Tab leaves the list. The grid's arrows across
/// follow the way they point. Its cells show icons drawn once for all of
/// their kind: those made two pages down add no surface.
#[test]
fn the_long_lists_make_only_what_shows() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let g = open_on(&ui, false, Theme::Dark, Which::Long);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let (list, view) = find(&g, "Clips");
    assert_eq!(list.role, Role::List);
    let on_show = (view.h / 56.0).ceil() as usize;
    let rows = made(&g, "Clip ");
    assert_eq!(rows[0].0.name, "Clip 1");
    assert!(
        (on_show..=2 * on_show + 2).contains(&rows.len()),
        "{} made with {on_show} on show",
        rows.len()
    );
    // Clicked, a row is the current one and takes the focus.
    click_on(&g, "Clip 3");
    settle(&ui);
    assert_eq!(focused(&g), "Clip 3");
    keys.press(VK_DOWN.0);
    settle(&ui);
    assert_eq!(focused(&g), "Clip 4");
    // The wheel: the rows where it went are made, those far behind are
    // used again; the current row stays.
    for _ in 0..40 {
        keys.wheel(centre(view), -120);
        settle(&ui);
    }
    let offset = find(&g, "Clips").0.range.expect("a range").value as f32;
    assert!(offset > 1000.0, "scrolled to {offset}");
    let rows = made(&g, "Clip ");
    let first = (offset / 56.0) as usize + 1;
    for i in first..first + on_show {
        assert!(
            rows.iter().any(|(a, _)| a.name == format!("Clip {i}")),
            "Clip {i} on show at {offset}"
        );
    }
    assert!(rows.len() <= 3 * on_show + 4, "{} made", rows.len());
    assert!(
        rows.iter().any(|(a, _)| a.name == "Clip 4"),
        "the current row stays made"
    );
    // The keys move the current row and bring it into view.
    keys.press(VK_DOWN.0);
    settle(&ui);
    assert_eq!(focused(&g), "Clip 5");
    let (_, r) = find(&g, "Clip 5");
    assert!(
        r.y >= view.y - 0.5 && r.y + r.h <= view.y + view.h + 0.5,
        "{r:?} in {view:?}"
    );
    keys.press(VK_NEXT.0);
    settle(&ui);
    let page = (view.h / 56.0).floor() as usize - 1;
    assert_eq!(focused(&g), format!("Clip {}", 5 + page));
    keys.press(VK_END.0);
    settle(&ui);
    assert_eq!(focused(&g), "Clip 300");
    let (_, r) = find(&g, "Clip 300");
    assert!(r.y + r.h <= view.y + view.h + 0.5, "{r:?} in {view:?}");
    keys.press(VK_HOME.0);
    settle(&ui);
    assert_eq!(focused(&g), "Clip 1");
    // One tab stop: Tab leaves the list, Shift+Tab comes back to its row.
    keys.press(VK_TAB.0);
    assert!(!focused(&g).starts_with("Clip "), "{}", focused(&g));
    keys.shifted(VK_TAB.0);
    assert_eq!(focused(&g), "Clip 1");
    // With no clips, the list's place shows the empty state; unticked, the
    // rows come back.
    click_on(&g, "No clips");
    settle(&ui);
    assert!(made(&g, "Clip ").is_empty());
    find(&g, "No clips yet: the ones you save show here.");
    find(&g, "Record a clip");
    click_on(&g, "No clips");
    settle(&ui);
    assert_eq!(made(&g, "Clip ")[0].0.name, "Clip 1");
    assert!(named(&g, "Record a clip").is_empty());
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);

    // The grid, right to left: Left goes on, Right back, Down a line.
    let g = open_on(&ui, true, Theme::Dark, Which::Long);
    // A cell is named by its place, as a clip is.
    let name = |i: usize| vanta::i18n::trf("Icon {}", &[&(i + 1)]);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let cells = || {
        made(&g, "")
            .iter()
            .filter(|(c, _)| c.role == Role::Button && (0..300).any(|i| name(i) == c.name))
            .count()
    };
    click_on(&g, &name(1));
    settle(&ui);
    assert_eq!(focused(&g), name(1));
    keys.press(VK_LEFT.0);
    settle(&ui);
    assert_eq!(focused(&g), name(2));
    keys.press(VK_RIGHT.0);
    keys.press(VK_RIGHT.0);
    settle(&ui);
    assert_eq!(focused(&g), name(0));
    let (_, a) = find(&g, &name(0));
    let columns = made(&g, "")
        .iter()
        .filter(|(c, r)| {
            c.role == Role::Button && (r.y - a.y).abs() < 1.0 && (0..300).any(|i| name(i) == c.name)
        })
        .count();
    assert!(columns > 1, "{columns} a line");
    keys.press(VK_DOWN.0);
    settle(&ui);
    assert_eq!(focused(&g), name(columns));
    let (_, b) = g
        .access()
        .into_iter()
        .find(|(c, _)| Some(c.node) == g.window().focused())
        .unwrap();
    assert!(b.y > a.y && (b.x - a.x).abs() < 1.0, "{b:?} under {a:?}");
    // A cell's icon is the drawing every icon of its kind shares, not a
    // surface of its own (each about 130 KB of private bytes on WARP: a
    // surface a cell took the page to 100 MB against the F1 budget's 60).
    // Two pages down make the cells of one more screen, and no surface.
    let before = (cells(), ui.surfaces().live());
    keys.press(VK_NEXT.0);
    keys.press(VK_NEXT.0);
    settle(&ui);
    let after = (cells(), ui.surfaces().live());
    assert!(
        after.0 >= before.0 + 2 * columns && after.1 <= before.1 + 2,
        "cells and surfaces {before:?}, then {after:?}"
    );
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// The F1 budget's scroll (`03`): the Long lists page's clips turned by
/// the wheel without a pause, down and back, while `cargo xtask measure
/// --frames --run` counts the compositor's frames between the lines
/// `frames: start` and `frames: stop`. It says how long the UI thread took
/// for its longest step (the wheel to the rows laid out where it went).
/// The window shows on the main display (the compositor makes no frames
/// for what nobody sees), without taking the focus; full motion, whatever
/// Windows says, so the wheel moves the list with its spring. The list is
/// the area that must change at every refresh (`frames: area`).
/// The control: `VANTA_FRAMES_PAUSE=<ms>` waits that long between notches
/// instead of 50 ms and `VANTA_FRAMES_NOTCHES=<n>` turns n each way instead
/// of 40 (many more, and the desktop guard ends the test);
/// with the list at rest between notches, the count must find drops.
/// The numbers in what assistive technology reads, in order.
fn numbers(text: &str) -> Vec<f32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// Each of `got` within one of `want`.
fn near(got: &[f32], want: [f32; 2]) -> bool {
    got.len() == 2 && (got[0] - want[0]).abs() <= 1.0 && (got[1] - want[1]).abs() <= 1.0
}

/// The point `(x, y)` DIPs of the page.
fn at(x: f32, y: f32) -> Rect {
    Rect {
        x,
        y,
        w: 0.0,
        h: 0.0,
    }
}

/// F1.9: the accent colours are one tab stop and choose with the pointer
/// and the arrows (the way they point, right to left too); the picker
/// follows them and they follow it. Its hex field takes three or six
/// digits, with or without `#`, and says what it cannot read; its hue and
/// square answer the pointer and the keys, mirrored right to left, and the
/// square shows the colours it says (read back from the window). The
/// eyedropper is on until Escape, which gives the colour back.
#[test]
fn the_colours_answer() {
    use vanta::i18n::tr;
    use vanta_ui::widgets::colour::Hsv;
    use vanta_ui::widgets::Checked;
    let _only = common::exclusive();
    // A test takes no one's clicks: the eyedropper hears only its window.
    vanta_ui::widgets::allow_hooks(false);
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let text = |g: &Gallery, name: &str| find(g, tr(name)).0.value.unwrap_or_default();
    let chosen = |g: &Gallery, name: &str| find(g, tr(name)).0.selected == Some(true);
    const NAMES: [&str; 7] = ["Violet", "Blue", "Teal", "Green", "Amber", "Orange", "Pink"];
    let square_name = "Saturation and brightness";

    let g = open_on(&ui, false, Theme::Dark, Which::Colours);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    // All of it shows in the window, as every page does.
    let (w, h) = g.window().size();
    for (a, r) in g.access() {
        assert!(
            r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w && r.y + r.h <= h,
            "{} at {r:?}",
            a.name
        );
    }
    assert!(chosen(&g, "Violet"));
    assert_eq!(text(&g, "Hex value"), "#7C6CFF");
    // A click chooses; the picker follows.
    click_on(&g, "Teal");
    settle(&ui);
    assert!(chosen(&g, "Teal") && !chosen(&g, "Violet"));
    assert_eq!(text(&g, "Hex value"), "#1FA6BF");
    assert_eq!(focused(&g), "Teal");
    // The arrows choose as they go; Home and End go to the ends.
    keys.press(VK_RIGHT.0);
    assert!(chosen(&g, "Green"));
    assert_eq!(focused(&g), "Green");
    keys.press(VK_LEFT.0);
    keys.press(VK_LEFT.0);
    assert!(chosen(&g, "Blue"));
    keys.press(VK_END.0);
    assert!(chosen(&g, "Pink"));
    keys.press(VK_HOME.0);
    assert!(chosen(&g, "Violet"));
    // The row is one tab stop, and the picture's point under it another.
    keys.press(VK_TAB.0);
    assert_eq!(focused(&g), tr("Point that stays in view"));
    keys.press(VK_TAB.0);
    assert_eq!(focused(&g), square_name);
    settle(&ui);

    // The field: six digits without `#`; the row finds the swatch.
    click_on(&g, "Hex value");
    assert_eq!(focused(&g), "Hex value");
    keys.ctrl(u16::from(b'A'));
    type_in(&keys, "2e9e62");
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(text(&g, "Hex value"), "#2E9E62");
    assert!(chosen(&g, "Green"));
    // What it cannot read is said under it, and the colour stays.
    keys.ctrl(u16::from(b'A'));
    type_in(&keys, "#12");
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(
        find(&g, "Hex value").0.description,
        "Write the colour as six hex digits, for example #7C6CFF."
    );
    assert!(chosen(&g, "Green"));
    // Three digits do, and the note goes. No swatch is white.
    keys.ctrl(u16::from(b'A'));
    type_in(&keys, "#fff");
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(text(&g, "Hex value"), "#FFFFFF");
    assert_eq!(find(&g, "Hex value").0.description, "#RRGGBB");
    assert!(NAMES.iter().all(|n| !chosen(&g, n)));

    // The hue: a click halfway is cyan's; white stays white.
    let (_, hue) = find(&g, "Hue");
    click(&g, hue);
    settle(&ui);
    let h = value(&g, "Hue") as f32;
    assert!((h - 180.0).abs() <= 1.5, "{h}");
    assert_eq!(text(&g, "Hex value"), "#FFFFFF");
    // The square shows each colour where it says (its thumb is at the top
    // left, on white).
    let (_, square) = find(&g, square_name);
    let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
    let k = g.window().scale();
    for (sat, val) in [
        (0.5, 0.5),
        (0.75, 0.25),
        (0.25, 0.8),
        (0.9, 0.9),
        (0.1, 0.1),
    ] {
        let x = square.x + sat * square.w;
        let y = square.y + (1.0 - val) * square.h;
        let got = image.rgb((x * k) as i32, (y * k) as i32);
        let want = Hsv { h, s: sat, v: val }.rgb();
        let want = [want.r, want.g, want.b].map(|c| (c * 255.0).round() as i32);
        assert!(
            got.iter()
                .zip(want)
                .all(|(&g, w)| (i32::from(g) - w).abs() <= 6),
            "at {sat} {val}: {got:?}, not {want:?}"
        );
    }
    // A click on the square: saturation across, brightness up.
    click(
        &g,
        at(square.x + square.w * 0.25, square.y + square.h * 0.25),
    );
    settle(&ui);
    let sv = |g: &Gallery| numbers(&text(g, square_name));
    assert!(near(&sv(&g), [25.0, 75.0]), "{:?}", sv(&g));
    assert_eq!(focused(&g), square_name);
    // Its keys: the arrows a hundredth, Page Down a tenth of brightness,
    // Home and End the ends of saturation.
    keys.press(VK_RIGHT.0);
    keys.press(VK_UP.0);
    assert!(near(&sv(&g), [26.0, 76.0]), "{:?}", sv(&g));
    keys.press(VK_NEXT.0);
    assert!(near(&sv(&g), [26.0, 66.0]), "{:?}", sv(&g));
    keys.press(VK_END.0);
    assert_eq!(sv(&g)[0], 100.0);
    keys.press(VK_HOME.0);
    assert_eq!(sv(&g)[0], 0.0);
    // The hue's keys are a slider's.
    keys.press(VK_TAB.0);
    assert_eq!(focused(&g), "Hue");
    keys.press(VK_RIGHT.0);
    assert!((value(&g, "Hue") as f32 - (h + 1.0).round()).abs() <= 1.0);
    keys.press(VK_END.0);
    assert_eq!(value(&g, "Hue"), 360.0);
    keys.press(VK_HOME.0);
    assert_eq!(value(&g, "Hue"), 0.0);

    // The eyedropper is on until Escape, which gives the colour back.
    let dropper = "Pick a colour from the screen";
    assert_eq!(find(&g, dropper).0.checked, Some(Checked::Off));
    let before = text(&g, "Hex value");
    click_on(&g, dropper);
    assert_eq!(find(&g, dropper).0.checked, Some(Checked::On));
    wait(&ui, 100);
    keys.press(VK_ESCAPE.0);
    assert_eq!(find(&g, dropper).0.checked, Some(Checked::Off));
    assert_eq!(text(&g, "Hex value"), before);
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);

    // Right to left: the arrows go the way they point, and saturation and
    // hue grow toward the start edge, as a slider's values do.
    let g = open_on(&ui, true, Theme::Light, Which::Colours);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    click_on(&g, tr("Teal"));
    keys.press(VK_RIGHT.0);
    assert!(chosen(&g, "Blue"));
    keys.press(VK_LEFT.0);
    keys.press(VK_LEFT.0);
    assert!(chosen(&g, "Green"));
    let (_, hue) = find(&g, tr("Hue"));
    click(&g, at(hue.x + hue.w * 0.25, hue.y + hue.h / 2.0));
    let h = value(&g, tr("Hue"));
    assert!((h - 270.0).abs() <= 1.5, "{h}");
    let (_, square) = find(&g, tr(square_name));
    click(
        &g,
        at(square.x + square.w * 0.25, square.y + square.h * 0.5),
    );
    let sv = numbers(&text(&g, square_name));
    assert!(near(&sv, [75.0, 50.0]), "{sv:?}");
    keys.press(VK_RIGHT.0);
    let sv = numbers(&text(&g, square_name));
    assert!(near(&sv, [74.0, 50.0]), "{sv:?}");
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.9: a hotkey field records when clicked or on Enter: the keys held
/// show as caps as they are pressed; Enter or the focus leaving keeps the
/// last shortcut pressed, Esc puts the shortcut back, Backspace clears it
/// (those three alone: with a modifier they are a shortcut). A modifier on
/// its own is a shortcut with its side, the mouse's buttons 4 and 5 are
/// keys. The page says under a field which action has its shortcut, and
/// cautions about the Win key. The keys come as the hooks hear them, which
/// a test does not install (it takes no one's keys); without them the
/// window's keys make a shortcut too.
#[test]
fn the_shortcuts_answer() {
    use vanta::i18n::tr;
    use vanta_ui::widgets::hotkey::{hear, hooked, MOUSE_5};
    let _only = common::exclusive();
    vanta_ui::widgets::allow_hooks(false);
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let text = |g: &Gallery, name: &str| find(g, tr(name)).0.value.unwrap_or_default();
    let about = |g: &Gallery, name: &str| find(g, tr(name)).0.description;
    // Keys down in turn, then up the other way, as the hooks hear them;
    // the field reads them on its next tick.
    let press = |ui: &Rc<Ui>, vks: &[u16]| {
        for &vk in vks {
            assert!(hear(vk, true), "{vk:#x} not taken");
        }
        for &vk in vks.iter().rev() {
            hear(vk, false);
        }
        settle(ui);
    };
    const LCTRL: u16 = 0xA2;
    const RCTRL: u16 = 0xA3;
    const LSHIFT: u16 = 0xA0;
    const LALT: u16 = 0xA4;
    const LWIN: u16 = 0x5B;
    let (replay, shot, mute) = (
        "Save the replay",
        "Take a screenshot",
        "Mute the microphone",
    );
    let prompt = "Press the new shortcut…";

    let g = open_on(&ui, false, Theme::Dark, Which::Shortcuts);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let (w, h) = g.window().size();
    for (a, r) in g.access() {
        assert!(
            r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w && r.y + r.h <= h,
            "{} at {r:?}",
            a.name
        );
    }
    assert_eq!(text(&g, replay), "Alt+F10");
    assert_eq!(text(&g, mute), "Ctrl+Alt+M");
    assert_eq!(about(&g, replay), "");

    // A click records: the prompt (no hooks in a test).
    click_on(&g, replay);
    assert_eq!(text(&g, replay), prompt);
    assert_eq!(about(&g, replay), prompt);
    assert!(!hooked());
    // The modifiers show as they are held, the key makes the shortcut,
    // and it stays once they are up.
    hear(LCTRL, true);
    hear(LSHIFT, true);
    settle(&ui);
    assert_eq!(text(&g, replay), "Ctrl+Shift");
    hear(0x53, true);
    settle(&ui);
    assert_eq!(text(&g, replay), "Ctrl+Shift+S");
    hear(LCTRL, false);
    hear(0x53, false);
    hear(LSHIFT, false);
    settle(&ui);
    assert_eq!(text(&g, replay), "Ctrl+Shift+S");
    assert_eq!(about(&g, replay), prompt);
    // Enter keeps it.
    press(&ui, &[0x0D]);
    assert_eq!(text(&g, replay), "Ctrl+Shift+S");
    assert_eq!(about(&g, replay), "");
    // Not recording, the hooks take nothing.
    assert!(!hear(0x41, true));
    assert!(!hear(0x41, false));

    // Esc puts it back.
    click_on(&g, replay);
    press(&ui, &[LALT, 0x7C]);
    assert_eq!(text(&g, replay), "Alt+F13");
    press(&ui, &[0x1B]);
    assert_eq!(text(&g, replay), "Ctrl+Shift+S");

    // A modifier alone, which side it is; the mouse's button 5; Ctrl with
    // Enter is a shortcut, not a command.
    click_on(&g, replay);
    press(&ui, &[RCTRL]);
    assert_eq!(text(&g, replay), "Right Ctrl");
    press(&ui, &[LALT, MOUSE_5]);
    assert_eq!(text(&g, replay), "Alt+Mouse 5");
    press(&ui, &[LCTRL, 0x0D]);
    assert_eq!(text(&g, replay), "Ctrl+Enter");
    assert_eq!(about(&g, replay), prompt);
    // The focus leaving keeps it (Tab, which the window hears here).
    keys.press(VK_TAB.0);
    settle(&ui);
    assert_eq!(focused(&g), shot);
    assert_eq!(text(&g, replay), "Ctrl+Enter");
    assert_eq!(about(&g, replay), "");

    // Backspace clears it.
    click_on(&g, replay);
    press(&ui, &[0x08]);
    assert_eq!(text(&g, replay), "None");

    // Another action's shortcut: the page names it, under both.
    click_on(&g, replay);
    press(&ui, &[LCTRL, LALT, 0x4D]);
    press(&ui, &[0x0D]);
    settle(&ui);
    assert_eq!(text(&g, replay), "Ctrl+Alt+M");
    assert_eq!(
        about(&g, replay),
        "“Mute the microphone” already uses this shortcut."
    );
    assert_eq!(
        about(&g, mute),
        "“Save the replay” already uses this shortcut."
    );
    // The Win key: a caution; the clash is over.
    click_on(&g, replay);
    press(&ui, &[LWIN, 0x47]);
    press(&ui, &[0x0D]);
    settle(&ui);
    assert_eq!(text(&g, replay), "Win+G");
    assert_eq!(
        about(&g, replay),
        "Windows may take shortcuts with the Windows key before VANTA."
    );
    assert_eq!(about(&g, mute), "");

    // From the keyboard: Enter records, and without the hooks the
    // window's keys make the shortcut; Esc from the window puts it back.
    keys.press(VK_TAB.0);
    assert_eq!(focused(&g), shot);
    keys.press(VK_RETURN.0);
    assert_eq!(text(&g, shot), prompt);
    keys.ctrl(u16::from(b'K'));
    assert_eq!(text(&g, shot), "Ctrl+K");
    keys.press(VK_RETURN.0);
    assert_eq!(text(&g, shot), "Ctrl+K");
    assert_eq!(about(&g, shot), "");
    keys.press(VK_RETURN.0);
    keys.ctrl(u16::from(b'J'));
    keys.press(VK_ESCAPE.0);
    assert_eq!(text(&g, shot), "Ctrl+K");
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);

    // Right to left: the caps' names in Arabic.
    let g = open_on(&ui, true, Theme::Light, Which::Shortcuts);
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    assert_eq!(text(&g, replay), "Alt+F10");
    click_on(&g, tr(replay));
    assert_eq!(text(&g, replay), tr(prompt));
    press(&ui, &[RCTRL]);
    assert_eq!(text(&g, replay), tr("Right Ctrl"));
    press(&ui, &[0x0D]);
    assert_eq!(text(&g, replay), tr("Right Ctrl"));
    keys.point((4.0, 4.0));
    rest(&ui, &g);
    drop(g);
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// How many physical pixels in `r` (DIPs) differ between two pictures.
fn differ(a: &common::Image, b: &common::Image, scale: f32, r: Rect) -> usize {
    let (x0, y0) = ((r.x * scale) as i32, (r.y * scale) as i32);
    let (x1, y1) = (((r.x + r.w) * scale) as i32, ((r.y + r.h) * scale) as i32);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            a.rgb(x, y)
                .iter()
                .zip(b.rgb(x, y))
                .any(|(&p, q)| p.abs_diff(q) > 24)
        })
        .count()
}

/// F1.9: the Preview page's stages are 16:9, the live one first with the
/// options under it and the empty one at the end edge. The options change
/// what the stage shows: the card goes to the corner chosen, and goes when
/// its lines do. The stage stays where it is while the options scroll.
#[test]
fn the_preview_answers() {
    use vanta::i18n::tr;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let pane = |g: &Gallery| {
        g.access()
            .into_iter()
            .find(|(a, _)| a.role == Role::Pane)
            .expect("the options' pane")
    };
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Preview);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        let (w, h) = g.window().size();
        let (stage, at) = find(&g, tr("Overlay preview"));
        let (empty, bare) = find(&g, tr("An empty stage"));
        assert_eq!((stage.role, empty.role), (Role::Group, Role::Group));
        for r in [at, bare] {
            assert!((r.w * 9.0 / 16.0 - r.h).abs() <= 1.0, "16:9: {r:?}");
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w && r.y + r.h <= h,
                "{r:?}"
            );
        }
        assert_eq!(
            bare.x > at.x,
            !arabic,
            "{arabic}: the empty one at the end edge"
        );
        // From the stage's edge to the window's foot (what scrolls away
        // goes under the stage, and the last row reaches the foot).
        let (options, view) = pane(&g);
        assert!(
            (view.y - (at.y + at.h)).abs() <= 0.5 && (view.y + view.h - h).abs() <= 0.5,
            "{view:?} under {at:?}"
        );
        let room = options.range.expect("a range").max;
        assert!(room > 0.0, "the options are longer than their view");

        // The card leaves the top left corner for the bottom right one;
        // between them the frame is as it was.
        let scale = g.window().scale();
        let hwnd = g.window().hwnd().unwrap();
        let corner = |right: bool, bottom: bool| {
            let (cw, ch) = (at.w / 4.0, at.h / 4.0);
            Rect::new(
                if right { at.x + at.w - cw } else { at.x },
                if bottom { at.y + at.h - ch } else { at.y },
                cw,
                ch,
            )
        };
        let middle = Rect::new(
            at.x + at.w * 0.35,
            at.y + at.h * 0.35,
            at.w * 0.3,
            at.h * 0.3,
        );
        let first = common::capture(hwnd, true).unwrap();
        click_on(&g, tr("Position"));
        settle(&ui);
        keys.press(VK_END.0);
        keys.press(VK_RETURN.0);
        settle(&ui);
        assert_eq!(
            find(&g, tr("Position")).0.value.as_deref(),
            Some(tr("Bottom right"))
        );
        let second = common::capture(hwnd, true).unwrap();
        assert!(
            differ(&first, &second, scale, corner(false, false)) > 100,
            "{arabic}: gone from the top left"
        );
        assert!(
            differ(&first, &second, scale, corner(true, true)) > 100,
            "{arabic}: at the bottom right"
        );
        assert_eq!(
            differ(&first, &second, scale, middle),
            0,
            "{arabic}: the frame between"
        );
        // Without its lines, the card goes.
        click_on(&g, tr("Frame rate"));
        click_on(&g, tr("Frame time"));
        settle(&ui);
        assert_eq!(find(&g, tr("Frame rate")).0.checked, Some(Checked::Off));
        let third = common::capture(hwnd, true).unwrap();
        assert!(
            differ(&second, &third, scale, corner(true, true)) > 100,
            "{arabic}: the card went"
        );
        assert_eq!(
            differ(&first, &third, scale, corner(true, true)),
            0,
            "{arabic}: the frame alone"
        );

        // The wheel scrolls the options to their end; the stage stays.
        let before = find(&g, tr("Background")).1;
        keys.point(centre(view));
        for _ in 0..4 {
            keys.wheel(centre(view), -120);
            wait(&ui, 30);
        }
        settle(&ui);
        rest(&ui, &g);
        let offset = pane(&g).0.range.expect("a range").value as f32;
        assert!(
            (offset - room as f32).abs() < 0.5,
            "{arabic}: at {offset} of {room}"
        );
        assert_eq!(
            find(&g, tr("Overlay preview")).1,
            at,
            "{arabic}: the stage stays"
        );
        let after = find(&g, tr("Background")).1;
        assert!(
            (before.y - after.y - offset).abs() <= 1.0,
            "{before:?} {after:?} {offset}"
        );
        keys.point((4.0, 4.0));
        rest(&ui, &g);
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// `07` P9: the point of a picture that stays in view goes where the
/// picture is pressed and follows a drag, inside the picture; its keys
/// move it by a hundredth, Page Up and Down by a tenth, Home and End to
/// the sides. A picture is not mirrored, nor is its point.
#[test]
fn the_point_of_a_picture_answers() {
    use vanta::i18n::{tr, trf};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Colours);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        let name = tr("Point that stays in view");
        let at = || find(&g, name).0.value.unwrap();
        let says = |x: u32, y: u32| trf("{} % from the left, {} % from the top", &[&x, &y]);
        assert_eq!(at(), says(70, 40));
        let r = find(&g, name).1;
        let spot = |x: f32, y: f32| (r.x + r.w * x, r.y + r.h * y);

        click(&g, r);
        settle(&ui);
        assert_eq!(focused(&g), name);
        assert_eq!(at(), says(50, 50), "where it was pressed");
        keys.press(VK_LEFT.0);
        keys.press(VK_UP.0);
        assert_eq!(at(), says(49, 49), "left is left in both directions");
        keys.press(VK_NEXT.0);
        assert_eq!(at(), says(49, 59));
        keys.press(VK_END.0);
        assert_eq!(at(), says(100, 59));
        keys.press(VK_RIGHT.0);
        assert_eq!(at(), says(100, 59), "no further");
        keys.press(VK_HOME.0);
        assert_eq!(at(), says(0, 59));

        // Dragged, and out of the picture: it stays at its edge.
        keys.button(spot(0.25, 0.25), true);
        assert_eq!(at(), says(25, 25));
        let (x, y) = spot(0.75, 0.5);
        keys.send(WM_MOUSEMOVE, 1, keys.at(x, y));
        settle(&ui);
        assert_eq!(at(), says(75, 50));
        let (x, y) = spot(0.75, 1.4);
        keys.send(WM_MOUSEMOVE, 1, keys.at(x, y));
        settle(&ui);
        assert_eq!(at(), says(75, 100));
        keys.button((x, y), false);
        keys.point((4.0, 4.0));
        rest(&ui, &g);
        assert_eq!(at(), says(75, 100));
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// `07` P9: rows the user puts in order, by their grips: from the
/// keyboard, where the grip is a number; with the pointer, where the
/// others make room once the row's middle passes theirs, and Escape puts
/// everything back. A colour's button beside them says its colour.
#[test]
fn the_rows_go_in_order() {
    use vanta::i18n::{tr, trf};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let names = ["Memory", "Network", "Battery", "Clock"];
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Preview);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        let place = |name: &str| trf("Place of {}", &[&tr(name)]);
        let order = || {
            let mut at: Vec<(f32, &str)> = names
                .iter()
                .map(|n| (find(&g, &place(n)).1.y, *n))
                .collect();
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            at.into_iter().map(|(_, n)| n).collect::<Vec<_>>()
        };
        assert_eq!(order(), names);
        let (grip, r) = find(&g, &place("Memory"));
        assert_eq!(grip.role, Role::SpinButton);
        assert_eq!(value(&g, &place("Memory")), 1.0);
        assert_eq!(
            grip.value.as_deref(),
            Some(trf("{} of {}", &[&1, &4]).as_str())
        );
        // At the row's start.
        let colour = trf("Colour of {}", &[&tr("Memory")]);
        assert_eq!(find(&g, &colour).1.x > r.x, !arabic);

        click(&g, r);
        settle(&ui);
        assert_eq!(focused(&g), place("Memory"));
        keys.press(VK_DOWN.0);
        settle(&ui);
        assert_eq!(order(), ["Network", "Memory", "Battery", "Clock"]);
        assert_eq!(focused(&g), place("Memory"), "the focus goes with it");
        assert_eq!(value(&g, &place("Memory")), 2.0);
        keys.press(VK_END.0);
        settle(&ui);
        assert_eq!(order(), ["Network", "Battery", "Clock", "Memory"]);
        keys.press(VK_DOWN.0);
        assert_eq!(value(&g, &place("Memory")), 4.0, "no further");
        keys.press(VK_HOME.0);
        settle(&ui);
        assert_eq!(order(), names);

        // Dragged down past two rows, then let go.
        let row = find(&g, &place("Network")).1.y - find(&g, &place("Memory")).1.y;
        let from = centre(find(&g, &place("Memory")).1);
        let to = |rows: f32| (from.0, from.1 + rows * row);
        keys.button(from, true);
        keys.send(WM_MOUSEMOVE, 1, keys.at(from.0, from.1 + row * 0.4));
        settle(&ui);
        assert_eq!(value(&g, &place("Memory")), 1.0, "not past the next yet");
        let (x, y) = to(2.1);
        keys.send(WM_MOUSEMOVE, 1, keys.at(x, y));
        settle(&ui);
        assert_eq!(value(&g, &place("Memory")), 3.0);
        assert_eq!(value(&g, &place("Network")), 1.0, "it made room");
        keys.button((x, y), false);
        settle(&ui);
        assert_eq!(order(), ["Network", "Battery", "Memory", "Clock"]);

        // Escape while it is held: as it was.
        let from = centre(find(&g, &place("Clock")).1);
        keys.button(from, true);
        keys.send(WM_MOUSEMOVE, 1, keys.at(from.0, from.1 - row * 0.4));
        keys.send(WM_MOUSEMOVE, 1, keys.at(from.0, from.1 - row * 3.0));
        settle(&ui);
        assert_eq!(value(&g, &place("Clock")), 1.0);
        keys.press(VK_ESCAPE.0);
        settle(&ui);
        assert_eq!(order(), ["Network", "Battery", "Memory", "Clock"]);
        keys.button((from.0, from.1 - row * 3.0), false);

        // The colour's button.
        assert_eq!(find(&g, &colour).0.description, tr("Violet"));
        click_on(&g, &colour);
        settle(&ui);
        assert_eq!(find(&g, &colour).0.description, tr("Blue"));
        keys.point((4.0, 4.0));
        rest(&ui, &g);
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.9: the Charts page's sparklines, line chart, meters and gauges say
/// what they show; "Next reading" moves them on; a gauge is open at the
/// bottom and a meter fills from the start edge.
#[test]
fn the_charts_answer() {
    use vanta::i18n::tr;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    // Near the accent: blue well above red.
    let accent = |p: [u8; 3]| p[2] > 200 && p[0] < 170;
    let dark = |p: [u8; 3]| p.iter().all(|&v| v < 48);
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Charts);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        let (w, _) = g.window().size();
        // Inside the page's gutters: nothing wider than its card. The last
        // card is under the window's end, where the page scrolls to.
        let gutter = vanta_ui::tokens::space::PAGE_GUTTER;
        for (a, r) in g.access() {
            assert!(
                r.x >= gutter && r.y >= 0.0 && r.x + r.w <= w - gutter,
                "{arabic}: {} at {r:?}",
                a.name
            );
        }
        let (cpu, _) = find(&g, tr("CPU load"));
        assert_eq!(cpu.role, Role::Group);
        // A percentage as Task Manager writes it, no space before the sign.
        assert!(
            cpu.description.ends_with('%') && !cpu.description.ends_with(" %"),
            "{:?}",
            cpu.description
        );
        let (chart, _) = find(&g, tr("Frame time"));
        assert_eq!(chart.role, Role::Group);
        assert!(
            chart.description.contains("21.5"),
            "{:?}",
            chart.description
        );
        let (system, bar) = find(&g, tr("System (C:)"));
        assert_eq!(system.role, Role::ProgressBar);
        assert!((system.range.expect("a range").value - 0.62).abs() < 1e-9);
        assert_eq!(
            system.value.as_deref(),
            Some(
                vanta::i18n::trf(
                    "{} free of {}",
                    &[
                        &vanta::i18n::trf("{} GB", &[&190]),
                        &vanta::i18n::trf("{} GB", &[&500])
                    ]
                )
                .as_str()
            )
        );
        let (gauge, arc) = find(&g, tr("CPU temperature"));
        assert_eq!(gauge.role, Role::ProgressBar);
        assert_eq!(gauge.description, tr("CPU"));
        let before = gauge.value.clone().expect("a figure");

        let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
        let scale = g.window().scale();
        let px = |x: f32, y: f32| image.rgb((x * scale) as i32, (y * scale) as i32);
        // The gauge: drawn over its top, open at its bottom.
        assert!(
            accent(px(arc.x + arc.w / 2.0, arc.y + 5.0)),
            "{arabic}: {:?}",
            px(arc.x + arc.w / 2.0, arc.y + 5.0)
        );
        assert!(
            dark(px(arc.x + arc.w / 2.0, arc.y + arc.h - 5.0)),
            "{arabic}: open at the bottom"
        );
        // The meter: 62 % full from the start edge.
        let (start, end) = (bar.x + bar.w * 0.1, bar.x + bar.w * 0.9);
        let (full, empty) = if arabic { (end, start) } else { (start, end) };
        let mid = bar.y + bar.h / 2.0;
        assert!(
            accent(px(full, mid)),
            "{arabic}: filled at the start edge {:?}",
            px(full, mid)
        );
        assert!(
            !accent(px(empty, mid)),
            "{arabic}: empty at the end {:?}",
            px(empty, mid)
        );

        // A second later: new readings, and the gauge moves to its own.
        click_on(&g, tr("Next reading"));
        settle(&ui);
        rest(&ui, &g);
        let (cpu_after, _) = find(&g, tr("CPU load"));
        assert_ne!(cpu_after.description, cpu.description);
        let (gauge_after, _) = find(&g, tr("CPU temperature"));
        assert_ne!(gauge_after.value.expect("a figure"), before);
        assert_ne!(
            gauge_after.range.expect("a range").value,
            gauge.range.expect("a range").value
        );
        keys.point((4.0, 4.0));
        rest(&ui, &g);
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.9: the Title bar page: the Gallery's window wears its own title
/// bar, the window's top its top. It tells Windows where the window
/// moves, where its caption buttons are (so Windows 11 shows its snap
/// layouts) and that a band along the top resizes it. Its buttons are at
/// the end edge, close outermost, out of the Tab order; under the pointer
/// close turns danger and the others lift; minimize names itself in a
/// tooltip and maximize leaves the place to the snap layouts. They
/// maximize (the client area then the screen's work area, the band gone,
/// the button named restore), restore, minimize and close the window.
/// While the window is inactive the title greys.
#[test]
fn the_title_bar_answers() {
    use vanta::i18n::tr;
    use vanta_ui::tokens::title_bar::{BUTTON, HEIGHT, MARK, PAD};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::TitleBar);
        let keys = Keys(g.window().clone());
        rest(&ui, &g);
        let hwnd = g.window().hwnd().unwrap();
        let scale = g.window().scale();
        // No caption of Windows': the client area from the window's top.
        let (mut was, mut origin) = (RECT::default(), POINT::default());
        // SAFETY: plain queries of this thread's window.
        unsafe {
            GetWindowRect(hwnd, &mut was).unwrap();
            let _ = ClientToScreen(hwnd, &mut origin);
        }
        assert_eq!(
            origin.y, was.top,
            "{arabic}: a caption over the client area"
        );

        // Across the top; the buttons at the end edge, close outermost.
        let (w, _) = g.window().size();
        let (bar, r) = g
            .access()
            .into_iter()
            .find(|(a, _)| a.role == Role::TitleBar)
            .expect("a title bar");
        assert_eq!(bar.name, tr("VANTA Gallery"));
        assert!(
            near(r.x, 0.0) && near(r.y, 0.0) && near(r.w, w) && near(r.h, HEIGHT),
            "{arabic}: {r:?}"
        );
        let names = [tr("Minimise"), tr("Maximise"), tr("Close")];
        let [min, max, close] = names.map(|n| find(&g, n).1);
        for (n, b) in names.iter().zip([min, max, close]) {
            assert_eq!(find(&g, n).0.role, Role::Button);
            assert!(
                near(b.y, 0.0) && near(b.w, BUTTON) && near(b.h, HEIGHT),
                "{arabic}: {n} {b:?}"
            );
        }
        let from_end = |b: Rect| if arabic { b.x } else { w - b.x - b.w };
        assert!(
            near(from_end(close), 0.0)
                && near(from_end(max), BUTTON)
                && near(from_end(min), 2.0 * BUTTON),
            "{arabic}: {min:?} {max:?} {close:?}"
        );
        keys.focus();
        for _ in 0..8 {
            keys.press(VK_TAB.0);
            settle(&ui);
            assert!(
                !names.contains(&focused(&g).as_str()),
                "{arabic}: in the Tab order"
            );
        }

        // What Windows learns: its caption buttons, where it moves, where
        // its client area is, and the band along the top.
        assert_eq!(keys.hit(centre(min)), HTMINBUTTON);
        assert_eq!(keys.hit(centre(max)), HTMAXBUTTON);
        assert_eq!(keys.hit(centre(close)), HTCLOSE);
        let free = (w / 2.0, HEIGHT / 2.0);
        assert_eq!(keys.hit(free), HTCAPTION);
        assert_eq!(keys.hit((w / 2.0, HEIGHT + 4.0)), HTCLIENT);
        assert_eq!(keys.hit((w / 2.0, 1.0)), HTTOP);
        assert_eq!(keys.hit((1.0, 1.0)), HTTOPLEFT);
        assert_eq!(keys.hit((w - 1.0, 1.0)), HTTOPRIGHT);

        // Under the pointer: close turns danger, the others lift; minimize
        // names itself in a tooltip, maximize does not.
        let rgb = |at: (f32, f32)| {
            let image = common::capture(hwnd, true).unwrap();
            image.rgb((at.0 * scale) as i32, (at.1 * scale) as i32)
        };
        let spot = |b: Rect| (b.x + 4.0, b.y + b.h - 6.0);
        let (calm_close, calm_min) = (rgb(spot(close)), rgb(spot(min)));
        keys.over_frame(centre(close));
        settle(&ui);
        let hot = rgb(spot(close));
        assert!(
            hot[0] > 170 && hot[1] < 130 && hot[2] < 130,
            "{arabic}: close under the pointer {hot:?}, at rest {calm_close:?}"
        );
        keys.over_frame(centre(min));
        wait(&ui, 900);
        settle(&ui);
        let lifted = rgb(spot(min));
        assert!(
            lifted[0] >= calm_min[0] + 4 && rgb(spot(close)) == calm_close,
            "{arabic}: minimize under the pointer {lifted:?}, at rest {calm_min:?}"
        );
        assert!(g.tooltip().is_some(), "{arabic}: no tooltip on minimize");
        keys.over_frame(centre(max));
        wait(&ui, 900);
        assert!(g.tooltip().is_none(), "{arabic}: a tooltip on maximize");
        keys.over_frame(free);
        settle(&ui);
        assert_eq!(rgb(spot(max)), calm_min, "{arabic}: maximize stays lit");

        // Inactive, the title greys.
        let title = |active: bool| {
            keys.send(WM_ACTIVATE, usize::from(active), 0);
            settle(&ui);
            let image = common::capture(hwnd, true).unwrap();
            let start = PAD + MARK + PAD;
            let from = if arabic { w - start - 100.0 } else { start };
            let mut most = 0;
            for dy in -6..=6 {
                for dx in 0..100 {
                    let x = ((from + dx as f32) * scale) as i32;
                    let y = ((HEIGHT / 2.0 + dy as f32) * scale) as i32;
                    most = image.rgb(x, y).into_iter().fold(most, u8::max);
                }
            }
            most
        };
        let (on, off) = (title(true), title(false));
        assert!(
            on > off + 40,
            "{arabic}: the title {on} active, {off} inactive"
        );

        // Maximized: the screen's work area, no band; then restored. The
        // app's window is no tool window, as this quiet one is: Windows
        // maximizes a tool window over the taskbar too.
        // SAFETY: plain calls on this thread's window; the frame is asked
        // for again with the style it now has.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_TOOLWINDOW.0 as isize));
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        keys.click_frame(centre(max));
        settle(&ui);
        assert!(g.window().maximized(), "{arabic}: not maximized");
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut client, mut origin) = (RECT::default(), POINT::default());
        // SAFETY: plain queries of this thread's window; the structure
        // says its size.
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
            GetClientRect(hwnd, &mut client).unwrap();
            let _ = ClientToScreen(hwnd, &mut origin);
        }
        let work = info.rcWork;
        assert_eq!(
            (origin.x, origin.y, client.right, client.bottom),
            (
                work.left,
                work.top,
                work.right - work.left,
                work.bottom - work.top
            ),
            "{arabic}: maximized"
        );
        let (w, _) = g.window().size();
        assert_eq!(keys.hit((w / 2.0, 1.0)), HTCAPTION);
        let (_, restore) = find(&g, tr("Restore"));
        assert_eq!(keys.hit(centre(restore)), HTMAXBUTTON);
        keys.click_frame(centre(restore));
        settle(&ui);
        assert!(!g.window().maximized(), "{arabic}: still maximized");
        let mut now = RECT::default();
        // SAFETY: as above.
        unsafe { GetWindowRect(hwnd, &mut now).unwrap() };
        assert_eq!(
            (now.left, now.top, now.right, now.bottom),
            (was.left, was.top, was.right, was.bottom)
        );

        // Minimized, shown again, then closed.
        keys.click_frame(centre(find(&g, tr("Minimise")).1));
        settle(&ui);
        // SAFETY: a plain query of this thread's window.
        let minimized = unsafe { IsIconic(hwnd) }.as_bool();
        assert!(minimized, "{arabic}: not minimized");
        // SAFETY: a plain call on this thread's window.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        rest(&ui, &g);
        let closed = Rc::new(Cell::new(false));
        {
            let closed = Rc::clone(&closed);
            g.window().on_closed(move || closed.set(true));
        }
        keys.click_frame(centre(find(&g, tr("Close")).1));
        let gone = Rc::clone(&closed);
        assert!(
            ui.run_until(move || gone.get(), Duration::from_secs(4))
                .unwrap(),
            "{arabic}: not closed"
        );
        // SAFETY: a plain query.
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.9: the sidebar: the chosen page on its pill, the bar on the pill's
/// leading edge; the items are one tab stop the arrows walk without
/// choosing, Enter and a click choose; Ctrl+K asks for the palette.
/// Collapsed, it is an icon box and its margins wide, its icons where they
/// were and its items' names in tooltips; expanded again, as before.
#[test]
fn the_sidebar_answers() {
    use vanta::i18n::tr;
    use vanta_ui::tokens::sidebar::{ITEM, PAD, WIDTH};
    let _only = common::exclusive();
    // The diagnostics' list shows at a screen's edge: not under the
    // laptop's pointer.
    let _pointer = common::Pointer::away();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let full = WIDTH - 2.0 * PAD;
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Sidebar);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        // All of it in the window; the pages' list scrolls in its view, so
        // it only across.
        let (w, h) = g.window().size();
        for (a, r) in g.access() {
            let across = r.x >= 0.0 && r.x + r.w <= w;
            let down = r.y >= 0.0 && r.y + r.h <= h;
            let scrolls = matches!(a.role, Role::List | Role::ListItem);
            assert!(across && (down || scrolls), "{arabic}: {} at {r:?}", a.name);
        }
        let (overview, first) = find(&g, tr("Overview"));
        assert_eq!(overview.role, Role::ListItem);
        assert_eq!(overview.selected, Some(true));
        assert_eq!(find(&g, tr("Overlay")).0.selected, Some(false));
        let (search, field) = find(&g, tr("Search"));
        assert_eq!(search.role, Role::Button);
        assert_eq!(search.description, "Ctrl+K");
        assert!(
            near(field.w, full) && near(first.w, full),
            "{arabic}: {field:?} {first:?}"
        );
        let (_, toggle) = find(&g, tr("Collapse the sidebar"));
        // Everything starts at the sidebar's start edge.
        let start = |r: Rect| if arabic { r.x + r.w } else { r.x };
        assert!(near(start(toggle), start(first)) && near(start(field), start(first)));

        // The pill under the chosen item, its bar on the leading edge.
        let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
        let scale = g.window().scale();
        let px = |x: f32, y: f32| image.rgb((x * scale) as i32, (y * scale) as i32);
        let mid = first.y + first.h / 2.0;
        let lead = if arabic {
            first.x + first.w - 1.5
        } else {
            first.x + 1.5
        };
        let bar = px(lead, mid);
        assert!(bar[2] > 200 && bar[0] < 170, "{arabic}: the bar {bar:?}");
        let (_, second) = find(&g, tr("Overlay"));
        let inside = if arabic {
            first.x + 12.0
        } else {
            first.x + first.w - 12.0
        };
        let (on, off) = (px(inside, mid), px(inside, second.y + second.h / 2.0));
        assert!(
            on[2] > off[2] + 12,
            "{arabic}: the pill {on:?} over {off:?}"
        );

        // A click chooses; the arrows walk; Enter chooses.
        click_on(&g, tr("Overlay"));
        settle(&ui);
        assert_eq!(find(&g, tr("Overlay")).0.selected, Some(true));
        assert_eq!(find(&g, tr("Overview")).0.selected, Some(false));
        keys.press(VK_DOWN.0);
        settle(&ui);
        assert_eq!(focused(&g), tr("Island"));
        assert_eq!(find(&g, tr("Overlay")).0.selected, Some(true));
        keys.press(VK_END.0);
        rest(&ui, &g);
        assert_eq!(focused(&g), tr("General"));
        let (_, general) = find(&g, tr("General"));
        let (_, view) = g
            .access()
            .into_iter()
            .find(|(a, _)| a.role == Role::Pane && a.name == tr("Pages"))
            .expect("the pages' scroll view");
        assert!(
            general.y >= view.y - 0.5 && general.y + general.h <= view.y + view.h + 0.5,
            "{arabic}: {general:?} in {view:?}"
        );
        keys.press(VK_RETURN.0);
        settle(&ui);
        assert_eq!(find(&g, tr("General")).0.selected, Some(true));
        keys.press(VK_HOME.0);
        rest(&ui, &g);
        assert_eq!(focused(&g), tr("Overview"));

        // Ctrl+K, wherever the focus is.
        keys.ctrl(u16::from(b'K'));
        settle(&ui);
        assert!(
            g.access()
                .iter()
                .any(|(a, _)| a.role == Role::Status && a.name == tr("Search")),
            "{arabic}: no palette asked for"
        );

        // Collapsed: an icon box wide, the icons where they were.
        let before = find(&g, tr("Overview")).1;
        click_on(&g, tr("Collapse the sidebar"));
        rest(&ui, &g);
        let (_, after) = find(&g, tr("Overview"));
        assert!(
            near(after.w, ITEM) && near(find(&g, tr("Search")).1.w, ITEM),
            "{arabic}: {after:?}"
        );
        assert!(
            near(start(after), start(before)),
            "{arabic}: {before:?} -> {after:?}"
        );
        assert_eq!(find(&g, tr("Collapsed")).0.checked, Some(Checked::On));
        let (_, expand) = find(&g, tr("Expand the sidebar"));
        assert!(near(start(expand), start(after)));
        // An item's name in its tooltip.
        let (_, apps) = find(&g, tr("Apps"));
        keys.point(centre(apps));
        wait(&ui, 700);
        let tip = g.tooltip().expect("a tooltip");
        assert!(
            tip.y >= apps.y + apps.h - 0.5,
            "{arabic}: {tip:?} under {apps:?}"
        );
        keys.point((4.0, 4.0));
        rest(&ui, &g);

        // Expanded from the options: as before, and no tooltip on items.
        click_on(&g, tr("Collapsed"));
        rest(&ui, &g);
        assert!(near(find(&g, tr("Overview")).1.w, full));
        assert!(g
            .access()
            .iter()
            .any(|(a, _)| a.name == tr("Collapse the sidebar")));
        let (_, apps) = find(&g, tr("Apps"));
        keys.point(centre(apps));
        wait(&ui, 700);
        assert!(g.tooltip().is_none(), "{arabic}: a tooltip on a named item");
        keys.point((4.0, 4.0));

        // The status dot's words follow the diagnostics.
        let (_, select) = g
            .access()
            .into_iter()
            .find(|(a, _)| a.role == Role::ComboBox && a.name == tr("Diagnostics"))
            .expect("the diagnostics select");
        click(&g, select);
        settle(&ui);
        keys.press(VK_DOWN.0);
        keys.press(VK_RETURN.0);
        rest(&ui, &g);
        assert_eq!(find(&g, tr("Needs a look")).0.role, Role::Button);
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// The live widgets named `name`, in the page's order.
fn named(g: &Gallery, name: &str) -> Vec<(Access, Rect)> {
    g.access()
        .into_iter()
        .filter(|(a, _)| a.name == name)
        .collect()
}

/// F1.9: a wizard shows one step at a time, the stepper a progress bar
/// over the steps. Next goes on and Back goes back, each step's content
/// where the last one's was, on show once it rests; Back is off on the
/// first step (from the keyboard the focus goes on to Next) and Next reads
/// Finish on the last, where the Gallery starts it again. The other wizard
/// waits on its last step until its box is ticked. Next is at the end
/// edge, right to left too.
#[test]
fn the_wizards_answer() {
    use vanta::i18n::tr;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for arabic in [false, true] {
        let g = open_on(&ui, arabic, Theme::Dark, Which::Wizard);
        let keys = Keys(g.window().clone());
        keys.focus();
        rest(&ui, &g);
        let (w, h) = g.window().size();
        for (a, r) in g.access() {
            let inside = r.x >= 0.0 && r.x + r.w <= w && r.y >= 0.0 && r.y + r.h <= h;
            assert!(inside, "{arabic}: {} at {r:?}", a.name);
        }
        let quick = tr("Quick check of this screen");
        let step = |g: &Gallery| {
            let (a, _) = find(g, quick);
            (a.range.expect("a range").value, a.value.unwrap_or_default())
        };
        let (a, _) = find(&g, quick);
        assert_eq!(a.role, Role::ProgressBar);
        let range = a.range.expect("a range");
        assert_eq!((range.min, range.max), (1.0, 3.0));
        assert_eq!(step(&g), (1.0, tr("Black level").to_owned()));
        // The first wizard's actions come before the second's.
        let back = |g: &Gallery| named(g, tr("Back"))[0].clone();
        let next = |g: &Gallery| named(g, tr("Next"))[0].clone();
        let (b, back_at) = back(&g);
        let (n, next_at) = next(&g);
        assert!(!b.enabled && n.enabled, "{arabic}: Back on the first step");
        let end = if arabic {
            next_at.x < back_at.x
        } else {
            next_at.x > back_at.x
        };
        assert!(end, "{arabic}: Next {next_at:?}, Back {back_at:?}");
        assert!(shows(&g, tr("Brightness")) && !shows(&g, tr("Contrast")));
        let (_, brightness) = find(&g, tr("Brightness"));

        // Next: the second step where the first was.
        click(&g, next_at);
        rest(&ui, &g);
        assert_eq!(step(&g), (2.0, tr("White level").to_owned()));
        assert!(!shows(&g, tr("Brightness")));
        let (_, contrast) = find(&g, tr("Contrast"));
        let near =
            (contrast.x - brightness.x).abs() < 0.5 && (contrast.y - brightness.y).abs() < 0.5;
        assert!(near, "{arabic}: {contrast:?} where {brightness:?} was");
        let image = common::capture(g.window().hwnd().unwrap(), true).unwrap();
        assert!(
            ink(&image, g.window().scale(), contrast) > 0,
            "{arabic}: the second step is not on show"
        );
        assert!(back(&g).0.enabled);

        // The last step: Next reads Finish; Back goes back.
        click(&g, next(&g).1);
        rest(&ui, &g);
        assert_eq!(step(&g).0, 3.0);
        assert!(named(&g, tr("Next")).is_empty());
        click(&g, back(&g).1);
        rest(&ui, &g);
        assert_eq!(step(&g).0, 2.0);

        // From the keyboard, Back to the first step: the focus goes on.
        g.window().focus(Some(back(&g).0.node), Some(true));
        keys.press(VK_RETURN.0);
        rest(&ui, &g);
        assert_eq!(step(&g).0, 1.0);
        assert!(!back(&g).0.enabled);
        assert_eq!(focused(&g), tr("Next"));

        // Finish starts it again.
        click(&g, next(&g).1);
        rest(&ui, &g);
        click(&g, next(&g).1);
        rest(&ui, &g);
        click(&g, named(&g, tr("Finish"))[0].1);
        rest(&ui, &g);
        assert_eq!(step(&g), (1.0, tr("Black level").to_owned()));

        // The other waits on its last step until its box is ticked.
        let full = tr("Full calibration");
        let (a, _) = find(&g, full);
        let range = a.range.expect("a range");
        assert_eq!((range.max, range.value), (4.0, 4.0));
        assert_eq!(a.value.as_deref(), Some(tr("Colour")));
        let finish = |g: &Gallery| named(g, tr("Finish")).pop().expect("Finish");
        assert!(!finish(&g).0.enabled, "{arabic}: Finish before the box");
        click_on(&g, tr("White looks white"));
        settle(&ui);
        assert!(finish(&g).0.enabled, "{arabic}: Finish after the box");
        click(&g, finish(&g).1);
        rest(&ui, &g);
        assert_eq!(find(&g, full).0.range.expect("a range").value, 1.0);
        assert!(!named(&g, tr("Back"))[1].0.enabled);
        // Started again, its last step waits for the box again.
        for _ in 0..3 {
            click(&g, named(&g, tr("Next"))[1].1);
            rest(&ui, &g);
        }
        assert!(!finish(&g).0.enabled, "{arabic}: Finish when started again");
        keys.point((4.0, 4.0));
        rest(&ui, &g);
        drop(g);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// F1.9: a hotkey field's hooks are there while it records, and only
/// then: a key they took going down they take coming up after recording
/// ends, and they go once it is up. Nothing is pressed: the keys come as
/// the hooks would hear them.
#[test]
#[ignore = "installs low-level hooks; run in the VM, or on the PC while it is not in use"]
fn the_hotkey_hooks_come_and_go() {
    use vanta_ui::widgets::hotkey::{hear, hooked};
    let _only = common::exclusive();
    vanta_ui::widgets::allow_hooks(true);
    let ui = Ui::new().unwrap();
    let g = open_on(&ui, false, Theme::Dark, Which::Shortcuts);
    rest(&ui, &g);
    let replay = "Save the replay";
    assert!(!hooked());
    click_on(&g, replay);
    assert!(hooked(), "recording without its hooks");
    assert!(hear(0xA2, true));
    assert!(hear(0x53, true));
    assert!(hear(0x53, false));
    assert!(hear(0xA2, false));
    // Enter keeps the shortcut while it is still down: the hooks wait for
    // it to come up.
    assert!(hear(0x0D, true));
    settle(&ui);
    let field = find(&g, replay).0;
    assert_eq!(field.value.as_deref(), Some("Ctrl+S"));
    assert_eq!(field.description, "");
    assert!(hooked(), "gone before Enter came up");
    assert!(hear(0x0D, false), "Enter's release went on");
    settle(&ui);
    assert!(!hooked(), "still there after every key came up");
    assert!(!hear(0x41, true));
    assert!(!hear(0x41, false));
    // A recording ended with a key that never comes up: they go anyway.
    click_on(&g, replay);
    assert!(hooked());
    assert!(hear(0x41, true));
    assert!(hear(0x1B, true));
    settle(&ui);
    assert!(hooked());
    wait(&ui, 1100);
    assert!(!hooked(), "still there a second after");
    rest(&ui, &g);
    drop(g);
}

/// F1.9: the eyedropper reads the screen's colours as they are: the
/// middle of the picker's square, where the page stands on the screen.
#[test]
#[ignore = "shows a window on the screen; run in the VM, or on the PC while it is not in use"]
fn the_eyedropper_reads_the_screen() {
    use vanta_ui::widgets::colour::{screen_colour, Hsv};
    use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let g = Gallery::open(
        &ui,
        Options {
            arabic: false,
            theme: Theme::Dark,
            page: Which::Colours,
            corner: Some((64, 64)),
            scale: None,
        },
    )
    .unwrap();
    rest(&ui, &g);
    wait(&ui, 300);
    let hwnd = g.window().hwnd().unwrap();
    let (_, square) = find(&g, "Saturation and brightness");
    let k = g.window().scale();
    let mut p = POINT {
        x: ((square.x + square.w / 2.0) * k) as i32,
        y: ((square.y + square.h / 2.0) * k) as i32,
    };
    // SAFETY: converts a point of this thread's window; reads which window
    // is at a point.
    let top = unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
        WindowFromPoint(p)
    };
    assert_eq!(top, hwnd, "another window covers the page: run it again");
    let got = screen_colour(p.x, p.y).expect("a colour on the screen");
    let want = Hsv {
        h: value(&g, "Hue") as f32,
        s: 0.5,
        v: 0.5,
    }
    .rgb();
    for (a, b) in [(got.r, want.r), (got.g, want.g), (got.b, want.b)] {
        assert!((a - b).abs() * 255.0 <= 6.0, "{got:?}, not {want:?}");
    }
    drop(g);
}

#[test]
#[ignore = "run by cargo xtask measure --frames"]
fn the_long_list_scrolls_for_the_frame_count() {
    let knob = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let pause = knob("VANTA_FRAMES_PAUSE", 50);
    let notches = knob("VANTA_FRAMES_NOTCHES", 40);
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    // The main display's top-left corner is the desktop's origin.
    let g = Gallery::open(
        &ui,
        Options {
            arabic: false,
            theme: Theme::Dark,
            page: Which::Long,
            corner: Some((64, 64)),
            scale: None,
        },
    )
    .unwrap();
    let keys = Keys(g.window().clone());
    keys.focus();
    rest(&ui, &g);
    let (_, view) = find(&g, "Clips");
    let offset = |g: &Gallery| find(g, "Clips").0.range.expect("a range").value;
    let s = g.window().scale();
    let mut corner = POINT {
        x: (view.x * s).round() as i32,
        y: (view.y * s).round() as i32,
    };
    // SAFETY: converts a point of this thread's window.
    let _ = unsafe { ClientToScreen(g.window().hwnd().unwrap(), &mut corner) };
    println!(
        "frames: area {} {} {} {}",
        corner.x,
        corner.y,
        (view.w * s).round() as i32,
        (view.h * s).round() as i32
    );
    let mut steps = Vec::new();
    println!("frames: start");
    for delta in [-120, 120] {
        for _ in 0..notches {
            let before = offset(&g);
            let started = Instant::now();
            keys.wheel(centre(view), delta);
            let g2 = g.clone();
            let moved = ui
                .run_until(move || offset(&g2) != before, Duration::from_secs(1))
                .unwrap();
            assert!(moved, "the wheel moved the list from {before}");
            steps.push(started.elapsed());
            wait(&ui, pause);
        }
    }
    println!("frames: stop");
    steps.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "steps: {}; the UI thread's longest {:.1} ms, 99th percentile {:.1} ms, median {:.1} ms",
        steps.len(),
        ms(steps[steps.len() - 1]),
        ms(steps[steps.len() * 99 / 100]),
        ms(steps[steps.len() / 2])
    );
    rest(&ui, &g);
    drop(g);
    ui.motion().force_reduced(None);
}

/// The F1 budget with the Gallery open and at rest (`03`): no processor
/// time and no paints over ten seconds, at most 60 MB private. On the
/// Motion page, or the one `VANTA_PAGE` names (`--page`'s names). The
/// tests' desktop guard is not counted: it is not part of VANTA.
#[test]
#[ignore = "measures for ten seconds; run by hand"]
fn budget_at_rest() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let page = std::env::var("VANTA_PAGE")
        .ok()
        .map_or(Which::Motion, |name| {
            Which::ALL
                .into_iter()
                .find(|w| w.arg() == name)
                .expect("a page")
        });
    let gallery = open_on(&ui, false, Theme::Dark, page);
    rest(&ui, &gallery);
    let (cpu, guard, drawn, started) = (
        processor_time(),
        common::guard_time(),
        ui.surfaces().redraws(),
        ui.motion().started(),
    );
    ui.run_until(|| false, Duration::from_secs(10)).unwrap();
    let guard = common::guard_time() - guard;
    let used = (processor_time() - cpu).saturating_sub(guard);
    let private = private_bytes();
    println!(
        "at rest for 10 s: {} ms of processor time ({} ms more in the tests' desktop guard), \
         {} paints, {} animations, {:.1} MB private",
        used.as_millis(),
        guard.as_millis(),
        ui.surfaces().redraws() - drawn,
        ui.motion().started() - started,
        private as f64 / (1024.0 * 1024.0)
    );
    assert_eq!(ui.surfaces().redraws(), drawn);
    assert_eq!(ui.motion().started(), started);
    // Less than the clock's resolution twice over.
    assert!(used <= Duration::from_millis(32), "{used:?}");
    assert!(private <= 60 * 1024 * 1024, "{private} bytes");
}

/// This process's processor time, user and kernel.
fn processor_time() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut a, mut b, mut kernel, mut user) = Default::default();
    // SAFETY: the pseudo-handle of this process; four valid out slots.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user) }
        .unwrap();
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

/// This process's private bytes.
fn private_bytes() -> usize {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the extended counters start with the plain ones, and `cb`
    // says how big they are.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    }
    .unwrap();
    counters.PrivateUsage
}

/// The pictures for `_dev/shots`: `VANTA_SHOTS=<folder> cargo test -p vanta
/// --test ui_gallery -- --ignored`. Full motion, whatever Windows says.
#[test]
#[ignore = "writes pictures; run by hand"]
fn shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, name) in [
        (false, Theme::Dark, "en-dark"),
        (true, Theme::Dark, "ar-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Light, "ar-light"),
    ] {
        let gallery = open(&ui, arabic, theme);
        rest(&ui, &gallery);
        let write = |name: &str| {
            let image = common::capture(gallery.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
        };
        write(name);
        // The focus on the springs card, past the four switches.
        let keys = Keys(gallery.window().clone());
        keys.focus();
        for _ in 0..5 {
            keys.press(VK_TAB.0);
        }
        ui.run_until(|| false, Duration::from_millis(200)).unwrap();
        write(&format!("{name}-focus"));
        // Space held on it: the card and the ring shrink together.
        keys.send(WM_KEYDOWN, usize::from(VK_SPACE.0), 1);
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        write(&format!("{name}-space"));
        keys.send(WM_KEYUP, usize::from(VK_SPACE.0), 1 | (1 << 30) | (1 << 31));
        rest(&ui, &gallery);
        // Round to the motion switch, then the access keys: the tip under
        // it clears its ring.
        for _ in 0..4 {
            keys.press(VK_TAB.0);
        }
        keys.alt();
        still(&ui);
        write(&format!("{name}-keys"));
        keys.press(VK_ESCAPE.0);
        // The pointer over a card, then the theme switch held down (and let
        // go off it, so nothing changes).
        keys.point(centre(gallery.cards()[1]));
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        write(&format!("{name}-hover"));
        let theme = centre(gallery.switches()[1]);
        keys.point(theme);
        keys.send(WM_LBUTTONDOWN, 1, keys.at(theme.0, theme.1));
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        write(&format!("{name}-pressed"));
        keys.point((4.0, 4.0));
        keys.send(WM_LBUTTONUP, 0, keys.at(4.0, 4.0));
        rest(&ui, &gallery);
        for card in gallery.cards() {
            let (x, y) = centre(card);
            gallery.click(x, y).unwrap();
        }
        ui.run_until(|| false, Duration::from_millis(90)).unwrap();
        write(&format!("{name}-moving"));
        // After the call back: VANTA's ball still going on, Windows' turned.
        ui.run_until(|| false, Duration::from_millis(80)).unwrap();
        write(&format!("{name}-called-back"));
        rest(&ui, &gallery);
    }
    ui.motion().force_reduced(None);
}

/// The Glass page's pictures, in Windows' glass state, with glass off
/// (`-off`) and in high contrast (`-contrast`): `VANTA_SHOTS=<folder>
/// cargo test -p vanta --test ui_gallery glass_shots -- --ignored`.
/// Composition effects: run it in the lab machine first
/// (`_dev/research/F1.6-glass.md`).
#[test]
#[ignore = "writes pictures; run by hand"]
fn glass_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let glass = ui.glass().unwrap();
    let windows = glass.state();
    for (arabic, theme, name) in [
        (false, Theme::Dark, "en-dark"),
        (true, Theme::Dark, "ar-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Light, "ar-light"),
    ] {
        let gallery = open_on(&ui, arabic, theme, Which::Glass);
        for (state, suffix) in [
            (windows, ""),
            (State::Fallback, "-off"),
            (State::HighContrast, "-contrast"),
        ] {
            glass.force(&ui, (state != windows).then_some(state));
            // The page is built again a moment after the state changes.
            ui.run_until(|| false, Duration::from_millis(100)).unwrap();
            rest(&ui, &gallery);
            ui.run_until(|| false, Duration::from_millis(400)).unwrap();
            let image = common::capture(gallery.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/glass-{name}{suffix}.bmp"), image.bmp()).unwrap();
        }
        glass.force(&ui, None);
    }
    ui.motion().force_reduced(None);
}

/// The four looks pictures are taken in: language, theme, name.
const LOOKS: [(bool, Theme, &str); 4] = [
    (false, Theme::Dark, "en-dark"),
    (true, Theme::Dark, "ar-dark"),
    (false, Theme::Light, "en-light"),
    (true, Theme::Light, "ar-light"),
];

/// Writes the Gallery's window, its frame included, to `<dir>/<name>.bmp`,
/// and what each of its popups in a window of its own shows (F1.11: a
/// menu, the tooltip, the toasts) to `<dir>/<name>-popup<n>.bmp`, the top
/// one first.
fn write(gallery: &Gallery, dir: &str, name: &str) {
    let hwnd = gallery.window().hwnd().unwrap();
    let image = common::capture(hwnd, false).unwrap();
    std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
    for (i, popup) in shown_popups(hwnd).into_iter().enumerate() {
        let image = common::capture(popup, false).unwrap();
        std::fs::write(format!("{dir}/{name}-popup{}.bmp", i + 1), image.bmp()).unwrap();
    }
}

/// The shown windows that show `owner`'s popups (not those over them that
/// take the pointer), the top first.
fn shown_popups(owner: HWND) -> Vec<HWND> {
    let mut out = Vec::new();
    // SAFETY: plain queries; a window that goes while it is walked ends
    // the walk.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            if GetWindow(w, GW_OWNER).ok() == Some(owner)
                && IsWindowVisible(w).as_bool()
                && ex & WS_EX_TRANSPARENT.0 != 0
            {
                out.push(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    out
}

/// The Icons page's pictures: `VANTA_SHOTS=<folder> cargo test -p vanta
/// --test ui_gallery icons_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn icons_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (arabic, theme, name) in LOOKS {
        let gallery = open_on(&ui, arabic, theme, Which::Icons);
        rest(&ui, &gallery);
        write(&gallery, &dir, &format!("icons-{name}"));
    }
    vanta::i18n::set_language("en");
}

/// F3.2's reading pass: every page of the Gallery in English and Arabic
/// (dark), `<page>-<en|ar>`; the pages that scroll also turned down three
/// times (`-2` ...). `VANTA_SHOTS=<folder> cargo test -p vanta --test
/// ui_gallery reading_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn reading_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for page in Which::ALL {
        for (arabic, lang) in [(false, "en"), (true, "ar")] {
            let gallery = open_on(&ui, arabic, Theme::Dark, page);
            still(&ui);
            ui.run_until(|| false, Duration::from_millis(300)).unwrap();
            let write = |name: &str| {
                let image = common::capture(gallery.window().hwnd().unwrap(), false).unwrap();
                std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
            };
            write(&format!("{}-{lang}", page.arg()));
            if page.scrolls() {
                let keys = Keys(gallery.window().clone());
                let (w, h) = gallery.window().size();
                for n in 2..=4 {
                    keys.wheel((w / 2.0, h * 0.75), -360);
                    still(&ui);
                    ui.run_until(|| false, Duration::from_millis(200)).unwrap();
                    write(&format!("{}-{lang}-{n}", page.arg()));
                }
            }
            drop(gallery);
            still(&ui);
        }
    }
}

/// The Micro page's pictures: at rest; every card in its other state
/// (icons turned, recording, held, slid), mid-shake, with the pointer over
/// the glare card (`-active`); the pointer over the go button's card
/// (`-arrow`) and near a magnetic button's edge (`-magnet`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test ui_gallery micro_shots
/// -- --ignored`. Composition effects: run it in the lab machine first.
#[test]
#[ignore = "writes pictures; run by hand"]
fn micro_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, name) in LOOKS {
        let gallery = open_on(&ui, arabic, theme, Which::Micro);
        rest(&ui, &gallery);
        write(&gallery, &dir, &format!("micro-{name}"));
        let cards = gallery.cards();
        let keys = Keys(gallery.window().clone());
        let click = |r: Rect| {
            let (x, y) = centre(r);
            gallery.click(x, y).unwrap();
        };
        click(cards[0]);
        let (x, y) = centre(cards[4]);
        keys.point((x, y));
        keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
        let g = gallery.clone();
        ui.run_until(move || g.micro().unwrap().held, Duration::from_secs(3))
            .unwrap();
        keys.send(WM_LBUTTONUP, 0, keys.at(x, y));
        let (x, y) = centre(cards[5]);
        let end = x + if arabic { -400.0 } else { 400.0 };
        keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
        keys.send(WM_MOUSEMOVE, 1, keys.at(end, y));
        keys.send(WM_LBUTTONUP, 0, keys.at(end, y));
        still(&ui);
        click(cards[3]);
        click(cards[2]);
        let r = cards[7];
        keys.point((r.x + r.w * 0.6, r.y + r.h * 0.45));
        ui.run_until(|| false, Duration::from_millis(200)).unwrap();
        write(&gallery, &dir, &format!("micro-{name}-active"));
        keys.point(centre(cards[1]));
        ui.run_until(|| false, Duration::from_millis(400)).unwrap();
        write(&gallery, &dir, &format!("micro-{name}-arrow"));
        // Near the end edge of the magnetic card's start button (its
        // middle row, wherever the arrangement put it).
        let start = gallery
            .micro_buttons()
            .into_iter()
            .next()
            .expect("the magnetic buttons");
        let edge = if arabic {
            start.x + 2.0
        } else {
            start.x + start.w - 2.0
        };
        keys.point((edge, start.y + start.h / 2.0));
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        write(&gallery, &dir, &format!("micro-{name}-magnet"));
        click(cards[3]);
        keys.point((4.0, 4.0));
        rest(&ui, &gallery);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// The widgets' pages' pictures, each at rest (`<page>-<look>`); the
/// Labels page with a tooltip (`-tip`), the Settings page with its
/// disclosure open (`-open`), the Values page with a slider dragged
/// (`-drag`), its slide to confirm held part of the way (`-slide`) and
/// confirmed (`-confirmed`). Pages from `VANTA_PAGES` (`--page` names, commas), else all.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test ui_gallery widget_shots
/// -- --ignored`. Composition: in the lab machine first.
#[test]
#[ignore = "writes pictures; run by hand"]
fn widget_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let only = std::env::var("VANTA_PAGES").unwrap_or_default();
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let pages = Which::ALL
        .into_iter()
        .filter(|w| w.widgets() && (only.is_empty() || only.split(',').any(|n| n == w.arg())));
    for page in pages {
        for (arabic, theme, look) in LOOKS {
            let g = open_on(&ui, arabic, theme, page);
            let keys = Keys(g.window().clone());
            rest(&ui, &g);
            let name = format!("{}-{look}", page.arg());
            write(&g, &dir, &name);
            match page {
                Which::Labels => {
                    let (_, r) = find(&g, vanta::i18n::tr("Pause"));
                    keys.point(centre(r));
                    ui.run_until(|| false, Duration::from_millis(900)).unwrap();
                    write(&g, &dir, &format!("{name}-tip"));
                    keys.point((4.0, 4.0));
                }
                Which::Settings => {
                    let (_, r) = find(&g, vanta::i18n::tr("Advanced"));
                    let (x, y) = centre(r);
                    g.click(x, y).unwrap();
                    keys.point((4.0, 4.0));
                    still(&ui);
                    write(&g, &dir, &format!("{name}-open"));
                }
                Which::Values => {
                    let (_, r) = find(&g, vanta::i18n::tr("Volume"));
                    let (x, y) = centre(r);
                    keys.point((x, y));
                    keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
                    keys.send(WM_MOUSEMOVE, 1, keys.at(x + 30.0, y));
                    still(&ui);
                    write(&g, &dir, &format!("{name}-drag"));
                    keys.send(WM_LBUTTONUP, 0, keys.at(x + 30.0, y));
                    still(&ui);
                    let (_, r) = find(&g, vanta::i18n::tr("Reset everything"));
                    let forward = if arabic { -1.0 } else { 1.0 };
                    let x = if arabic { r.x + r.w - 20.0 } else { r.x + 20.0 };
                    let y = r.y + r.h / 2.0;
                    keys.point((x, y));
                    keys.send(WM_LBUTTONDOWN, 1, keys.at(x, y));
                    keys.send(WM_MOUSEMOVE, 1, keys.at(x + forward * 40.0, y));
                    keys.send(WM_MOUSEMOVE, 1, keys.at(x + forward * 70.0, y));
                    still(&ui);
                    write(&g, &dir, &format!("{name}-slide"));
                    keys.send(WM_MOUSEMOVE, 1, keys.at(x + forward * 400.0, y));
                    keys.send(WM_LBUTTONUP, 0, keys.at(x + forward * 400.0, y));
                    still(&ui);
                    write(&g, &dir, &format!("{name}-confirmed"));
                    keys.point((4.0, 4.0));
                }
                Which::Fields => field_shots(&ui, &g, &keys, &dir, &name),
                Which::Lists => list_shots(&ui, &g, &keys, &dir, &name, arabic),
                Which::Dialogs => dialog_shots(&ui, &g, &keys, &dir, &name),
                Which::Long => long_shots(&ui, &g, &keys, &dir, &name),
                Which::Colours => colour_shots(&ui, &g, &keys, &dir, &name),
                Which::Shortcuts => shortcut_shots(&ui, &g, &keys, &dir, &name),
                Which::Preview => preview_shots(&ui, &g, &keys, &dir, &name),
                Which::Charts => chart_shots(&ui, &g, &keys, &dir, &name),
                Which::Sidebar => sidebar_shots(&ui, &g, &keys, &dir, &name),
                Which::TitleBar => title_bar_shots(&ui, &g, &keys, &dir, &name),
                Which::Wizard => wizard_shots(&ui, &g, &keys, &dir, &name),
                _ => {}
            }
            rest(&ui, &g);
            drop(g);
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}

/// The Wizard page: the quick check on its second step (a step done, one
/// on show, one ahead, Back on), the other's box ticked (Finish on).
fn wizard_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    click_on(g, tr("Next"));
    click_on(g, tr("White looks white"));
    keys.point((4.0, 4.0));
    rest(ui, g);
    write(g, dir, &format!("{name}-on"));
}

/// The Shortcuts page: a field recording (its prompt, its ring breathing),
/// then the modifiers held, then two actions with one shortcut and what
/// the page says under them, then a shortcut with the Win key.
fn shortcut_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    use vanta_ui::widgets::hotkey::hear;
    let replay = tr("Save the replay");
    keys.focus();
    click_on(g, replay);
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-recording"));
    hear(0xA2, true);
    hear(0xA0, true);
    settle(ui);
    write(g, dir, &format!("{name}-held"));
    hear(0xA0, false);
    hear(0xA4, true);
    hear(0x4D, true);
    hear(0x4D, false);
    hear(0xA4, false);
    hear(0xA2, false);
    hear(0x0D, true);
    hear(0x0D, false);
    settle(ui);
    write(g, dir, &format!("{name}-clash"));
    click_on(g, replay);
    for (vk, down) in [
        (0x5B, true),
        (0x47, true),
        (0x47, false),
        (0x5B, false),
        (0x0D, true),
        (0x0D, false),
    ] {
        hear(vk, down);
    }
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-win"));
}

/// The Preview page: the card moved to the bottom right without its frame
/// time; then the options scrolled to their end under the stage.
fn preview_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Position"));
    settle(ui);
    keys.press(VK_END.0);
    keys.press(VK_RETURN.0);
    click_on(g, tr("Frame time"));
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-corner"));
    let view = g
        .access()
        .into_iter()
        .find(|(a, _)| a.role == Role::Pane)
        .expect("the options' pane")
        .1;
    for _ in 0..4 {
        keys.wheel(centre(view), -120);
        wait(ui, 30);
    }
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-scrolled"));
}

/// The Sidebar page with another page chosen, then collapsed.
fn sidebar_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Apps"));
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-chosen"));
    click_on(g, tr("Collapse the sidebar"));
    keys.point((4.0, 4.0));
    settle(ui);
    wait(ui, 600);
    settle(ui);
    write(g, dir, &format!("{name}-collapsed"));
}

/// The Title bar page with the window active, then its buttons under the
/// pointer (close, then minimize with its tooltip), then maximized.
fn title_bar_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.send(WM_ACTIVATE, 1, 0);
    settle(ui);
    write(g, dir, &format!("{name}-active"));
    keys.over_frame(centre(find(g, tr("Close")).1));
    settle(ui);
    write(g, dir, &format!("{name}-close"));
    keys.over_frame(centre(find(g, tr("Minimise")).1));
    wait(ui, 900);
    settle(ui);
    write(g, dir, &format!("{name}-minimise"));
    keys.over_frame((g.window().size().0 / 2.0, 20.0));
    settle(ui);
    keys.click_frame(centre(find(g, tr("Maximise")).1));
    settle(ui);
    write(g, dir, &format!("{name}-maximised"));
    keys.click_frame(centre(find(g, tr("Restore")).1));
    settle(ui);
}

/// The Charts page after three more readings.
fn chart_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    for _ in 0..3 {
        click_on(g, tr("Next reading"));
        settle(ui);
    }
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-next"));
}

/// The Colours page: the ring travelling to the colour the keys chose,
/// then at rest with the focus ring round it; the hex field saying what it
/// cannot read.
fn colour_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Blue"));
    still(ui);
    keys.press(VK_RIGHT.0);
    wait(ui, 60);
    write(g, dir, &format!("{name}-travel"));
    still(ui);
    write(g, dir, &format!("{name}-keys"));
    click_on(g, tr("Hex value"));
    keys.ctrl(u16::from(b'A'));
    type_in(keys, "#12");
    keys.press(VK_RETURN.0);
    settle(ui);
    write(g, dir, &format!("{name}-invalid"));
    keys.point((4.0, 4.0));
}

/// Runs `ms` milliseconds.
fn wait(ui: &Ui, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

/// What was asked for is laid out (a tree change waits for the next
/// turn of the loop) and has come to rest.
fn settle(ui: &Rc<Ui>) {
    wait(ui, 50);
    still(ui);
}

/// Clicks the live widget named `name`.
fn click_on(g: &Gallery, name: &str) {
    click(g, find(g, name).1);
}

/// Clicks the middle of `r`.
fn click(g: &Gallery, r: Rect) {
    let (x, y) = centre(r);
    g.click(x, y).unwrap();
}

fn type_in(keys: &Keys, text: &str) {
    for c in text.chars() {
        keys.char(c);
    }
}

/// The Fields page typed into, then emptied (its note says a name is
/// needed).
fn field_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Profile name"));
    type_in(keys, tr("Quiet evening"));
    settle(ui);
    write(g, dir, &format!("{name}-typed"));
    keys.ctrl(u16::from(b'A'));
    keys.press(VK_BACK.0);
    settle(ui);
    write(g, dir, &format!("{name}-empty"));
    keys.point((4.0, 4.0));
}

/// The Lists page with the select's list open, the menu with its submenu,
/// the context menu, and the combo box's list narrowed.
fn list_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str, arabic: bool) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Position"));
    settle(ui);
    write(g, dir, &format!("{name}-select"));
    keys.press(VK_ESCAPE.0);
    click_on(g, tr("More"));
    settle(ui);
    // Down to "Readings" (the separators are passed over), then towards
    // the end into its submenu.
    for _ in 0..5 {
        keys.press(VK_DOWN.0);
    }
    keys.press(if arabic { VK_LEFT.0 } else { VK_RIGHT.0 });
    wait(ui, 600);
    settle(ui);
    write(g, dir, &format!("{name}-menu"));
    keys.press(VK_ESCAPE.0);
    keys.press(VK_ESCAPE.0);
    settle(ui);
    let (_, row) = find(g, tr("Quiet evening"));
    keys.context(Some((row.x + row.w * 0.3, row.y + row.h / 2.0)));
    settle(ui);
    write(g, dir, &format!("{name}-context"));
    keys.press(VK_ESCAPE.0);
    click_on(g, tr("Font"));
    type_in(keys, "ca");
    settle(ui);
    write(g, dir, &format!("{name}-combo"));
    keys.press(VK_ESCAPE.0);
    keys.point((4.0, 4.0));
}

/// The Dialogs page with its popover, each dialog (Delete held half way),
/// the side sheet and three toasts.
fn dialog_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::tr;
    keys.focus();
    click_on(g, tr("Fans"));
    settle(ui);
    write(g, dir, &format!("{name}-popover"));
    keys.press(VK_ESCAPE.0);
    settle(ui);
    click_on(g, tr("Restore defaults"));
    settle(ui);
    write(g, dir, &format!("{name}-dialog"));
    keys.press(VK_ESCAPE.0);
    settle(ui);
    click_on(g, tr("Delete profile"));
    settle(ui);
    let (_, delete) = find(g, tr("Hold to delete"));
    keys.point(centre(delete));
    keys.button(centre(delete), true);
    wait(ui, 350);
    write(g, dir, &format!("{name}-hold"));
    keys.button(centre(delete), false);
    keys.press(VK_ESCAPE.0);
    settle(ui);
    click_on(g, tr("Options"));
    settle(ui);
    write(g, dir, &format!("{name}-sheet"));
    keys.press(VK_ESCAPE.0);
    settle(ui);
    for button in [tr("Saved"), tr("Exporting"), tr("Critical")] {
        click_on(g, button);
        wait(ui, 150);
    }
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-toasts"));
}

/// The Long lists page scrolled: the list down a way, a row focused from
/// the keyboard, and the grid down a little; then with no clips (the
/// empty state in the list's place).
fn long_shots(ui: &Rc<Ui>, g: &Gallery, keys: &Keys, dir: &str, name: &str) {
    use vanta::i18n::{tr, trf};
    keys.focus();
    let (_, list) = find(g, tr("Clips"));
    let (_, grid) = find(g, tr("Icons"));
    for _ in 0..12 {
        keys.wheel(centre(list), -120);
        settle(ui);
    }
    for _ in 0..3 {
        keys.wheel(centre(grid), -120);
        settle(ui);
    }
    // The row in the middle of the list, clicked, then the next one from
    // the keyboard.
    let middle = ((value(g, tr("Clips")) as f32 + list.h / 2.0) / 56.0) as usize + 1;
    click_on(g, &trf("Clip {}", &[&middle]));
    keys.press(VK_DOWN.0);
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-scrolled"));
    // With no clips, the list's place shows the empty state.
    click_on(g, tr("No clips"));
    keys.point((4.0, 4.0));
    settle(ui);
    write(g, dir, &format!("{name}-empty"));
}

/// What glass costs the graphics card (`02` §3: under 0.3 ms a frame at
/// 1440p, none while nothing behind it changes). The Glass page covers the
/// primary monitor, on top and not activated, and the desktop compositor's
/// GPU time is read with glass and with glass off (each plate its tint),
/// the pattern sliding and still. It takes the screen for about a minute,
/// so it starts only after ten minutes without input with nothing full
/// screen, and stops at the first input: `VANTA_MEASURE=<file.md> cargo
/// test -p vanta --test ui_gallery glass_gpu_cost -- --ignored`.
#[test]
#[ignore = "takes the screen for a minute; run by hand while the PC is not in use"]
fn glass_gpu_cost() {
    use std::fmt::Write as _;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SetWindowPos, HWND_TOPMOST, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
        SWP_SHOWWINDOW,
    };

    let out = std::env::var("VANTA_MEASURE").expect("VANTA_MEASURE names a file");
    assert!(
        cost::idle_secs() >= 600.0 && !cost::full_screen(),
        "the PC is in use"
    );
    let since = cost::last_input_tick();
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let glass = ui.glass().unwrap();
    assert_eq!(
        glass.state(),
        State::Glass,
        "Windows' transparency effects are off"
    );
    let gallery = open_on(&ui, false, Theme::Dark, Which::Glass);
    let hwnd = gallery.window().hwnd().unwrap();
    // SAFETY: plain Win32 calls; the window is this test's own.
    let (w, h) = unsafe {
        let size = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            size.0,
            size.1,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .unwrap();
        size
    };
    rest(&ui, &gallery);
    let query = cost::Query::new();
    let hz = cost::refresh_rate();
    let phases = [
        ("glass, sliding", None, true),
        ("off, sliding", Some(State::Fallback), true),
        ("glass, sliding", None, true),
        ("off, sliding", Some(State::Fallback), true),
        // Still, three times each in turn: a few frames made for what
        // changed elsewhere on the screen are not glass's.
        ("glass, still", None, false),
        ("off, still", Some(State::Fallback), false),
        ("glass, still", None, false),
        ("off, still", Some(State::Fallback), false),
        ("glass, still", None, false),
        ("off, still", Some(State::Fallback), false),
    ];
    let mut rows = Vec::new();
    let mut stopped = false;
    for (label, state, sliding) in phases {
        glass.force(&ui, state);
        ui.run_until(|| false, Duration::from_millis(100)).unwrap();
        if gallery.glass_playing() != Some(sliding) {
            let (x, y) = centre(gallery.cards()[0]);
            gallery.click(x, y).unwrap();
        }
        let touched = |ms| {
            ui.run_until(
                move || cost::last_input_tick() != since,
                Duration::from_millis(ms),
            )
            .unwrap()
        };
        if touched(2000) {
            stopped = true;
            break;
        }
        query.collect();
        let t0 = std::time::Instant::now();
        if touched(8000) {
            stopped = true;
            break;
        }
        query.collect();
        let secs = t0.elapsed().as_secs_f64();
        rows.push((label, secs, query.compositor_3d()));
    }
    glass.force(&ui, None);
    drop(gallery);

    let mut md = String::new();
    let _ = writeln!(md, "# What glass costs the graphics card (F1.6, `02` §3)\n");
    let _ = writeln!(
        md,
        "The Glass page over the whole primary monitor ({w} × {h}, {hz:.0} Hz), dark, \
         English, on top; the desktop compositor's 3D engine time. \"off\" = glass forced \
         off, each plate its tint over the same moving pattern. While the pattern slides \
         the compositor makes a frame at every refresh.\n"
    );
    let _ = writeln!(md, "| Phase | Seconds | dwm 3D % | dwm ms a frame |");
    let _ = writeln!(md, "|---|---|---|---|");
    // A frame a refresh while the pattern slides.
    let per_frame = |gpu: f64| gpu / 100.0 * 1000.0 / hz;
    for &(label, secs, gpu) in &rows {
        let _ = writeln!(
            md,
            "| {label} | {secs:.1} | {gpu:.2} | {:.3} |",
            per_frame(gpu)
        );
    }
    let mean = |label: &str| {
        let hits: Vec<f64> = rows
            .iter()
            .filter(|r| r.0 == label)
            .map(|r| per_frame(r.2))
            .collect();
        hits.iter().sum::<f64>() / hits.len().max(1) as f64
    };
    if stopped {
        let _ = writeln!(md, "\nStopped at the first input: not a measurement.");
    } else {
        let added = mean("glass, sliding") - mean("off, sliding");
        let _ = writeln!(
            md,
            "\nWhile the pattern slides, glass adds {added:.3} ms a frame (budget: under 0.3)."
        );
        // The still phases of one kind: their mean %, lowest, highest.
        let still = |label: &str| {
            let gpu: Vec<f64> = rows.iter().filter(|r| r.0 == label).map(|r| r.2).collect();
            (
                gpu.iter().sum::<f64>() / gpu.len().max(1) as f64,
                gpu.iter().copied().fold(f64::INFINITY, f64::min),
                gpu.iter().copied().fold(0.0, f64::max),
            )
        };
        let (g, o) = (still("glass, still"), still("off, still"));
        let _ = writeln!(
            md,
            "Still: the compositor's 3D engine {:.2} % with glass ({:.2}–{:.2}), {:.2} % \
             without ({:.2}–{:.2}) (budget: nothing added).",
            g.0, g.1, g.2, o.0, o.1, o.2
        );
    }
    std::fs::write(&out, &md).unwrap();
    print!("{md}");
    ui.motion().force_reduced(None);
    assert!(!stopped, "stopped at the first input");
}

/// The measures `glass_gpu_cost` takes.
mod cost {
    use windows::core::PCWSTR;
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT,
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    };

    /// `PDH_FMT_NOCAP100`: an engine's share is not cut at 100.
    const NOCAP100: u32 = 0x8000;

    /// The GPU engines' use, read between two `collect`s (`xtask measure`'s
    /// way). Without a GPU driver (the lab machine) it reads nothing.
    pub struct Query {
        query: PDH_HQUERY,
        engines: Option<PDH_HCOUNTER>,
    }

    impl Query {
        pub fn new() -> Self {
            let mut query = PDH_HQUERY::default();
            // SAFETY: `query` is a valid place for the handle.
            let opened = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } == 0;
            assert!(opened, "PdhOpenQuery failed");
            let path: Vec<u16> = r"\GPU Engine(*)\Utilization Percentage"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: the path is NUL-terminated and lives through the call;
            // `counter` is a valid place for the handle.
            let added =
                unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) }
                    == 0;
            Self {
                query,
                engines: added.then_some(counter),
            }
        }

        pub fn collect(&self) {
            // SAFETY: the query is open until `drop`.
            let _ = unsafe { PdhCollectQueryData(self.query) };
        }

        /// The desktop compositor's 3D engines' use since the collect
        /// before the last, %, added up (NaN when there is no reading).
        pub fn compositor_3d(&self) -> f64 {
            let Some(counter) = self.engines else {
                return f64::NAN;
            };
            let dwm = super::common::compositors();
            let format = PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100);
            let (mut size, mut count) = (0u32, 0u32);
            // SAFETY: without a buffer PDH only reports the size it needs.
            let s = unsafe {
                PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None)
            };
            if s != PDH_MORE_DATA || size == 0 {
                return f64::NAN;
            }
            // u64s keep the items 8-byte aligned.
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            // SAFETY: the buffer is as large as PDH asked for and aligned.
            let s = unsafe {
                PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(items))
            };
            if s != 0 {
                return f64::NAN;
            }
            let mut sum = 0.0;
            for k in 0..count as usize {
                // SAFETY: PDH wrote `count` items; their names point into the
                // buffer, which lives until the end of this function.
                let item = unsafe { &*items.add(k) };
                // SAFETY: as above, a NUL-terminated name in the buffer.
                let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                let pid = name
                    .strip_prefix("pid_")
                    .and_then(|r| r.split('_').next())
                    .and_then(|p| p.parse::<u32>().ok());
                let status = item.FmtValue.CStatus;
                let valid = status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA;
                if valid && name.ends_with("engtype_3D") && pid.is_some_and(|p| dwm.contains(&p)) {
                    // SAFETY: PDH_FMT_DOUBLE fills the double of the union.
                    sum += unsafe { item.FmtValue.Anonymous.doubleValue };
                }
            }
            sum
        }
    }

    impl Drop for Query {
        fn drop(&mut self) {
            // SAFETY: opened in `new`, closed once.
            let _ = unsafe { PdhCloseQuery(self.query) };
        }
    }

    /// The primary monitor's refresh rate, Hz.
    pub fn refresh_rate() -> f64 {
        use windows::Win32::Graphics::Gdi::{
            EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS,
        };
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: `mode` is sized as the call requires; no device name means
        // the primary display.
        let ok = unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode) };
        if ok.as_bool() && mode.dmDisplayFrequency > 1 {
            f64::from(mode.dmDisplayFrequency)
        } else {
            60.0
        }
    }

    /// The tick count of the last keyboard or mouse input in this session.
    pub fn last_input_tick() -> u32 {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: `info` is sized as the call requires.
        let _ = unsafe { GetLastInputInfo(&mut info) };
        info.dwTime
    }

    /// Seconds since the last keyboard or mouse input.
    pub fn idle_secs() -> f64 {
        use windows::Win32::System::SystemInformation::GetTickCount;
        // SAFETY: no arguments.
        let now = unsafe { GetTickCount() };
        f64::from(now.wrapping_sub(last_input_tick())) / 1000.0
    }

    /// Whether a full-screen program is in front, as Windows decides it for
    /// notifications.
    pub fn full_screen() -> bool {
        use windows::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        // SAFETY: no arguments.
        unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| {
            s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE
        })
    }
}
