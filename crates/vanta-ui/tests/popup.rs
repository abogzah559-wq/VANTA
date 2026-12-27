//! Popups in windows of their own (F1.11): where Windows' rules put them
//! by an element, beside an item, at a point and in the toasts' corner
//! near the edges of the work area; how a window's popups stack; that a
//! tooltip lets the pointer through; and that the pointer on a popup
//! reaches its window's input where the popup shows, past the window's
//! edge.
//!
//! The windows open off every screen and never take the focus; the popups
//! shown are off every screen too, and no real input is made. Placement
//! is only asked of Windows: nothing shows there.
#![allow(unsafe_code)]

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use vanta_ui::input::{Event, Interactive, Map};
use vanta_ui::layout::{Align, Insets, Kind, Leaf, Props, Rect, Size, Tree};
use vanta_ui::popup::{self, Anchor, Band, Pass, PopupWindow};
use vanta_ui::tokens::Theme;
use vanta_ui::{Ui, Window, WindowOptions};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowLongPtrW, SendMessageW, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};

/// The gap between an element and its menu, DIPs.
const GAP: f32 = 4.0;

/// A window off every screen, and the work area of the monitor nearest it
/// in its DIPs.
struct Test {
    ui: Rc<Ui>,
    window: Window,
    work: Rect,
}

impl Test {
    fn new() -> Self {
        let ui = Ui::new().unwrap();
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta-ui popup test",
                size: (400.0, 300.0),
                position: Some(common::offscreen()),
                quiet: true,
                theme: Theme::Dark,
                title_bar: None,
                scale: None,
                ..WindowOptions::default()
            },
        )
        .unwrap();
        let hwnd = window.hwnd().unwrap();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut origin = POINT::default();
        // SAFETY: plain queries of this thread's window; the structure
        // says its size.
        unsafe {
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
            let _ = ClientToScreen(hwnd, &mut origin);
        }
        let (w, s) = (info.rcWork, window.scale());
        let work = Rect::new(
            (w.left - origin.x) as f32 / s,
            (w.top - origin.y) as f32 / s,
            (w.right - w.left) as f32 / s,
            (w.bottom - w.top) as f32 / s,
        );
        Self { ui, window, work }
    }

    fn right(&self) -> f32 {
        self.work.x + self.work.w
    }

    fn bottom(&self) -> f32 {
        self.work.y + self.work.h
    }

    fn inside(&self, r: Rect) -> bool {
        let w = self.work;
        r.x >= w.x - 1.0
            && r.y >= w.y - 1.0
            && r.x + r.w <= w.x + w.w + 1.0
            && r.y + r.h <= w.y + w.h + 1.0
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

#[test]
fn a_menu_goes_under_its_element_and_over_it_at_the_foot_of_the_work_area() {
    let t = Test::new();
    let size = Size::new(200.0, 300.0);
    let (x, y) = (t.work.x + 100.0, t.work.y + 40.0);

    let element = Rect::new(x, y, 120.0, 32.0);
    let p = popup::place(&t.window, Anchor::Below(element), size, GAP, false).unwrap();
    assert!(!p.flipped, "{p:?}");
    assert!(near(p.frame.y, y + 32.0 + GAP), "under it: {p:?}");
    assert!(near(p.frame.x, x), "from its start: {p:?}");
    assert_eq!((p.frame.w, p.frame.h), (size.w, size.h));

    let element = Rect::new(x, t.bottom() - 60.0, 120.0, 32.0);
    let p = popup::place(&t.window, Anchor::Below(element), size, GAP, false).unwrap();
    assert!(p.flipped, "{p:?}");
    assert!(
        near(p.frame.y + p.frame.h, element.y - GAP),
        "over it: {p:?}"
    );
    assert!(t.inside(p.frame), "{p:?} in {:?}", t.work);

    // At the end edge it comes back inside the work area.
    let element = Rect::new(t.right() - 60.0, y, 40.0, 32.0);
    let p = popup::place(&t.window, Anchor::Below(element), size, GAP, false).unwrap();
    assert!(
        near(p.frame.x + p.frame.w, t.right()),
        "{p:?} in {:?}",
        t.work
    );

    // Right to left, it hangs from its element's end.
    let element = Rect::new(x + 300.0, y, 120.0, 32.0);
    let p = popup::place(&t.window, Anchor::Below(element), size, GAP, true).unwrap();
    assert!(near(p.frame.x + p.frame.w, element.x + element.w), "{p:?}");
}

/// A bar's button stands at its screen's very foot: the point under it is
/// already on the screen below, when there is one. Its menu, its tooltip
/// and its previews open over it, on its own screen; so do those of the
/// last button at a screen's side.
#[test]
fn what_opens_at_a_screens_edge_stays_on_that_screen() {
    let t = Test::new();
    let s = t.window.scale();
    let mut origin = POINT::default();
    // SAFETY: this thread's window; a live slot.
    unsafe {
        let _ = ClientToScreen(t.window.hwnd().unwrap(), &mut origin);
    }
    let size = Size::new(200.0, 300.0);
    for screen in common::screens() {
        // The screen in the window's DIPs.
        let on = Rect::new(
            (screen.left - origin.x) as f32 / s,
            (screen.top - origin.y) as f32 / s,
            (screen.right - screen.left) as f32 / s,
            (screen.bottom - screen.top) as f32 / s,
        );
        // A popup is as large as its own screen's scale makes it: `k` of the
        // window's DIPs to each of its own.
        let middle = Anchor::At((on.x + on.w / 2.0, on.y + on.h / 2.0));
        let k = popup::monitor_at(&t.window, middle).unwrap().scale / s;
        let within = |r: Rect| {
            r.x >= on.x - 1.0
                && r.y >= on.y - 1.0
                && r.x + r.w * k <= on.x + on.w + 1.0
                && r.y + r.h * k <= on.y + on.h + 1.0
        };
        let foot = on.y + on.h - 48.0;
        for element in [
            Rect::new(on.x + 300.0, foot, 48.0, 48.0),
            Rect::new(on.x, foot, 48.0, 48.0),
            Rect::new(on.x + on.w - 48.0, foot, 48.0, 48.0),
        ] {
            for rtl in [false, true] {
                for anchor in [
                    Anchor::Below(element),
                    Anchor::Centred(element),
                    Anchor::Beside(element),
                ] {
                    let p = popup::place(&t.window, anchor, size, GAP, rtl).unwrap();
                    assert!(within(p.frame), "{anchor:?}, {rtl}: {p:?} past {on:?}");
                }
                let below = Anchor::Below(element);
                let p = popup::place(&t.window, below, size, GAP, rtl).unwrap();
                assert!(p.flipped, "{p:?}");
                assert!(near(p.frame.y + p.frame.h * k, element.y - GAP), "{p:?}");
            }
        }
    }
}

#[test]
fn a_submenu_goes_beside_its_item_and_to_the_other_side_at_the_edge() {
    let t = Test::new();
    let size = Size::new(200.0, 160.0);
    let y = t.work.y + 40.0;

    let item = Rect::new(t.work.x + 40.0, y, 200.0, 32.0);
    let p = popup::place(&t.window, Anchor::Beside(item), size, GAP, false).unwrap();
    assert!(!p.flipped, "{p:?}");
    assert!(p.frame.x >= item.x + item.w - 1.0, "after it: {p:?}");
    // Its first item level with the item: its top a menu's padding over.
    assert!(near(p.frame.y, y - GAP), "level with it: {p:?}");

    let item = Rect::new(t.right() - 220.0, y, 200.0, 32.0);
    let p = popup::place(&t.window, Anchor::Beside(item), size, GAP, false).unwrap();
    assert!(p.flipped, "{p:?}");
    assert!(p.frame.x + p.frame.w <= item.x + 1.0, "before it: {p:?}");
    assert!(t.inside(p.frame), "{p:?} in {:?}", t.work);

    // Right to left it goes before the item (to its left), and after it at
    // the start edge.
    let item = Rect::new(t.right() - 400.0, y, 200.0, 32.0);
    let p = popup::place(&t.window, Anchor::Beside(item), size, GAP, true).unwrap();
    assert!(!p.flipped, "{p:?}");
    assert!(p.frame.x + p.frame.w <= item.x + 1.0, "{p:?}");
    let item = Rect::new(t.work.x + 20.0, y, 200.0, 32.0);
    let p = popup::place(&t.window, Anchor::Beside(item), size, GAP, true).unwrap();
    assert!(p.flipped, "{p:?}");
    assert!(p.frame.x >= item.x + item.w - 1.0, "{p:?}");
}

#[test]
fn a_context_menu_opens_from_its_point_and_over_it_at_the_foot() {
    let t = Test::new();
    let size = Size::new(200.0, 240.0);

    let at = (t.work.x + 50.0, t.work.y + 50.0);
    let p = popup::place(&t.window, Anchor::At(at), size, GAP, false).unwrap();
    assert!(!p.flipped, "{p:?}");
    assert!(near(p.frame.x, at.0) && near(p.frame.y, at.1), "{p:?}");

    let at = (t.right() - 10.0, t.bottom() - 10.0);
    let p = popup::place(&t.window, Anchor::At(at), size, GAP, false).unwrap();
    assert!(p.flipped, "{p:?}");
    assert!(near(p.frame.y + p.frame.h, at.1), "up from it: {p:?}");
    // Along the line it only comes back inside, as Windows' own.
    assert!(near(p.frame.x + p.frame.w, t.right()), "back inside: {p:?}");
    assert!(t.inside(p.frame), "{p:?} in {:?}", t.work);
}

#[test]
fn a_tooltip_goes_under_its_element_in_its_middle_and_over_it_at_the_foot() {
    let t = Test::new();
    let size = Size::new(120.0, 28.0);
    let element = Rect::new(t.work.x + 300.0, t.work.y + 40.0, 40.0, 40.0);
    let p = popup::place(&t.window, Anchor::Centred(element), size, GAP, false).unwrap();
    assert!(!p.flipped, "{p:?}");
    assert!(near(p.frame.x + p.frame.w / 2.0, 320.0 + t.work.x), "{p:?}");
    assert!(near(p.frame.y, element.y + element.h + GAP), "{p:?}");

    let element = Rect::new(t.work.x + 300.0, t.bottom() - 40.0, 40.0, 40.0);
    let p = popup::place(&t.window, Anchor::Centred(element), size, GAP, false).unwrap();
    assert!(p.flipped, "{p:?}");
    assert!(near(p.frame.y + p.frame.h, element.y - GAP), "{p:?}");
}

#[test]
fn toasts_go_at_the_end_of_the_foot_of_the_work_area() {
    let t = Test::new();
    let size = Size::new(360.0, 120.0);
    let f = popup::corner(&t.window, size, 16.0, false).unwrap();
    assert!(near(f.x + f.w, t.right() - 16.0), "{f:?} in {:?}", t.work);
    assert!(near(f.y + f.h, t.bottom() - 16.0), "{f:?} in {:?}", t.work);
    let f = popup::corner(&t.window, size, 16.0, true).unwrap();
    assert!(near(f.x, t.work.x + 16.0), "{f:?} in {:?}", t.work);
}

/// Where each of `hwnds` is among the screen's windows, the top first.
fn depth(hwnds: &[HWND]) -> Vec<usize> {
    let mut at = vec![usize::MAX; hwnds.len()];
    // SAFETY: plain queries; a window that goes while it is walked ends
    // the walk.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        let mut i = 0;
        while let Some(w) = h {
            if let Some(k) = hwnds.iter().position(|&x| x == w) {
                at[k] = i;
            }
            i += 1;
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    at
}

fn ex_style(hwnd: HWND) -> u32 {
    // SAFETY: a plain query.
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 }
}

#[test]
fn a_windows_popups_stack_toasts_then_menus_as_raised_then_its_tooltip() {
    let t = Test::new();
    let make = |band, pass| {
        let p = PopupWindow::new(&t.window, band, pass).unwrap();
        p.place(Rect::new(20.0, 20.0, 100.0, 60.0)).unwrap();
        p
    };
    let toast = make(Band::Toast, Pass::Takes);
    let first = make(Band::Menu, Pass::Takes);
    let second = make(Band::Menu, Pass::Takes);
    let tip = make(Band::Tip, Pass::Through);
    tip.show();
    second.show();
    toast.show();
    first.show();
    // Raised again: the first menu above the second.
    let windows = |p: &PopupWindow| [p.hwnd().unwrap(), p.visual_hwnd().unwrap()];
    // The tooltip has one window: it shows and lets the pointer through.
    assert_eq!(tip.hwnd(), tip.visual_hwnd());
    // Each with the window that takes its pointer over the one that shows.
    let order: Vec<HWND> = std::iter::once(tip.hwnd().unwrap())
        .chain([&first, &second, &toast].into_iter().flat_map(windows))
        .collect();
    let at = depth(&order);
    assert!(at.iter().all(|&i| i != usize::MAX), "{at:?}");
    assert!(at.windows(2).all(|w| w[0] < w[1]), "top first: {at:?}");
    let owner = t.window.hwnd().unwrap();
    for p in [&tip, &first, &second, &toast] {
        for hwnd in windows(p) {
            // SAFETY: a plain query.
            assert_eq!(unsafe { GetWindow(hwnd, GW_OWNER) }.ok(), Some(owner));
            let ex = ex_style(hwnd);
            assert_ne!(ex & WS_EX_NOACTIVATE.0, 0, "never active");
            assert_ne!(ex & WS_EX_TOPMOST.0, 0, "over other apps");
        }
    }
    let shows = ex_style(first.visual_hwnd().unwrap());
    assert_ne!(
        shows & WS_EX_TRANSPARENT.0,
        0,
        "its shadows let the pointer through"
    );
    assert_ne!(shows & WS_EX_LAYERED.0, 0);
    let takes = ex_style(first.hwnd().unwrap());
    assert_eq!(
        takes & WS_EX_TRANSPARENT.0,
        0,
        "its plate takes the pointer"
    );
    let tips = ex_style(tip.visual_hwnd().unwrap());
    assert_ne!(tips & WS_EX_TRANSPARENT.0, 0, "the tooltip lets it through");
    tip.hide();
    assert!(!tip.shown());
    drop(t.ui);
}

fn point(x: i32, y: i32) -> isize {
    ((y as u16 as isize) << 16) | (x as u16 as isize)
}

#[test]
fn the_pointer_on_a_popup_reaches_its_window_where_the_popup_shows() {
    let t = Test::new();
    // A node past the window's end edge, in a part shown apart: a menu
    // that hangs out of its window.
    let mut tree = Tree::new();
    let root = tree.add(Kind::Padding(Insets::all(0.0)), Props::default());
    let part = tree.add(
        Kind::Padding(Insets {
            start: 450.0,
            top: 20.0,
            end: 0.0,
            bottom: 0.0,
        }),
        Props {
            min: Size::new(570.0, 60.0),
            ..Props::aligned(Align::Start, Align::Start)
        },
    );
    let node = tree.add(
        Kind::Leaf(Leaf::Fixed(Size::new(120.0, 40.0))),
        Props::aligned(Align::Start, Align::Start),
    );
    tree.append(part, node);
    tree.append(root, part);
    tree.set_root(root);
    tree.set_apart(part, true);
    let (w, h) = t.window.size();
    tree.layout(Size::new(w, h), t.window.scale(), Default::default());
    let r = tree.absolute(node);
    assert!(
        r.x >= 450.0 && near(r.y, 20.0) && near(r.w, 120.0),
        "past the edge: {r:?}"
    );
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    t.window
        .on_input(move |_, e| seen.borrow_mut().push(e.clone()));
    let interactive: HashMap<_, _> = [(node, Interactive::default())].into();
    t.window.set_targets(Map::new(&tree, &interactive));

    let p = PopupWindow::new(&t.window, Band::Menu, Pass::Takes).unwrap();
    p.set_part(part);
    p.place(r).unwrap();
    p.show();
    let hwnd = p.hwnd().unwrap();
    let send = |msg: u32, wparam: usize, lparam: isize| {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
    };
    let s = p.scale();
    let (x, y) = ((60.0 * s) as i32, (20.0 * s) as i32);
    send(WM_MOUSEMOVE, 0, point(x, y));
    assert!(
        events.borrow().contains(&Event::Hover(node, true)),
        "{:?}",
        events.borrow()
    );
    send(WM_LBUTTONDOWN, 1, point(x, y));
    // SAFETY: a plain query.
    let keeper = unsafe { GetCapture() };
    assert_eq!(keeper, hwnd, "the popup keeps it while pressed");
    send(WM_LBUTTONUP, 0, point(x, y));
    // SAFETY: a plain query.
    assert_ne!(unsafe { GetCapture() }, hwnd, "let go after");
    let events = std::mem::take(&mut *events.borrow_mut());
    assert!(events.contains(&Event::Press(node, true)), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Invoke(n, _) if *n == node)),
        "{events:?}"
    );
}
