//! Input through a real window: the window keeps the pointer while a node
//! is pressed and sets its shape, the wheel scrolls by Windows' lines, Tab
//! draws the focus ring and Alt the access keys, Shift and Ctrl are read
//! with the keys, characters outside the BMP arrive whole, the IME is on
//! only for a node that takes text and goes where its caret is, and the
//! context menu key asks for the focused node's menu.
//!
//! Everything is sent to the window as messages: the windows open off
//! every screen, never take the focus, and no real input is made.
#![allow(unsafe_code)]

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::input::{By, Chord, Cursor, Event, Interactive, Key, Map, Mods};
use vanta_ui::layout::{
    Align, Insets, Kind, Leaf, NodeId, Props, Rect, ScrollAxis, Size, Stack, Tree,
};
use vanta_ui::tokens::{Color, Theme, ACCENT_DEFAULT, BG_BASE, TEXT_SECONDARY};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionWindow, ImmGetContext, ImmReleaseContext, COMPOSITIONFORM,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyboardState, ReleaseCapture, SetCapture, SetKeyboardState, VK_CONTROL,
    VK_ESCAPE, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursor, GetWindowRect, LoadCursorW, SendMessageW, SystemParametersInfoW, HTCLIENT, IDC_HAND,
    SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CHAR, WM_CONTEXTMENU,
    WM_DPICHANGED, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WM_SETFOCUS, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// A window with `nodes` 120 × 40 in a column, 20 DIPs from its corner and
/// 20 apart, and every event it hands out.
struct Test {
    ui: Rc<Ui>,
    window: Window,
    tree: Tree,
    nodes: Vec<NodeId>,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Test {
    fn new(what: &[Interactive]) -> Self {
        let ui = Ui::new().unwrap();
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta-ui input test",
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
        let mut tree = Tree::new();
        let root = tree.add(Kind::Padding(Insets::all(20.0)), Props::default());
        let column = tree.add(
            Kind::Stack(Stack::column().gap(20.0).align(Align::Start)),
            Props::aligned(Align::Start, Align::Start),
        );
        tree.append(root, column);
        let nodes: Vec<_> = what
            .iter()
            .map(|_| {
                let id = tree.add(
                    Kind::Leaf(Leaf::Fixed(Size::new(120.0, 40.0))),
                    Props::default(),
                );
                tree.append(column, id);
                id
            })
            .collect();
        tree.set_root(root);
        let (w, h) = window.size();
        tree.layout(Size::new(w, h), window.scale(), Default::default());
        let interactive: HashMap<_, _> = nodes.iter().copied().zip(what.iter().copied()).collect();
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&events);
        window.on_input(move |_, e| seen.borrow_mut().push(e.clone()));
        window.set_targets(Map::new(&tree, &interactive));
        Self {
            ui,
            window,
            tree,
            nodes,
            events,
        }
    }

    fn hwnd(&self) -> HWND {
        self.window.hwnd().unwrap()
    }

    fn send(&self, msg: u32, wparam: usize, lparam: isize) -> isize {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(self.hwnd(), msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
    }

    /// The events handed out since the last call.
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    /// The middle of a node, physical pixels in the client area.
    fn middle(&self, node: NodeId) -> (i32, i32) {
        let r = self.tree.absolute(node);
        let s = self.window.scale();
        (
            ((r.x + r.w / 2.0) * s).round() as i32,
            ((r.y + r.h / 2.0) * s).round() as i32,
        )
    }

    fn key(&self, vk: u16) {
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        self.send(WM_KEYUP, usize::from(vk), 1 | (1 << 30) | (1 << 31));
    }

    /// Until nothing moves (at least 300 ms, at most 2 s).
    fn settle(&self) {
        self.ui
            .run_until(|| false, Duration::from_millis(300))
            .unwrap();
        let motion = Rc::clone(self.ui.motion());
        self.ui
            .run_until(move || motion.running() == 0, Duration::from_secs(2))
            .unwrap();
    }
}

fn point(x: i32, y: i32) -> isize {
    ((y as u16 as isize) << 16) | (x as u16 as isize)
}

fn near(got: [u8; 3], want: Color) -> bool {
    let want = [want.r, want.g, want.b].map(|v| (v * 255.0).round() as i32);
    got.iter()
        .zip(want)
        .all(|(&g, w)| (i32::from(g) - w).abs() <= 3)
}

/// The keys held, as this thread sees them, for the length of `f`.
fn holding(keys: &[u16], f: impl FnOnce()) {
    let mut before = [0u8; 256];
    // SAFETY: the state is this thread's own; both arrays are 256 bytes.
    unsafe {
        GetKeyboardState(&mut before).unwrap();
        let mut held = before;
        for &k in keys {
            held[usize::from(k)] = 0x80;
        }
        SetKeyboardState(&held).unwrap();
    }
    f();
    // SAFETY: as above.
    unsafe { SetKeyboardState(&before).unwrap() };
}

#[test]
fn the_window_keeps_the_pointer_while_a_node_is_pressed_and_sets_its_shape() {
    let link = Interactive {
        cursor: Cursor::Hand,
        ..Interactive::default()
    };
    let t = Test::new(&[link, Interactive::default()]);
    let (x, y) = t.middle(t.nodes[0]);
    t.send(WM_MOUSEMOVE, 0, point(x, y));
    assert_eq!(t.take(), [Event::Hover(t.nodes[0], true)]);
    let set = t.send(
        WM_SETCURSOR,
        t.hwnd().0 as usize,
        (WM_MOUSEMOVE as isize) << 16 | HTCLIENT as isize,
    );
    // SAFETY: plain queries of shared system cursors.
    unsafe {
        assert_eq!(set, 1);
        assert_eq!(GetCursor(), LoadCursorW(None, IDC_HAND).unwrap());
    }

    t.send(WM_LBUTTONDOWN, 1, point(x, y));
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetCapture() }, t.hwnd(), "kept while pressed");
    t.send(WM_LBUTTONUP, 0, point(x, y));
    // SAFETY: a plain query.
    assert_ne!(unsafe { GetCapture() }, t.hwnd(), "let go after");
    let events = t.take();
    assert!(
        events.contains(&Event::Press(t.nodes[0], true)),
        "{events:?}"
    );
    assert!(
        events.contains(&Event::Invoke(t.nodes[0], By::Pointer)),
        "{events:?}"
    );

    // The real pointer is not over this window: Windows says it left.
    t.settle();
    assert_eq!(t.take(), [Event::Hover(t.nodes[0], false)]);
}

/// Windows keeps the pointer for the window while it is dragged by its
/// title bar: what the window shows changing meanwhile (the Overview's
/// readings, once a second) must not end that.
#[test]
fn a_window_that_changes_while_windows_drags_it_does_not_let_go() {
    let t = Test::new(&[Interactive::default()]);
    let node = t.nodes[0];
    let again = || {
        let what = HashMap::from([(node, Interactive::default())]);
        t.window.set_targets(Map::new(&t.tree, &what));
    };
    // As Windows' own loop does.
    // SAFETY: this thread's window.
    unsafe { SetCapture(t.hwnd()) };
    again();
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetCapture() }, t.hwnd(), "Windows still drags it");
    // SAFETY: given back as Windows does at the end.
    unsafe { ReleaseCapture() }.unwrap();
    // A press of ours is still kept, through a change too, and let go of.
    let (x, y) = t.middle(node);
    t.send(WM_LBUTTONDOWN, 1, point(x, y));
    again();
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetCapture() }, t.hwnd(), "kept while pressed");
    t.send(WM_LBUTTONUP, 0, point(x, y));
    // SAFETY: a plain query.
    assert_ne!(unsafe { GetCapture() }, t.hwnd(), "let go after");
    // Taken from it, then dragged: not given back either.
    t.send(WM_LBUTTONDOWN, 1, point(x, y));
    // SAFETY: this thread's window; Windows tells it that it lost it.
    unsafe { ReleaseCapture() }.unwrap();
    // SAFETY: as above.
    unsafe { SetCapture(t.hwnd()) };
    again();
    // SAFETY: a plain query.
    assert_eq!(unsafe { GetCapture() }, t.hwnd(), "Windows still drags it");
    // SAFETY: given back as Windows does at the end.
    unsafe { ReleaseCapture() }.unwrap();
}

#[test]
fn the_wheel_scrolls_by_the_lines_windows_says() {
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui wheel test",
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
    let mut tree = Tree::new();
    let scroll = tree.add(
        Kind::Scroll(ScrollAxis::Vertical),
        Props::fixed(200.0, 100.0),
    );
    let long = tree.add(
        Kind::Leaf(Leaf::Fixed(Size::new(200.0, 2000.0))),
        Props::default(),
    );
    tree.append(scroll, long);
    tree.set_root(scroll);
    let (w, h) = window.size();
    tree.layout(Size::new(w, h), window.scale(), Default::default());
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&events);
    window.on_input(move |_, e| seen.borrow_mut().push(e.clone()));
    window.set_targets(Map::new(&tree, &HashMap::new()));

    let hwnd = window.hwnd().unwrap();
    let s = window.scale();
    let mut at = POINT {
        x: (100.0 * s) as i32,
        y: (50.0 * s) as i32,
    };
    let mut lines = 3u32;
    // SAFETY: a point in and out; a u32 setting written to `lines`; a
    // message to this thread's window.
    let used = unsafe {
        let _ = ClientToScreen(hwnd, &mut at);
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some((&raw mut lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .unwrap();
        // One notch towards the user: down.
        SendMessageW(
            hwnd,
            WM_MOUSEWHEEL,
            Some(WPARAM(((-120i16) as u16 as usize) << 16)),
            Some(LPARAM(point(at.x, at.y))),
        )
    };
    assert_eq!(used.0, 0);
    let step = if lines == u32::MAX {
        100.0
    } else {
        lines as f32 * 16.0
    };
    assert_eq!(*events.borrow(), [Event::Scroll(scroll, (0.0, step))]);
}

#[test]
fn the_focus_ring_wears_the_users_accent() {
    let t = Test::new(&[Interactive::default()]);
    let green = Color::rgb(0x2E9E62);
    t.ui.set_accent(Some(green));
    t.send(WM_SETFOCUS, 0, 0);
    t.key(VK_TAB.0);
    t.settle();
    let s = t.window.scale();
    let node = t.tree.absolute(t.nodes[0]);
    let left = (node.x * s).round() as i32;
    let middle = ((node.y + node.h / 2.0) * s).round() as i32;
    let image = common::capture(t.hwnd(), true).unwrap();
    let ring = image.rgb(left - 3, middle);
    assert!(near(ring, green), "{ring:?}");
}

#[test]
fn tab_draws_the_focus_ring_and_alt_the_access_keys() {
    let key = |c| Interactive {
        access_key: Some(c),
        radius: 10.0,
        ..Interactive::default()
    };
    let t = Test::new(&[key('j'), key('k')]);
    t.send(WM_SETFOCUS, 0, 0);
    t.key(VK_TAB.0);
    assert_eq!(t.take(), [Event::Focus(t.nodes[0], true)]);
    let ring = t.window.ring().expect("a ring after Tab");
    let s = t.window.scale();
    let node = t.tree.absolute(t.nodes[0]);
    let reach = 4.0 / s;
    assert_eq!(
        ring,
        Rect::new(
            node.x - reach,
            node.y - reach,
            node.w + 2.0 * reach,
            node.h + 2.0 * reach
        )
    );
    t.settle();
    let image = common::capture(t.hwnd(), true).unwrap();
    let left = (node.x * s).round() as i32;
    let middle = ((node.y + node.h / 2.0) * s).round() as i32;
    let base = BG_BASE.get(Theme::Dark);
    // Two pixels of gap, then two of accent.
    assert!(
        near(image.rgb(left - 1, middle), base),
        "gap {:?}",
        image.rgb(left - 1, middle)
    );
    assert!(near(image.rgb(left - 2, middle), base));
    assert!(
        near(image.rgb(left - 3, middle), ACCENT_DEFAULT),
        "ring {:?}",
        image.rgb(left - 3, middle)
    );
    assert!(near(image.rgb(left - 4, middle), ACCENT_DEFAULT));
    assert!(near(image.rgb(left - 5, middle), base));

    // Space held: the node is pressed and shrinks to 0.97 about its middle
    // (the app's part); the ring shrinks with it, about 2 px in at each
    // side of this 120-DIP node.
    t.send(WM_KEYDOWN, usize::from(VK_SPACE.0), 1);
    assert_eq!(t.take(), [Event::Press(t.nodes[0], true)]);
    t.settle();
    let image = common::capture(t.hwnd(), true).unwrap();
    assert!(
        near(image.rgb(left - 4, middle), base),
        "{:?}",
        image.rgb(left - 4, middle)
    );
    let inner = image.rgb(left - 1, middle);
    assert!(i32::from(inner[2]) > 128, "ring 2 px in {inner:?}");
    t.send(WM_KEYUP, usize::from(VK_SPACE.0), 1 | (1 << 30) | (1 << 31));
    assert_eq!(
        t.take(),
        [
            Event::Press(t.nodes[0], false),
            Event::Invoke(t.nodes[0], By::Keyboard)
        ]
    );
    t.settle();
    let image = common::capture(t.hwnd(), true).unwrap();
    assert!(
        near(image.rgb(left - 3, middle), ACCENT_DEFAULT),
        "back {:?}",
        image.rgb(left - 3, middle)
    );

    // Alt down and up on its own.
    let alt = 1 | (1 << 29);
    t.send(WM_SYSKEYDOWN, 0x12, alt);
    assert_eq!(t.send(WM_SYSKEYUP, 0x12, alt | (1 << 30) | (1 << 31)), 0);
    assert_eq!(t.take(), [Event::AccessKeys(true)]);
    let tips = t.window.access_keys();
    assert_eq!(tips.iter().map(|&(k, _)| k).collect::<String>(), "JK");
    t.settle();
    let image = common::capture(t.hwnd(), true).unwrap();
    for (_, r) in &tips {
        let inside = image.rgb(((r.x + 3.0) * s) as i32, ((r.y + r.h / 2.0) * s) as i32);
        assert!(
            near(inside, TEXT_SECONDARY.get(Theme::Dark)),
            "a key cap {inside:?}"
        );
        // Centred on its node.
        let centred = t
            .nodes
            .iter()
            .map(|&n| t.tree.absolute(n))
            .any(|n| (r.x + r.w / 2.0 - (n.x + n.w / 2.0)).abs() <= 1.0);
        assert!(centred, "{r:?}");
    }
    // As Windows places keytips, a focus ring's reach (4 px) from the
    // node's bottom edge: under the last node; over the first, since under
    // it (a gap of 20) the tip would cover the next node.
    let reach = 4.0 / s;
    let (first, last) = (t.tree.absolute(t.nodes[0]), t.tree.absolute(t.nodes[1]));
    let (over, under) = (tips[0].1, tips[1].1);
    assert!(
        (over.y + over.h - (first.y + first.h - reach)).abs() <= 1.0,
        "{over:?}"
    );
    assert!(
        (under.y - (last.y + last.h + reach)).abs() <= 1.0,
        "{under:?}"
    );
    t.send(WM_CHAR, usize::from(b'k'), 1);
    assert_eq!(
        t.take(),
        [
            Event::AccessKeys(false),
            Event::Focus(t.nodes[0], false),
            Event::Focus(t.nodes[1], true),
            Event::Invoke(t.nodes[1], By::AccessKey),
        ]
    );
    assert!(t.window.access_keys().is_empty());
}

/// At 125 % and 175 % a key tip is 22.5 and 31.5 pixels high unless its
/// size is kept to whole pixels: soft edges and a resampled letter.
#[test]
fn key_tips_sit_on_whole_pixels_at_any_scale() {
    let key = |c| Interactive {
        access_key: Some(c),
        ..Interactive::default()
    };
    let what = [key('a'), key('w')];
    let mut t = Test::new(&what);
    t.send(WM_SETFOCUS, 0, 0);
    for dpi in [120u32, 168] {
        let mut r = RECT::default();
        // SAFETY: this thread's live window; `r` outlives the call.
        unsafe { GetWindowRect(t.hwnd(), &mut r) }.unwrap();
        t.send(
            WM_DPICHANGED,
            (dpi | (dpi << 16)) as usize,
            &raw const r as isize,
        );
        let s = t.window.scale();
        assert_eq!(s, dpi as f32 / 96.0);
        let (w, h) = t.window.size();
        t.tree.layout(Size::new(w, h), s, Default::default());
        let interactive: HashMap<_, _> = t.nodes.iter().copied().zip(what).collect();
        t.window.set_targets(Map::new(&t.tree, &interactive));
        let alt = 1 | (1 << 29);
        t.send(WM_SYSKEYDOWN, 0x12, alt);
        t.send(WM_SYSKEYUP, 0x12, alt | (1 << 30) | (1 << 31));
        let tips = t.window.access_keys();
        assert_eq!(tips.len(), 2, "{tips:?}");
        for (k, r) in tips {
            for v in [r.x, r.y, r.w, r.h] {
                let px = v * s;
                assert!((px - px.round()).abs() < 0.01, "{dpi} dpi, {k}: {r:?}");
            }
        }
        t.key(VK_ESCAPE.0);
        assert!(t.window.access_keys().is_empty());
        t.take();
    }
}

#[test]
fn shift_and_ctrl_are_read_with_the_keys() {
    let t = Test::new(&[Interactive::default(), Interactive::default()]);
    t.send(WM_SETFOCUS, 0, 0);
    t.window
        .add_shortcut(Chord::new(Mods::CTRL, Key::of('K')), 3);
    holding(&[VK_SHIFT.0], || t.key(VK_TAB.0));
    assert_eq!(t.window.focused(), Some(t.nodes[1]), "Shift+Tab: the last");
    t.take();
    holding(&[VK_CONTROL.0], || t.key(u16::from(b'K')));
    assert_eq!(t.take(), [Event::Shortcut(3)]);
}

#[test]
fn text_arrives_whole_and_the_ime_is_on_only_for_text() {
    let text = Interactive {
        text: true,
        cursor: Cursor::Text,
        ..Interactive::default()
    };
    let t = Test::new(&[Interactive::default(), text]);
    let hwnd = t.hwnd();
    // SAFETY: plain queries of the window's input context.
    let context = || unsafe {
        let himc = ImmGetContext(hwnd);
        let on = !himc.is_invalid();
        if on {
            let _ = ImmReleaseContext(hwnd, himc);
        }
        on
    };
    t.send(WM_SETFOCUS, 0, 0);
    assert!(!context(), "off with nothing focused");
    t.key(VK_TAB.0);
    assert!(!context(), "off for a node that takes no text");
    t.key(VK_TAB.0);
    assert!(context(), "on for text");

    let caret = Rect::new(40.0, 82.0, 1.0, 20.0);
    t.window.set_caret(Some(caret));
    t.send(WM_IME_STARTCOMPOSITION, 0, 0);
    let s = t.window.scale();
    // SAFETY: the window's context, read and released.
    unsafe {
        let himc = ImmGetContext(hwnd);
        let mut form = COMPOSITIONFORM::default();
        assert!(ImmGetCompositionWindow(himc, &mut form).as_bool());
        let _ = ImmReleaseContext(hwnd, himc);
        assert_eq!(
            (form.ptCurrentPos.x, form.ptCurrentPos.y),
            ((40.0 * s).round() as i32, (82.0 * s).round() as i32)
        );
    }
    t.take();

    // U+1F600 comes as two halves.
    t.send(WM_CHAR, 0xD83D, 1);
    t.send(WM_CHAR, 0xDE00, 1);
    assert_eq!(t.take(), [Event::Text(t.nodes[1], "\u{1F600}".into())]);

    // The context-menu key.
    t.send(WM_CONTEXTMENU, hwnd.0 as usize, -1);
    assert_eq!(t.take(), [Event::ContextMenu(Some(t.nodes[1]), None)]);

    holding(&[VK_SHIFT.0], || t.key(VK_TAB.0));
    assert!(!context(), "off again");
}
