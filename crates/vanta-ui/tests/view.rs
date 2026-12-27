//! F2.1's toolkit pieces: a hidden quiet window (a tray icon's) whose menu
//! and card draw although the window itself never shows, a window moved
//! and asked where it is, and a spot flashed for the user that goes again
//! on its own.
//!
//! The windows open off every screen and never take the focus; the menu
//! and the card are placed by Windows' rules, in the nearest work area,
//! and close again.
#![allow(unsafe_code)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::access::Words;
use vanta_ui::layout::{Direction, Rect};
use vanta_ui::tokens::micro::{FLASH_TIMES, PULSE_EVERY};
use vanta_ui::tokens::{Color, Theme};
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::menu::{Header, Item, Menu};
use vanta_ui::{micro, Ui, Window, WindowOptions};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, GWL_EXSTYLE,
    GW_HWNDNEXT, GW_OWNER, WS_EX_TRANSPARENT,
};

/// A tray icon's window: hidden, quiet, 1 × 1, off every screen.
fn hidden(ui: &Rc<Ui>) -> Window {
    Window::new(
        ui,
        &WindowOptions {
            title: "vanta-ui view test",
            size: (1.0, 1.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            hidden: true,
            ..WindowOptions::default()
        },
    )
    .unwrap()
}

/// The shown window that shows a popup of `owner`.
fn shown_popup(owner: HWND) -> Option<HWND> {
    // SAFETY: plain queries.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            if GetWindow(w, GW_OWNER).ok() == Some(owner)
                && IsWindowVisible(w).as_bool()
                && ex & WS_EX_TRANSPARENT.0 != 0
            {
                return Some(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    None
}

/// What the screen shows over `r` (physical pixels), BGRA.
fn screen(r: RECT) -> Vec<u8> {
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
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
        let out =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        out
    }
}

/// The share of the screen under `popup` that it changes: what shows
/// while it is open against what shows once it has gone (`close`). A
/// popup that draws nothing changes none.
fn drawn(ui: &Rc<Ui>, owner: HWND, popup: HWND, close: impl FnOnce()) -> f32 {
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(popup, &mut r).unwrap() };
    let open = screen(r);
    close();
    assert!(ui
        .run_until(|| shown_popup(owner).is_none(), Duration::from_secs(2))
        .unwrap());
    run(ui, 300);
    let gone = screen(r);
    let differ = open
        .as_chunks::<4>()
        .0
        .iter()
        .zip(gone.as_chunks::<4>().0)
        .filter(|(a, b)| a[..3] != b[..3])
        .count();
    differ as f32 / (open.len() / 4) as f32
}

fn run(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

#[test]
fn a_hidden_windows_menu_and_card_draw() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    // Resting on the button that makes a window larger, it has Windows show
    // its layouts there, over the corner where these open.
    let _away = common::Pointer::away();
    run(&ui, 1000);
    let window = hidden(&ui);
    let slot: Rc<RefCell<Option<Menu>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let header = Header {
                mark: Box::new(|_, _| Ok(())),
                title: "VANTA".to_owned(),
                line: "Not recording".to_owned(),
            };
            let items = vec![
                Item::action(1, "Open VANTA"),
                Item::separator(),
                Item::action(2, "Quit"),
            ];
            let (layer, cx) = (b.layer().clone(), Rc::clone(b.cx()));
            let menu = Menu::with_header(&cx, &layer, b.tree(), "VANTA", header, items)?;
            b.floating(menu.clone());
            *slot.borrow_mut() = Some(menu);
            Ok(())
        })
    };
    let view = View::new(
        &ui,
        &window,
        Theme::Dark,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    let owner = window.hwnd().unwrap();
    assert!(!window.visible());

    let menu = slot.borrow().clone().unwrap();
    menu.open(&window, Place::At((0.0, 0.0)), true);
    assert!(ui
        .run_until(|| shown_popup(owner).is_some(), Duration::from_secs(2))
        .unwrap());
    run(&ui, 300);
    // Its plate, its header and its items show on the screen, although
    // its window never does.
    let shown = shown_popup(owner).unwrap();
    let share = drawn(&ui, owner, shown, || menu.close().unwrap());
    assert!(share > 0.25, "the menu drew {share}");

    let tips = view.tips().unwrap();
    tips.show_card(
        &window,
        Rect::new(0.0, 0.0, 16.0, 16.0),
        "VANTA",
        "Not recording",
    )
    .unwrap();
    assert!(tips.card_showing());
    assert!(ui
        .run_until(|| shown_popup(owner).is_some(), Duration::from_secs(2))
        .unwrap());
    run(&ui, 300);
    let shown = shown_popup(owner).unwrap();
    let share = drawn(&ui, owner, shown, || tips.hide_now().unwrap());
    assert!(share > 0.25, "the card drew {share}");
    assert!(!tips.card_showing());
    assert!(!window.visible());
}

/// `04` S1.5's jump lists: a heading over a group is passed by (the keys
/// start on the first item under it) and named as a heading, and an
/// item's picture in pixels draws in its own colours.
#[test]
fn a_menu_s_headings_are_passed_by_and_its_pictures_draw() {
    use vanta_ui::widgets::picture::Pixels;
    use vanta_ui::widgets::Role;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let window = hidden(&ui);
    // Pure red, premultiplied, 32 × 32: nothing else in a menu is.
    let red = Rc::new(Pixels {
        width: 32,
        height: 32,
        bgra: [0, 0, 255, 255].repeat(32 * 32),
    });
    let slot: Rc<RefCell<Option<Menu>>> = Rc::default();
    let build: Build = {
        let (slot, red) = (Rc::clone(&slot), Rc::clone(&red));
        Rc::new(move |b| {
            let items = vec![
                Item::heading("Pinned"),
                Item::action(1, "Report.txt").image(Rc::clone(&red)),
                Item::separator(),
                Item::action(2, "Close window"),
            ];
            let (layer, cx) = (b.layer().clone(), Rc::clone(b.cx()));
            let menu = Menu::new(&cx, &layer, b.tree(), "Jump list", items)?;
            b.floating(menu.clone());
            *slot.borrow_mut() = Some(menu);
            Ok(())
        })
    };
    let view = View::new(
        &ui,
        &window,
        Theme::Dark,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    let owner = window.hwnd().unwrap();
    let menu = slot.borrow().clone().unwrap();
    // The pointer is the laptop's: away from where the menu opens, so it
    // hovers none of its items (the full run failed with it resting over
    // "Close window").
    let _pointer = common::Pointer::away();
    menu.open(&window, Place::At((0.0, 0.0)), true);
    assert!(ui
        .run_until(|| shown_popup(owner).is_some(), Duration::from_secs(2))
        .unwrap());
    run(&ui, 300);
    assert_eq!(menu.current(), Some(1), "the keys start under the heading");
    let snapshot = view.snapshot().unwrap();
    let heading = snapshot
        .elements
        .iter()
        .find(|e| e.access.name == "Pinned")
        .expect("the heading is read");
    assert_eq!(heading.access.role, Role::Heading);

    let shown = shown_popup(owner).unwrap();
    let mut r = RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(shown, &mut r).unwrap() };
    let pixels = screen(r);
    let reds = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[2] > 230 && p[1] < 30 && p[0] < 30)
        .count();
    // A 16-DIP square at the window's scale, less its smoothed edge.
    let side = 16.0 * window.scale() - 2.0;
    assert!(
        reds as f32 >= side * side,
        "the picture drew {reds} red pixels"
    );
    menu.close().unwrap();
}

#[test]
fn a_window_moved_says_where_it_is() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = hidden(&ui);
    let (x, y) = common::offscreen();
    assert_eq!(window.position(), Some((x, y)));
    window.move_to(x + 120, y + 45);
    assert_eq!(window.position(), Some((x + 120, y + 45)));
    // Hidden it stays.
    assert!(!window.visible());
}

#[test]
fn a_flashed_spot_comes_and_goes() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = hidden(&ui);
    window.show(false);
    let count = || window.root().Children().unwrap().Count().unwrap();
    for reduced in [false, true] {
        ui.motion().force_reduced(Some(reduced));
        let before = count();
        micro::flash(
            &ui,
            window.root(),
            Rect::new(0.0, 0.0, 40.0, 20.0),
            4.0,
            Color::rgb(0xFFFFFF),
        )
        .unwrap();
        assert_eq!(count(), before + 1);
        // Still there before its last beat.
        let beats = PULSE_EVERY * FLASH_TIMES as f32;
        run(&ui, ((beats - 0.5) * 1000.0) as u64);
        assert_eq!(count(), before + 1, "reduced: {reduced}");
        // Gone after it.
        let gone = ui
            .run_until(|| count() == before, Duration::from_secs(3))
            .unwrap();
        assert!(gone, "reduced: {reduced}");
    }
}

#[test]
fn a_part_drawn_in_another_theme_changes_with_its_view() {
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::{Context, Widget};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui view test",
            size: (320.0, 120.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Light,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    // The button and the part it was made in, kept for the test.
    type Slot = Rc<RefCell<Option<(Button, Rc<Context>)>>>;
    let slot: Slot = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            // A part of a light view laid on a theme: dark, its accent.
            let part = Context::within(b.cx(), Theme::Dark, Some(Color::rgb(0x1FA6BF)))?;
            let v = Button::new(&part, b.tree(), "Head", Variant::Secondary)?;
            let page = b.page();
            let row = b.tree().add(
                vanta_ui::layout::Kind::Stack(vanta_ui::layout::Stack::row()),
                vanta_ui::layout::Props::default(),
            );
            b.tree().append(page, row);
            b.tree().append(row, v.node());
            b.live(v.clone());
            *slot.borrow_mut() = Some((v, part));
            Ok(())
        })
    };
    let view = View::new(
        &ui,
        &window,
        Theme::Light,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    run(&ui, 100);
    let (value, part) = slot.borrow().clone().unwrap();
    assert!(part.themed && part.theme == Theme::Dark);
    assert_eq!(part.accent, Color::rgb(0x1FA6BF));
    assert_eq!(
        view.cx().unwrap().theme,
        Theme::Light,
        "the view keeps its own"
    );
    let width = || view.with_tree(|t| t.absolute(value.node())).unwrap().w;
    let before = width();
    // Its label grows: the view lays it out again, as for its own widgets.
    value.set_label("A much longer head").unwrap();
    assert!(view.cx().unwrap().waiting(), "asked of the view");
    run(&ui, 100);
    assert!(width() > before + 40.0, "{before} to {}", width());
    assert!(!view.cx().unwrap().waiting());
}

/// A build asked for again while it is under way (a COM call in it runs
/// what was posted to the thread) is not built inside it: it is built once
/// more after it.
#[test]
fn a_build_asked_for_inside_a_build_comes_after_it() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = hidden(&ui);
    let view_slot: Rc<RefCell<Option<View>>> = Rc::default();
    let log: Rc<RefCell<Vec<&str>>> = Rc::default();
    let build: Build = {
        let (view_slot, log) = (Rc::clone(&view_slot), Rc::clone(&log));
        Rc::new(move |_b| {
            log.borrow_mut().push("begin");
            let view = view_slot.borrow().clone();
            // The first build after the view is made asks for another.
            if let Some(view) = view {
                if log.borrow().len() == 1 {
                    view.restyle(Theme::Light, Direction::Ltr, Words::default())?;
                }
            }
            log.borrow_mut().push("end");
            Ok(())
        })
    };
    let view = View::new(
        &ui,
        &window,
        Theme::Dark,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    log.borrow_mut().clear();
    *view_slot.borrow_mut() = Some(view.clone());
    view.restyle(Theme::Dark, Direction::Ltr, Words::default())
        .unwrap();
    assert_eq!(*log.borrow(), ["begin", "end", "begin", "end"]);
    assert_eq!(view.theme(), Theme::Light);
    *view_slot.borrow_mut() = None;
}

/// A control made before the row that holds it (as a page makes a row's
/// button) draws over the row's group when the view is built again and no
/// layout after it changes anything: it goes into its row's visual at the
/// build, not at the next layout that moves something.
#[test]
fn a_control_made_before_its_row_draws_over_its_group() {
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui view test",
            size: (480.0, 160.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    type Slot = Rc<RefCell<Option<(Button, SettingGroup)>>>;
    let slot: Slot = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let button = Button::new(&cx, b.tree(), "Export", Variant::Secondary)?;
            b.live(button.clone());
            let row = SettingRow::new(
                &cx,
                b.tree(),
                None,
                "Packs",
                Some("Saved"),
                Trailing::Control(button.node()),
            )?;
            let group = SettingGroup::new(&cx, b.tree(), "Apps", vec![row])?;
            let page = b.page();
            b.tree().append(page, group.node());
            b.live(group.clone());
            *slot.borrow_mut() = Some((button, group));
            Ok(())
        })
    };
    let view = View::new(
        &ui,
        &window,
        Theme::Dark,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    run(&ui, 200);
    // Built again the same: nothing moves after it.
    view.restyle(Theme::Dark, Direction::Ltr, Words::default())
        .unwrap();
    run(&ui, 400);
    let (button, group) = slot.borrow().clone().unwrap();
    let (r, g) = view
        .with_tree(|t| (t.absolute(button.node()), t.absolute(group.node())))
        .unwrap();
    let scale = window.scale();
    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    let at = |x: f32, y: f32| image.rgb((x * scale) as i32, (y * scale) as i32);
    let card = at(g.x + 6.0, r.y + r.h / 2.0);
    let far = |p: [u8; 3]| {
        p.iter()
            .zip(card)
            .map(|(&a, b)| (i32::from(a) - i32::from(b)).abs())
            .max()
            .unwrap_or(0)
            > 12
    };
    let mut drawn = 0;
    let mut y = r.y + 2.0;
    while y < r.y + r.h - 2.0 {
        let mut x = r.x + 2.0;
        while x < r.x + r.w - 2.0 {
            if far(at(x, y)) {
                drawn += 1;
            }
            x += 1.0;
        }
        y += 1.0;
    }
    assert!(drawn > 40, "under its group: {drawn} of its pixels drawn");
}

/// A shown window off every screen, of `size`.
fn window_of(ui: &Rc<Ui>, size: (f32, f32)) -> Window {
    Window::new(
        ui,
        &WindowOptions {
            title: "vanta-ui view test",
            size,
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap()
}

fn view_of(ui: &Rc<Ui>, window: &Window, build: Build) -> View {
    let words = Words::default();
    View::new(ui, window, Theme::Dark, Direction::Ltr, words, build).unwrap()
}

/// A page keeps its place when it is built again with a sheet over it that
/// scrolls too, and again without it (General's "What's new").
#[test]
fn a_page_stays_where_it_was_when_a_sheet_comes_and_goes() {
    use vanta_ui::layout::{Kind, Leaf, Props, Size};
    use vanta_ui::widgets::dialog::Sheet;
    use vanta_ui::widgets::scroll::ScrollView;
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let with_sheet = Rc::new(std::cell::Cell::new(false));
    let page: Rc<RefCell<Option<ScrollView>>> = Rc::default();
    let build: Build = {
        let (with_sheet, page) = (Rc::clone(&with_sheet), Rc::clone(&page));
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let tall = |b: &mut vanta_ui::view::Builder| {
                b.tree().add(
                    Kind::Leaf(Leaf::Fixed(Size::new(100.0, 2000.0))),
                    Props::default(),
                )
            };
            let content = tall(b);
            let scroll = ScrollView::new(&cx, b.tree(), content, "page")?;
            let at = b.page();
            b.tree().append(at, scroll.node());
            b.live(scroll.clone());
            *page.borrow_mut() = Some(scroll);
            if with_sheet.get() {
                let content = tall(b);
                let inside = ScrollView::new(&cx, b.tree(), content, "sheet")?;
                b.tree().set_props(inside.node(), Props::flex(1.0));
                let layer = b.layer().clone();
                let sheet = Sheet::new(&cx, &layer, b.tree(), inside.node(), "sheet")?;
                b.floating(sheet);
                b.live(inside);
            }
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 100);
    let offset = || page.borrow().as_ref().unwrap().state().offset.1;
    page.borrow()
        .as_ref()
        .unwrap()
        .scroll_to((0.0, 640.0), false);
    run(&ui, 100);
    assert!((offset() - 640.0).abs() < 1.0, "{}", offset());
    for sheet in [true, false] {
        with_sheet.set(sheet);
        view.restyle(Theme::Dark, Direction::Ltr, Words::default())
            .unwrap();
        run(&ui, 100);
        assert!((offset() - 640.0).abs() < 1.0, "{sheet}: {}", offset());
    }
}

/// A row whose words are news is read before the button at its end; any
/// other row with a button is read by the button alone.
#[test]
fn a_row_that_tells_is_read_before_its_control() {
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::frame::{SettingRow, Trailing};
    use vanta_ui::widgets::{Role, Widget};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 160.0));
    let rows: Rc<RefCell<Vec<SettingRow>>> = Rc::default();
    let build: Build = {
        let rows = Rc::clone(&rows);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            rows.borrow_mut().clear();
            for told in [true, false] {
                let button = Button::new(&cx, b.tree(), "Check now", Variant::Secondary)?;
                let end = Trailing::Control(button.node());
                let row = SettingRow::new(&cx, b.tree(), None, "App 1.0", Some("Newest"), end)?;
                let row = if told { row.told() } else { row };
                let page = b.page();
                b.tree().append(page, row.node());
                b.live(row.clone());
                b.live(button);
                rows.borrow_mut().push(row);
            }
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 100);
    let read = |i: usize| {
        let mut out = Vec::new();
        rows.borrow()[i].access(&mut out);
        out.into_iter()
            .map(|a| (a.role, a.name, a.description))
            .collect::<Vec<_>>()
    };
    let words = (Role::Text, "App 1.0".to_owned(), "Newest".to_owned());
    assert_eq!(read(0), [words]);
    assert_eq!(read(1), []);
}

/// A toast is as deep under its words as over them: a progress bar or an
/// action that it does not have takes no room.
#[test]
fn a_toast_leaves_no_room_for_what_it_does_not_have() {
    use vanta_ui::icon::Icon;
    use vanta_ui::tokens::widget::TOAST_PAD;
    use vanta_ui::widgets::toast::{Message, Toaster};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 480.0));
    let slot: Rc<RefCell<Option<Toaster>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let layer = b.layer().clone();
            let toasts = Toaster::new(&cx, &layer, b.tree())?;
            b.live(toasts.clone());
            *slot.borrow_mut() = Some(toasts);
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 100);
    let toasts = slot.borrow().clone().unwrap();
    let tall = |m: Message| {
        let id = toasts.push(m);
        run(&ui, 100);
        let node = toasts.node_of(id).unwrap();
        view.with_tree(|t| t.frame(node).h).unwrap()
    };
    let plain = Message::new(Icon::Check, "Saved", "It is in Videos.");
    let bare = tall(plain.clone());
    let acts = tall(plain.clone().action("Open"));
    let mut runs = plain;
    runs.progress = Some(0.5);
    let runs = tall(runs);
    assert!((acts - bare).abs() < 1.0, "{acts} beside {bare}");
    assert!(bare < 2.0 * TOAST_PAD + 48.0, "{bare}");
    assert!(runs > bare + 12.0, "{runs} beside {bare}");
}

/// Swiped away, a toast let go of the pointer and took that for "the pointer
/// left, its time starts again": its window stayed for good, unseen, over
/// the corner of the screen. The next one stood where the swipe had left it.
#[test]
fn a_toast_swiped_away_is_gone_and_leaves_its_place_as_it_was() {
    use vanta_ui::icon::Icon;
    use vanta_ui::input::Event;
    use vanta_ui::widgets::toast::{Message, Toaster};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let window = window_of(&ui, (480.0, 480.0));
    let slot: Rc<RefCell<Option<Toaster>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let layer = b.layer().clone();
            let toasts = Toaster::new(&cx, &layer, b.tree())?;
            b.live(toasts.clone());
            *slot.borrow_mut() = Some(toasts);
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 100);
    let toasts = slot.borrow().clone().unwrap();
    let gone: Rc<RefCell<Vec<u64>>> = Rc::default();
    toasts.on_dismiss({
        let gone = Rc::clone(&gone);
        move |id| gone.borrow_mut().push(id)
    });
    let message = Message::new(Icon::Check, "Saved", "It is in Videos.");
    let id = toasts.push(message.clone());
    run(&ui, 200);
    let node = toasts.node_of(id).unwrap();
    let hear = |e: Event| toasts.input(&window, &e).unwrap();
    hear(Event::Hover(node, true));
    hear(Event::Drag(node, (200.0, 0.0)));
    hear(Event::DragEnd(node, false));
    hear(Event::Hover(node, false));
    run(&ui, 600);
    assert_eq!(*gone.borrow(), [id], "it is told");
    assert_eq!(toasts.message(id).map(|m| m.title), None);
    // The next one comes in its place, not where the drag had it.
    let next = toasts.push(message);
    run(&ui, 400);
    assert_eq!(toasts.moved(next), Some((0.0, 0.0)));
    ui.motion().force_reduced(None);
}

/// A row turns its switch wherever it is clicked: a greyed one, too.
#[test]
fn a_greyed_switch_is_not_turned_by_its_rows_words() {
    use vanta_ui::input::{By, Event};
    use vanta_ui::widgets::choice::Toggle;
    use vanta_ui::widgets::frame::{SettingRow, Trailing};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 160.0));
    let made: Rc<RefCell<Option<(SettingRow, Toggle)>>> = Rc::default();
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let build: Build = {
        let (made, heard) = (Rc::clone(&made), Rc::clone(&heard));
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let toggle = Toggle::new(&cx, b.tree(), "")?;
            let heard = Rc::clone(&heard);
            toggle.on_change(move |on| heard.borrow_mut().push(on));
            let end = Trailing::Toggle(toggle.clone());
            let row = SettingRow::new(&cx, b.tree(), None, "Record in HDR", None, end)?;
            let page = b.page();
            b.tree().append(page, row.node());
            b.live(row.clone());
            *made.borrow_mut() = Some((row, toggle));
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 100);
    let (row, toggle) = made.borrow().clone().unwrap();
    let click = || {
        let event = Event::Invoke(row.node(), By::Pointer);
        assert!(row.input(&window, &event).unwrap());
    };
    click();
    toggle.set_enabled(false).unwrap();
    click();
    assert_eq!(*heard.borrow(), [true]);
    toggle.set_enabled(true).unwrap();
    click();
    assert_eq!(*heard.borrow(), [true, false]);
}

/// A saved clip's toast: its picture for an icon, and its actions in a row
/// of equal parts under it, each telling which it is.
#[test]
fn a_toast_with_a_picture_and_three_actions() {
    use vanta_ui::icon::Icon;
    use vanta_ui::tokens::widget::{TOAST, TOAST_PAD, TOAST_PICTURE};
    use vanta_ui::widgets::picture::Pixels;
    use vanta_ui::widgets::toast::{Message, Toaster};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 480.0));
    let slot: Rc<RefCell<Option<Toaster>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let layer = b.layer().clone();
            let toasts = Toaster::new(&cx, &layer, b.tree())?;
            b.live(toasts.clone());
            *slot.borrow_mut() = Some(toasts);
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 100);
    let toasts = slot.borrow().clone().unwrap();
    let heard: Rc<RefCell<Vec<(u64, usize)>>> = Rc::default();
    toasts.on_choice({
        let heard = Rc::clone(&heard);
        move |id, k| heard.borrow_mut().push((id, k))
    });
    let picture = Pixels {
        width: 16,
        height: 9,
        bgra: vec![200; 16 * 9 * 4],
    };
    let message = Message::new(Icon::Check, "Clip saved", "48 MB")
        .picture(Some(Rc::new(picture)))
        .action("Open")
        .or("Trim")
        .or("Delete");
    let id = toasts.push(message);
    run(&ui, 100);
    let frame = |n| view.with_tree(|t| t.absolute(n)).unwrap();
    let plate = frame(toasts.node_of(id).unwrap());
    let buttons: Vec<_> = toasts
        .actions_of(id)
        .iter()
        .map(|b| frame(b.node()))
        .collect();
    assert_eq!(buttons.len(), 3);
    for pair in buttons.windows(2) {
        assert!((pair[0].w - pair[1].w).abs() < 1.0, "{buttons:?}");
        assert!(pair[0].y == pair[1].y && pair[0].x + pair[0].w < pair[1].x);
    }
    let across = buttons[2].x + buttons[2].w - buttons[0].x;
    assert!((across - (TOAST - 2.0 * TOAST_PAD)).abs() < 1.0, "{across}");
    let under = plate.y + TOAST_PAD + TOAST_PICTURE.1;
    assert!(buttons[0].y > under, "{buttons:?} under {under}");
    // Two have all of the row to themselves too.
    let two = Message::new(Icon::Check, "Clip saved", "48 MB");
    let two = toasts.push(two.action("Open").or("Delete"));
    run(&ui, 100);
    let pair: Vec<_> = toasts
        .actions_of(two)
        .iter()
        .map(|b| frame(b.node()))
        .collect();
    let across = pair[1].x + pair[1].w - pair[0].x;
    assert!((across - (TOAST - 2.0 * TOAST_PAD)).abs() < 1.0, "{pair:?}");
    toasts.dismiss(two).unwrap();
    toasts.choose(id, 2);
    assert_eq!(*heard.borrow(), [(id, 2)]);
    // The next one in its place has none of them.
    run(&ui, 600);
    let plain = toasts.push(Message::new(Icon::Check, "Saved", "In Videos.").action("Open"));
    run(&ui, 100);
    assert_eq!(toasts.actions_of(plain).len(), 1);
    toasts.act(plain);
    assert_eq!(heard.borrow().last(), Some(&(plain, 0)));
}

/// A toast's time starts when it is on the screen: one put up as the app
/// starts (a restored backup's, with its Undo) outlasts a slow start.
#[test]
fn a_toast_s_time_starts_when_it_is_seen() {
    use vanta_ui::icon::Icon;
    use vanta_ui::widgets::toast::{Message, Toaster};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 480.0));
    let slot: Rc<RefCell<Option<Toaster>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let layer = b.layer().clone();
            let toasts = Toaster::new(&cx, &layer, b.tree())?;
            b.live(toasts.clone());
            *slot.borrow_mut() = Some(toasts);
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 100);
    let toasts = slot.borrow().clone().unwrap();
    let id = toasts.push(Message::new(Icon::Check, "Restored", "It is as it was."));
    // Longer than Windows' five seconds, with nothing drawn.
    std::thread::sleep(Duration::from_millis(5500));
    run(&ui, 700);
    assert_eq!(toasts.showing(), [id], "gone before it was seen");
}

/// A page made while another shows has no size until it is chosen (the
/// settings window's, from its sidebar): its controls then look as they
/// do in a page that showed from the start.
#[test]
fn a_page_made_out_of_sight_looks_the_same_when_it_comes() {
    let _only = common::exclusive();
    let _away = common::Pointer::away();
    for direction in [Direction::Ltr, Direction::Rtl] {
        // The next UI of a thread waits for the last one's queue.
        let looks = [false, true].map(|later| {
            std::thread::spawn(move || controls(direction, later))
                .join()
                .unwrap()
        });
        let [at_once, later] = &looks;
        if let Some(dir) = std::env::var_os("VANTA_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            for (name, image) in [("at-once", at_once), ("later", later)] {
                std::fs::write(dir.join(format!("{name}-{direction:?}.bmp")), image.bmp()).unwrap();
            }
        }
        assert_eq!((later.width, later.height), (at_once.width, at_once.height));
        // Text whose place falls between two pixels goes to either one,
        // with other shades at its edges: a pixel aside is the same look.
        let near = |a: [u8; 3], b: [u8; 3], by| a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) <= by);
        let has = |i: &common::Image, x: i32, y: i32, p: [u8; 3], by| {
            (-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let (x, y) = (x + dx, y + dy);
                    (0..i.width).contains(&x)
                        && (0..i.height).contains(&y)
                        && near(i.rgb(x, y), p, by)
                })
            })
        };
        let mut rows = std::collections::BTreeMap::<i32, u32>::new();
        for y in 0..later.height {
            // A faint line that is not there differs a little, all along.
            let mut faint = 0;
            for x in 0..later.width {
                let (a, b) = (at_once.rgb(x, y), later.rgb(x, y));
                let same = |by| has(later, x, y, a, by) && has(at_once, x, y, b, by);
                faint = if same(8) { 0 } else { faint + 1 };
                if faint > 40 || !same(64) {
                    *rows.entry(y).or_default() += 1;
                }
            }
        }
        // A few of a line's pixels are its edges; a word out of its place
        // is a hundred.
        rows.retain(|_, n| *n > 24);
        assert!(rows.is_empty(), "{direction:?}: by line {rows:?}");
    }
}

/// A picture of a page of controls, joined to its window `later` than it
/// was made, or at once.
fn controls(direction: Direction, later: bool) -> common::Image {
    use vanta_ui::icon::Icon;
    use vanta_ui::layout::{Align, Kind, Props, Stack};
    use vanta_ui::widgets::button::{Button, IconButton, Variant};
    use vanta_ui::widgets::choice::{Checkbox, RadioGroup, Toggle};
    use vanta_ui::widgets::field::TextField;
    use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
    use vanta_ui::widgets::pick::{SectionRail, Segmented, Tabs};
    use vanta_ui::widgets::progress::ProgressBar;
    use vanta_ui::widgets::range::{RangeSlider, Slider, Stepper};
    use vanta_ui::widgets::select::{ComboBox, Select};
    use vanta_ui::widgets::status::{Badge, Banner, Chip, FilterChips, KeyCap, Tone};
    use vanta_ui::widgets::{Range, Widget};
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (560.0, 1100.0));
    let made: Rc<RefCell<Option<(vanta_ui::layout::NodeId, vanta_ui::layout::NodeId)>>> =
        Rc::default();
    let build: Build = {
        let made = Rc::clone(&made);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let layer = b.layer().clone();
            let column = b.tree().add(
                Kind::Stack(Stack::column().gap(8.0).align(Align::Start)),
                Props::default(),
            );
            macro_rules! put {
                ($($w:expr),* $(,)?) => {$({
                    let w = $w;
                    let node = w.node();
                    b.tree().append(column, node);
                    b.live(w);
                })*};
            }
            let range = Range {
                min: 0.0,
                max: 100.0,
                value: 30.0,
                step: 1.0,
            };
            let names = ["One".to_owned(), "Two".to_owned()];
            put!(
                Segmented::new(&cx, b.tree(), "a", &["Automatic", "Light", "Dark"], 1)?,
                Tabs::new(&cx, b.tree(), "b", &["Automatic", "Light", "Dark"], 1)?,
                SectionRail::new(&cx, b.tree(), "c", &["Automatic", "Light"], 1)?,
                Button::new(&cx, b.tree(), "Check now", Variant::Primary)?.icon(Icon::Check),
                IconButton::new(&cx, b.tree(), Icon::X, "Close", Variant::Secondary)?,
                Toggle::new(&cx, b.tree(), "Start with Windows")?.on(true),
                Checkbox::new(&cx, b.tree(), "Every day")?,
                RadioGroup::new(&cx, b.tree(), "d", &["Automatic", "Light"], Some(1))?,
                Slider::new(&cx, b.tree(), "e", range)?,
                RangeSlider::new(&cx, b.tree(), ["f", "g"], range, [20.0, 60.0])?,
                Stepper::new(&cx, b.tree(), "h", range)?,
                TextField::new(&cx, b.tree(), "Name", "Type a name")?,
                Select::new(&cx, &layer, b.tree(), "i", &names, Some(1))?,
                ComboBox::new(&cx, &layer, b.tree(), "Kind", "Choose", &names)?,
                Badge::new(&cx, b.tree(), "Applied", Tone::Ok)?,
                Chip::new(&cx, b.tree(), "Games")?,
                FilterChips::new(&cx, b.tree(), "j", &["Games", "Speed"], &[true, false])?,
                KeyCap::new(&cx, b.tree(), "Ctrl")?,
                Banner::new(
                    &cx,
                    b.tree(),
                    Tone::Warn,
                    "The overlay is off.",
                    Some("Turn on")
                )?,
                ProgressBar::new(&cx, b.tree(), "k", Some(0.4))?.width(b.tree(), 200.0),
            );
            let toggle = Toggle::new(&cx, b.tree(), "")?.on(true);
            let end = Trailing::Toggle(toggle);
            let row = SettingRow::new(
                &cx,
                b.tree(),
                Some(Icon::Bell),
                "Alerts",
                Some("When something is hot."),
                end,
            )?;
            let link = SettingRow::new(&cx, b.tree(), None, "Reset", None, Trailing::Chevron)?;
            put!(SettingGroup::new(&cx, b.tree(), "l", vec![row, link])?);
            let page = b.page();
            if !later {
                b.tree().append(page, column);
            }
            *made.borrow_mut() = Some((page, column));
            Ok(())
        })
    };
    let words = Words::default();
    let view = View::new(&ui, &window, Theme::Dark, direction, words, build).unwrap();
    run(&ui, 300);
    if later {
        let (page, column) = made.borrow().unwrap();
        view.change_tree(|tree| tree.append(page, column)).unwrap();
        run(&ui, 300);
    }
    common::capture(window.hwnd().unwrap(), true).unwrap()
}

/// A title bar made again (its view was built again) shows the window as
/// it is: maximized, its button restores it.
#[test]
fn a_title_bar_made_again_knows_that_the_window_is_maximized() {
    use vanta_ui::widgets::titlebar::{TitleBar, Words as BarWords};
    use vanta_ui::widgets::Widget;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, GWL_STYLE, WS_MAXIMIZE};
    const WORDS: BarWords<'static> = BarWords {
        title: "",
        minimize: "Minimize",
        maximize: "Maximize",
        restore: "Restore",
        close: "Close",
    };
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let slot: Rc<RefCell<Option<TitleBar>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let cx = Rc::clone(b.cx());
            let bar = TitleBar::new(&cx, b.tree(), &WORDS, None)?;
            let page = b.page();
            b.tree().append(page, bar.node());
            b.live(bar.clone());
            *slot.borrow_mut() = Some(bar);
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    let hwnd = window.hwnd().unwrap();
    for maximized in [true, false] {
        // Its style alone says it to Windows: the window stays off every
        // screen.
        // SAFETY: plain calls on this thread's window.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let bit = WS_MAXIMIZE.0 as isize;
            let style = if maximized { style | bit } else { style & !bit };
            SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        }
        assert_eq!(window.maximized(), maximized);
        view.restyle(Theme::Dark, Direction::Ltr, Words::default())
            .unwrap();
        run(&ui, 100);
        let bar = slot.borrow().clone().unwrap();
        assert_eq!(bar.maximized(), maximized);
        assert_eq!(bar.active(), window.active());
    }
}

/// What a test's part made: a column of buttons that scrolls.
struct Long {
    root: vanta_ui::layout::NodeId,
    scroll: vanta_ui::widgets::scroll::ScrollView,
    buttons: Vec<vanta_ui::layout::NodeId>,
    cx: Rc<vanta_ui::widgets::Context>,
}

/// Makes a part of `n` buttons, put in `holder` if there is one.
fn long(
    b: &mut vanta_ui::view::Builder,
    holder: Option<vanta_ui::layout::NodeId>,
    n: usize,
) -> windows::core::Result<Long> {
    use vanta_ui::layout::{Kind, Props, Stack};
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::scroll::ScrollView;
    use vanta_ui::widgets::Widget;
    let cx = Rc::clone(b.cx());
    let column = b
        .tree()
        .add(Kind::Stack(Stack::column().gap(8.0)), Props::default());
    let mut buttons = Vec::new();
    for i in 0..n {
        let button = Button::new(&cx, b.tree(), &format!("Button {i}"), Variant::Secondary)?;
        b.tree().append(column, button.node());
        buttons.push(button.node());
        b.live(button);
    }
    let scroll = ScrollView::new(&cx, b.tree(), column, "part")?;
    b.live(scroll.clone());
    if let Some(holder) = holder {
        b.tree().append(holder, scroll.node());
    }
    Ok(Long {
        root: scroll.node(),
        scroll,
        buttons,
        cx,
    })
}

/// A long part shows what the window has room for at once and draws the
/// rest in its own time; all of it takes input meanwhile, and what the user
/// goes to is drawn when they get there.
#[test]
fn a_long_part_draws_what_is_in_sight_first() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let page: Rc<std::cell::Cell<Option<vanta_ui::layout::NodeId>>> = Rc::default();
    let build: Build = {
        let page = Rc::clone(&page);
        Rc::new(move |b| {
            page.set(Some(b.page()));
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    const N: usize = 300;
    let slot: Rc<RefCell<Option<Long>>> = Rc::default();
    let make = |holder| {
        let slot = Rc::clone(&slot);
        assert!(view
            .part(0, move |b| {
                let made = long(b, holder, N)?;
                let root = made.root;
                *slot.borrow_mut() = Some(made);
                Ok(root)
            })
            .unwrap());
    };
    let drawn = || ui.surfaces().live();
    let none = drawn();
    // Out of the tree nothing of it is drawn, however long it waits.
    make(None);
    run(&ui, 200);
    // (What the buttons share, their plates, is made with them.)
    assert!(drawn() - none < 5, "{} drawn", drawn() - none);
    assert!(!view.unfinished());
    let none = drawn();
    // In it, a screenful at once.
    make(page.get());
    let first = drawn() - none;
    assert!((5..40).contains(&first), "{first} drawn at once");
    assert!(view.unfinished());
    // The last takes input and is read already.
    let last = *slot.borrow().as_ref().unwrap().buttons.last().unwrap();
    assert!(view
        .live()
        .iter()
        .any(|w| w.node() == last && !w.keys_last()));
    let read = view.snapshot().unwrap();
    assert!(read
        .elements
        .iter()
        .any(|e| e.access.name == format!("Button {}", N - 1)));
    // Scrolled to the end, what is there is drawn with it.
    let scroll = slot.borrow().as_ref().unwrap().scroll.clone();
    let before = drawn();
    scroll.scroll_to((0.0, 1.0e6), false);
    let there = || drawn() > before + 4;
    assert!(ui.run_until(there, Duration::from_millis(500)).unwrap());
    // Then the rest, each once.
    assert!(ui
        .run_until(|| !view.unfinished(), Duration::from_secs(20))
        .unwrap());
    let all = drawn() - none;
    assert!(all >= N, "{all} drawn of {N}");
    run(&ui, 100);
    assert_eq!(drawn() - none, all);
    // What the focus goes to, in a part just made (its end in sight, where
    // it was), is drawn then.
    make(page.get());
    let some = drawn();
    let first = slot.borrow().as_ref().unwrap().buttons[0];
    window.focus(Some(first), Some(true));
    assert!(drawn() > some, "{some} drawn, the focused one not");
}

/// A part made again stays scrolled where it was, and so does one that went
/// and comes back; the others are not touched. What a gone part still asked
/// for is dropped, its open list closed.
#[test]
fn a_part_made_again_leaves_the_others_as_they_were() {
    use vanta_ui::widgets::select::Select;
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let slots: Rc<RefCell<[Option<Long>; 2]>> = Rc::default();
    let pages: Rc<RefCell<Vec<vanta_ui::layout::NodeId>>> = Rc::default();
    let build: Build = {
        use vanta_ui::layout::{Kind, Props, Stack};
        let (slots, pages) = (Rc::clone(&slots), Rc::clone(&pages));
        Rc::new(move |b| {
            // Side by side.
            let row = b.tree().add(Kind::Stack(Stack::row()), Props::default());
            let page = b.page();
            b.tree().append(page, row);
            pages.borrow_mut().clear();
            for i in 0..2 {
                let half = b.tree().add(Kind::Overlay, Props::flex(1.0));
                b.tree().append(row, half);
                pages.borrow_mut().push(half);
                let slots = Rc::clone(&slots);
                b.part(i, move |b| {
                    let made = long(b, Some(half), 40)?;
                    let root = made.root;
                    slots.borrow_mut()[i] = Some(made);
                    Ok(root)
                })?;
            }
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 300);
    let offset = |i: usize| slots.borrow()[i].as_ref().unwrap().scroll.state().offset.1;
    for (i, to) in [(0, 200.0), (1, 320.0)] {
        let scroll = slots.borrow()[i].as_ref().unwrap().scroll.clone();
        scroll.scroll_to((0.0, to), false);
    }
    run(&ui, 100);
    let other = slots.borrow()[1].as_ref().unwrap().buttons.clone();
    let select: Rc<RefCell<Option<Select>>> = Rc::default();
    let make = |i: usize| {
        let (slots, select, half) = (Rc::clone(&slots), Rc::clone(&select), pages.borrow()[i]);
        assert!(view
            .part(i, move |b| {
                let made = long(b, Some(half), 40)?;
                let (cx, layer) = (Rc::clone(b.cx()), b.layer().clone());
                let options = ["One".to_owned(), "Two".to_owned()];
                let list = Select::new(&cx, &layer, b.tree(), "Kind", &options, Some(0))?;
                b.tree().append(half, list.node());
                b.live(list.clone());
                *select.borrow_mut() = Some(list);
                let root = made.root;
                slots.borrow_mut()[i] = Some(made);
                Ok(root)
            })
            .unwrap());
    };
    make(0);
    run(&ui, 100);
    assert!((offset(0) - 200.0).abs() < 1.0, "{}", offset(0));
    assert!((offset(1) - 320.0).abs() < 1.0, "{}", offset(1));
    assert_eq!(slots.borrow()[1].as_ref().unwrap().buttons, other);
    assert!(view
        .with_tree(|t| other.iter().all(|&n| t.contains(n)))
        .unwrap());
    // Made again with its list open and a change asked for.
    let list = select.borrow().clone().unwrap();
    list.open(&window, true);
    run(&ui, 300);
    let layer = view.layer().unwrap();
    assert!(list.is_open() && layer.any_open());
    let (gone, nodes) = {
        let slots = slots.borrow();
        let made = slots[0].as_ref().unwrap();
        (Rc::clone(&made.cx), made.buttons.clone())
    };
    let ran = Rc::new(std::cell::Cell::new(false));
    let says = Rc::clone(&ran);
    let first = nodes[0];
    gone.change_tree(move |tree| {
        says.set(true);
        tree.set_props(first, vanta_ui::layout::Props::default());
    });
    make(0);
    assert!(!layer.any_open(), "its list is still open");
    let says = Rc::clone(&ran);
    ran.set(false);
    gone.change_tree(move |_| says.set(true));
    gone.when_laid_out({
        let says = Rc::clone(&ran);
        move || says.set(true)
    });
    run(&ui, 200);
    assert!(!ran.get(), "a gone part's change ran");
    assert!(view
        .with_tree(|t| nodes.iter().all(|&n| !t.contains(n)))
        .unwrap());
    // Gone for a while, back where it was.
    assert!(view.drop_part(0).unwrap());
    run(&ui, 100);
    make(0);
    run(&ui, 100);
    assert!((offset(0) - 200.0).abs() < 1.0, "{}", offset(0));
    // The window built again: both stay.
    view.restyle(Theme::Dark, Direction::Ltr, Words::default())
        .unwrap();
    run(&ui, 300);
    assert!((offset(0) - 200.0).abs() < 1.0, "{}", offset(0));
    assert!((offset(1) - 320.0).abs() < 1.0, "{}", offset(1));
}

/// A change that fails is told to the app, and keeps the ones asked for
/// with it from nothing: a bar's new button once stayed out of sight
/// because of one, and nothing said why.
#[test]
fn a_change_that_fails_is_told_and_the_others_still_run() {
    use vanta_ui::layout::{Kind, Leaf, Props, Size};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (320.0, 200.0));
    let cx = Rc::new(RefCell::new(None));
    let build: Build = {
        let cx = Rc::clone(&cx);
        Rc::new(move |b| {
            *cx.borrow_mut() = Some(Rc::clone(b.cx()));
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 100);
    let told = Rc::new(RefCell::new(Vec::new()));
    ui.on_error({
        let told = Rc::clone(&told);
        Box::new(move |e| told.borrow_mut().push(e.code()))
    });
    let refused = windows::Win32::Foundation::E_INVALIDARG;
    let cx = cx.borrow().clone().unwrap();
    cx.change_scene(move |_, _| Err(refused.into()));
    let made = Rc::new(std::cell::Cell::new(None));
    cx.change_scene({
        let made = Rc::clone(&made);
        move |tree, _| {
            let size = Size::new(40.0, 20.0);
            let node = tree.add(Kind::Leaf(Leaf::Fixed(size)), Props::default());
            let root = tree.root().unwrap();
            tree.append(root, node);
            made.set(Some(node));
            Ok(())
        }
    });
    run(&ui, 200);
    assert_eq!(*told.borrow(), [refused]);
    assert_eq!(ui.errors(), 1);
    let node = made.get().expect("the change after it ran");
    let frame = view.with_tree(|t| t.frame(node)).unwrap();
    assert!(frame.h >= 20.0, "and was laid out: {frame:?}");
}

/// The control that had the focus in a part made again has it after; one
/// named otherwise is known by its place; one outside is left alone.
#[test]
fn a_part_made_again_keeps_the_focus() {
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let page: Rc<std::cell::Cell<Option<vanta_ui::layout::NodeId>>> = Rc::default();
    let outside: Rc<std::cell::Cell<Option<vanta_ui::layout::NodeId>>> = Rc::default();
    let build: Build = {
        let (page, outside) = (Rc::clone(&page), Rc::clone(&outside));
        Rc::new(move |b| {
            page.set(Some(b.page()));
            let cx = Rc::clone(b.cx());
            let other = Button::new(&cx, b.tree(), "Other", Variant::Primary)?;
            let top = b.top();
            b.tree().append(top, other.node());
            outside.set(Some(other.node()));
            b.live(other);
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    let make = |names: [&'static str; 3]| {
        use vanta_ui::layout::{Kind, Props, Stack};
        let made: Rc<RefCell<Vec<vanta_ui::layout::NodeId>>> = Rc::default();
        let (holder, says) = (page.get().unwrap(), Rc::clone(&made));
        assert!(view
            .part(0, move |b| {
                let cx = Rc::clone(b.cx());
                let column = b.tree().add(Kind::Stack(Stack::column()), Props::default());
                for name in names {
                    let button = Button::new(&cx, b.tree(), name, Variant::Secondary)?;
                    b.tree().append(column, button.node());
                    says.borrow_mut().push(button.node());
                    b.live(button);
                }
                b.tree().append(holder, column);
                Ok(column)
            })
            .unwrap());
        run(&ui, 50);
        let made = made.borrow().clone();
        made
    };
    let first = make(["Connect", "Fix", "Fix"]);
    // The window has the keyboard: the ring can show.
    // SAFETY: a message to this thread's window, handled before the call
    // returns.
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_SETFOCUS};
        SendMessageW(window.hwnd().unwrap(), WM_SETFOCUS, None, None);
    }
    window.focus(Some(first[2]), Some(true));
    assert_eq!(window.focused(), Some(first[2]));
    // The second of two alike, though one more is before them now.
    let again = make(["Fix", "Connect", "Fix"]);
    assert_eq!(window.focused(), Some(again[2]));
    assert!(window.focus_shown());
    // Its name changed: its place tells.
    window.focus(Some(again[1]), Some(false));
    let third = make(["Fix", "Disconnect", "Fix"]);
    assert_eq!(window.focused(), Some(third[1]));
    assert!(!window.focus_shown());
    // Not in the part: untouched.
    window.focus(outside.get(), Some(true));
    make(["Fix", "Disconnect", "Fix"]);
    assert_eq!(window.focused(), outside.get());
}

/// The view built again in another theme, with something more in it: the
/// focus is on the control it was on, not on the node of that number.
#[test]
fn a_view_built_again_keeps_the_focus() {
    use vanta_ui::layout::{Kind, NodeId, Props, Stack};
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = window_of(&ui, (480.0, 320.0));
    let more: Rc<std::cell::Cell<bool>> = Rc::default();
    let made: Rc<RefCell<Vec<NodeId>>> = Rc::default();
    let build: Build = {
        let (more, made) = (Rc::clone(&more), Rc::clone(&made));
        Rc::new(move |b| {
            made.borrow_mut().clear();
            let cx = Rc::clone(b.cx());
            let column = b.tree().add(Kind::Stack(Stack::column()), Props::default());
            let page = b.page();
            b.tree().append(page, column);
            let first: &[&str] = if more.get() { &["New", "Newer"] } else { &[] };
            for name in first.iter().chain(&["Connect", "Fix"]) {
                let button = Button::new(&cx, b.tree(), name, Variant::Secondary)?;
                b.tree().append(column, button.node());
                made.borrow_mut().push(button.node());
                b.live(button);
            }
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    let first = made.borrow().clone();
    window.focus(Some(first[1]), Some(true));
    assert_eq!(window.focused(), Some(first[1]));
    more.set(true);
    let words = Words::default();
    view.restyle(Theme::Light, Direction::Ltr, words).unwrap();
    let again = made.borrow().clone();
    assert_eq!(window.focused(), Some(again[3]), "still on Fix");
}

/// A part made after the window goes under what was over it: the window
/// looks as when it was made with it.
#[test]
fn a_part_made_later_goes_under_what_is_over_the_page() {
    use vanta_ui::layout::Props;
    use vanta_ui::widgets::button::{Button, Variant};
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let _away = common::Pointer::away();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let window = window_of(&ui, (480.0, 320.0));
    let page: Rc<std::cell::Cell<Option<vanta_ui::layout::NodeId>>> = Rc::default();
    let build: Build = {
        let page = Rc::clone(&page);
        Rc::new(move |b| {
            let holder = b.page();
            page.set(Some(holder));
            b.part(0, |b| long(b, Some(holder), 12).map(|made| made.root))?;
            let cx = Rc::clone(b.cx());
            let over = Button::new(&cx, b.tree(), "Over the page", Variant::Primary)?;
            b.tree().set_props(over.node(), Props::fixed(220.0, 120.0));
            let top = b.top();
            b.tree().append(top, over.node());
            b.live(over);
            Ok(())
        })
    };
    let view = view_of(&ui, &window, build);
    run(&ui, 400);
    let hwnd = window.hwnd().unwrap();
    let before = common::capture(hwnd, true).unwrap();
    assert!(view.drop_part(0).unwrap());
    run(&ui, 400);
    let without = common::capture(hwnd, true).unwrap();
    let holder = page.get();
    assert!(view
        .part(0, |b| long(b, holder, 12).map(|made| made.root))
        .unwrap());
    run(&ui, 400);
    let after = common::capture(hwnd, true).unwrap();
    let differ = |a: &common::Image, b: &common::Image| {
        (0..a.height)
            .flat_map(|y| (0..a.width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let (a, b) = (a.rgb(x, y), b.rgb(x, y));
                a.iter().zip(b).any(|(&a, b)| a.abs_diff(b) > 8)
            })
            .count()
    };
    if let Some(dir) = std::env::var_os("VANTA_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        for (name, image) in [
            ("before", &before),
            ("without", &without),
            ("after", &after),
        ] {
            std::fs::write(dir.join(format!("part-{name}.bmp")), image.bmp()).unwrap();
        }
    }
    assert!(differ(&before, &without) > 1000);
    assert_eq!(differ(&before, &after), 0);
}

/// The option under the pointer is the lit one, and Enter takes what is
/// lit: it took the one chosen before, which had the keyboard.
#[test]
fn enter_takes_the_option_that_is_lit() {
    use vanta_ui::widgets::select::Select;
    use vanta_ui::widgets::Widget;
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, SendMessageW, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE,
    };
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let window = window_of(&ui, (480.0, 320.0));
    let slot: Rc<RefCell<Option<Select>>> = Rc::default();
    let took = Rc::new(std::cell::Cell::new(None));
    let build: Build = {
        let (slot, took) = (Rc::clone(&slot), Rc::clone(&took));
        Rc::new(move |b| {
            let (cx, layer) = (Rc::clone(b.cx()), b.layer().clone());
            let options = ["One", "Two", "Three", "Four"].map(str::to_owned);
            let list = Select::new(&cx, &layer, b.tree(), "Number", &options, Some(0))?;
            let took = Rc::clone(&took);
            list.on_change(move |i| took.set(Some(i)));
            let page = b.page();
            b.tree().append(page, list.node());
            b.live(list.clone());
            *slot.borrow_mut() = Some(list);
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 200);
    let list = slot.borrow().clone().unwrap();
    list.open(&window, true);
    run(&ui, 400);
    let popup = list.list().popup().window().expect("its window");
    let hwnd = popup.hwnd().unwrap();
    // The keyboard stays with the window the list belongs to.
    let keys = window.hwnd().unwrap();
    let mut r = RECT::default();
    // SAFETY: a query of this thread's window, then messages to its
    // windows, each handled before the call returns.
    unsafe {
        GetClientRect(hwnd, &mut r).unwrap();
        // The third of four rows.
        let at = ((r.bottom * 5 / 8) << 16) | (r.right / 2);
        SendMessageW(hwnd, WM_MOUSEMOVE, None, Some(LPARAM(at as isize)));
        for (msg, l) in [(WM_KEYDOWN, 1), (WM_KEYUP, 1 | (3 << 30))] {
            SendMessageW(keys, msg, Some(WPARAM(0x0D)), Some(LPARAM(l)));
        }
    }
    run(&ui, 400);
    assert_eq!((took.get(), list.chosen()), (Some(2), Some(2)));
    assert!(!list.is_open());
}

/// A closed list draws nothing (each picture takes 130 KB, and a page has a
/// dozen lists, some of every font); open, what is in sight; closed again,
/// nothing.
#[test]
fn a_list_draws_its_options_only_while_it_is_open() {
    use vanta_ui::widgets::select::Select;
    use vanta_ui::widgets::Widget;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let window = window_of(&ui, (480.0, 320.0));
    let slot: Rc<RefCell<Option<Select>>> = Rc::default();
    let build: Build = {
        let slot = Rc::clone(&slot);
        Rc::new(move |b| {
            let (cx, layer) = (Rc::clone(b.cx()), b.layer().clone());
            let options: Vec<String> = (0..300).map(|i| format!("Font {i}")).collect();
            let list = Select::new(&cx, &layer, b.tree(), "Font", &options, Some(150))?;
            let page = b.page();
            b.tree().append(page, list.node());
            b.live(list.clone());
            *slot.borrow_mut() = Some(list);
            Ok(())
        })
    };
    let _view = view_of(&ui, &window, build);
    run(&ui, 200);
    let drawn = || ui.surfaces().live();
    let closed = drawn();
    assert!(closed < 20, "{closed} drawn with the list closed");
    let list = slot.borrow().clone().unwrap();
    for round in 0..2 {
        list.open(&window, false);
        run(&ui, 400);
        let open = drawn() - closed;
        assert!(open < 60, "{round}: {open} drawn");
        list.list().close().unwrap();
        // But for the plates its options share.
        let gone = || drawn() < closed + 5;
        assert!(ui.run_until(gone, Duration::from_secs(2)).unwrap());
        assert!(open > 10, "{round}: {open} drawn");
    }
}
