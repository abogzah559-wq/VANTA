//! The app (F2.1): the tray icon's menu from the keyboard, the command
//! palette finding an option in either language and jumping to it, the
//! settings window hidden when closed and destroyed after the release
//! delay, and the UI released once nothing shows.
//!
//! The settings window opens off every screen without taking the focus;
//! the menu opens in the corner of the nearest screen's work area, as a
//! tray icon's does, and closes again.
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta::home::menu::{Pick, Says, TrayMenu};
use vanta::home::options::Index;
use vanta::home::page::Frame;
use vanta::home::pages;
use vanta::home::settings::{no_options, Content, Making, Place, SettingsWindow, Spot};
use vanta::home::App;
use vanta_core::ledger::{System, Target};

use vanta_ui::layout::{Align, Direction, Kind, NodeId, Props, Stack};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::{Role, Widget};
use vanta_ui::window::{Window, WindowOptions};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_DOWN, VK_LEFT, VK_RETURN, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETFOCUS,
};

struct Keys(Window);

impl Keys {
    fn send(&self, msg: u32, wparam: usize, lparam: isize) {
        let hwnd = self.0.hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
    }

    fn press(&self, vk: u16) {
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        self.send(WM_KEYUP, usize::from(vk), 1 | (1 << 30) | (1 << 31));
    }

    fn ctrl(&self, vk: u16) {
        let mut before = [0u8; 256];
        // SAFETY: the state is this thread's own; both arrays are 256
        // bytes.
        unsafe {
            GetKeyboardState(&mut before).unwrap();
            let mut held = before;
            held[usize::from(VK_CONTROL.0)] = 0x80;
            SetKeyboardState(&held).unwrap();
        }
        self.press(vk);
        // SAFETY: as above.
        unsafe { SetKeyboardState(&before).unwrap() };
    }

    /// The pointer to the middle of `node`; where it is, for a click.
    fn point(&self, view: &vanta_ui::view::View, node: NodeId) -> isize {
        let r = view.with_tree(|t| t.absolute(node)).unwrap();
        let s = self.0.scale();
        let x = ((r.x + r.w / 2.0) * s).round() as i32;
        let y = ((r.y + r.h / 2.0) * s).round() as i32;
        let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
        self.send(WM_MOUSEMOVE, 0, at);
        // The real pointer is elsewhere: Windows posts WM_MOUSELEAVE at once.
        let hwnd = self.0.hwnd().unwrap();
        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        // SAFETY: takes this window's posted WM_MOUSELEAVE off the queue.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE};
            while PeekMessageW(&mut msg, Some(hwnd), 0x02A3, 0x02A3, PM_REMOVE).as_bool() {}
        }
        at
    }

    /// A click in the middle of `node`.
    fn click(&self, view: &vanta_ui::view::View, node: NodeId) {
        let at = self.point(view, node);
        self.send(WM_LBUTTONDOWN, 1, at);
        self.send(WM_LBUTTONUP, 0, at);
    }

    fn type_text(&self, text: &str) {
        for c in text.encode_utf16() {
            self.send(WM_CHAR, usize::from(c), 1);
        }
    }
}

/// Runs the UI until `done`, at most `limit`.
fn until(ui: &Rc<Ui>, limit: Duration, done: impl Fn() -> bool) -> bool {
    ui.run_until(done, limit).unwrap()
}

/// Lets what moves come to rest.
fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
        .unwrap();
}

/// VANTA's programs ask Windows for its newer heap, which gives back what a
/// page of settings used (`build.rs`), and Windows hears it: this test has
/// their manifest too. It was once written in a way Windows passes over.
#[test]
fn the_programs_ask_for_the_newer_heap_and_get_it() {
    for exe in [
        env!("CARGO_BIN_EXE_vanta"),
        env!("CARGO_BIN_EXE_vanta-video"),
    ] {
        let bytes = std::fs::read(exe).unwrap();
        let asked = b">SegmentHeap</heapType>";
        assert!(bytes.windows(asked.len()).any(|w| w == asked), "{exe}");
    }
    // Each kind of heap has its own mark sixteen bytes in.
    // SAFETY: the process's own heap, which is always there and longer.
    let mark = unsafe {
        let heap = windows::Win32::System::Memory::GetProcessHeap().unwrap();
        heap.0.byte_add(16).cast::<u32>().read()
    };
    assert_eq!(mark, 0xDDEE_DDEE);
}

/// A window takes how it follows the screens' scale from the one whose
/// message it is made in, and the icon's is made before the UI. While the
/// program did not say so of itself (`build.rs`), what a click on the icon
/// or a second start opened with the bar there already was stretched on a
/// scaled screen, and a bar made there was out of its place.
#[test]
fn the_icons_window_follows_the_screens_scale() {
    use windows::core::w;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetWindowDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};

    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_secs(5)).unwrap();
    let app = App::running().unwrap();
    let mut icon = None;
    // SAFETY: plain queries.
    let follows = unsafe {
        loop {
            let next = FindWindowExW(None, icon, w!("VANTA.Tray"), w!("VANTA")).unwrap();
            icon = Some(next);
            if GetWindowThreadProcessId(next, None) == GetCurrentThreadId() {
                break AreDpiAwarenessContextsEqual(
                    GetWindowDpiAwarenessContext(next),
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                );
            }
        }
    };
    app.quit();
    app.end();
    assert!(follows.as_bool());
    for exe in [
        env!("CARGO_BIN_EXE_vanta"),
        env!("CARGO_BIN_EXE_vanta-video"),
    ] {
        let bytes = std::fs::read(exe).unwrap();
        let said = b">PerMonitorV2</dpiAwareness>";
        assert!(bytes.windows(said.len()).any(|w| w == said), "{exe}");
    }
}

/// Asking Windows for what another program of it keeps lets nothing of
/// VANTA's in meanwhile: the island's pages were made again while they were
/// being opened, and VANTA ended.
#[test]
fn nothing_else_runs_while_another_process_is_asked() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let asks: [(&str, fn()); 4] = [
        ("do not disturb", || {
            let _ = vanta_shell::quiet::is_on();
        }),
        ("the screens", || {
            let _ = vanta_core::desktop_background::screens();
        }),
        ("the desktop's pictures", || read(Target::Desktop)),
        ("the icons' names", || read(Target::IconNames)),
    ];
    for (what, ask) in asks {
        let ran = Arc::new(AtomicBool::new(false));
        let runs = Arc::clone(&ran);
        ui.after(Duration::ZERO, move || runs.store(true, Ordering::Relaxed))
            .unwrap();
        ask();
        assert!(!ran.load(Ordering::Relaxed), "{what}");
        assert!(until(&ui, Duration::from_secs(5), || ran.load(Ordering::Relaxed)));
    }
}

/// Reads `target` in Windows, whatever it answers.
fn read(target: Target) {
    let _ = vanta_core::ledger::windows::Windows.read(&target);
}

#[test]
fn the_tray_menu_opened_from_the_keyboard_takes_the_keys() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let picks: Rc<RefCell<Vec<Pick>>> = Rc::default();
    let heard = Rc::clone(&picks);
    let menu = TrayMenu::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        || "Not recording".to_owned(),
        move |p| {
            heard.borrow_mut().push(p);
        },
    )
    .unwrap();
    let (x, y) = common::offscreen();
    menu.open(x, y, true).unwrap();
    let m = menu.menu().unwrap();
    assert!(until(&ui, Duration::from_secs(2), || m.is_open()));
    settle(&ui);
    // From the keyboard, its first item is current.
    assert_eq!(m.current(), Some(0));
    // Its header names it and says the status, to assistive technology.
    let snapshot = menu.view().snapshot().unwrap();
    let header = snapshot
        .elements
        .iter()
        .map(|e| &e.access)
        .find(|a| a.role == Role::Text && a.name == "VANTA")
        .expect("the header");
    assert_eq!(header.description, "Not recording");
    let keys = Keys(menu.window().clone());
    keys.press(VK_DOWN.0);
    keys.press(VK_RETURN.0);
    assert!(until(&ui, Duration::from_secs(2), || !picks
        .borrow()
        .is_empty()));
    assert_eq!(*picks.borrow(), vec![Pick::Quit]);
    assert!(until(&ui, Duration::from_secs(2), || !m.is_open()));
}

/// While VANTA works on the microphone, the menu and the card say whether
/// apps hear it through VANTA (`06` M1), as it is when they open.
#[test]
fn the_tray_menu_says_whether_the_microphone_goes_through_vanta() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let picks: Rc<RefCell<Vec<Pick>>> = Rc::default();
    let heard = Rc::clone(&picks);
    let mic: Rc<RefCell<Option<String>>> = Rc::default();
    let now = Rc::clone(&mic);
    let menu = TrayMenu::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        move || Says {
            line: "Not recording".into(),
            microphone: now.borrow().clone(),
            muted: None,
        },
        move |p| heard.borrow_mut().push(p),
    )
    .unwrap();
    let (x, y) = common::offscreen();
    let labels = || {
        menu.open(x, y, true).unwrap();
        assert!(until(&ui, Duration::from_secs(2), || menu.is_open()));
        settle(&ui);
        let m = menu.menu().unwrap();
        (0..m.len())
            .map(|i| m.label(i).to_owned())
            .collect::<Vec<_>>()
    };
    let says = |all: &[String]| all.iter().any(|l| l.starts_with("Microphone"));
    assert!(
        !says(&labels()),
        "nothing of it while VANTA leaves it alone"
    );
    menu.close().unwrap();
    assert!(until(&ui, Duration::from_secs(2), || !menu.is_open()));
    for sign in ["Microphone: through VANTA", "Microphone: raw"] {
        *mic.borrow_mut() = Some(sign.into());
        assert_eq!(labels()[1], sign);
        let keys = Keys(menu.window().clone());
        keys.press(VK_DOWN.0);
        keys.press(VK_RETURN.0);
        assert!(until(&ui, Duration::from_secs(2), || !menu.is_open()));
        assert_eq!(picks.borrow_mut().pop(), Some(Pick::Microphone));
    }
}

/// The microphone is muted from the menu, which stays open: the item says
/// what it does next, and follows a mute from elsewhere (`06` M6).
#[test]
fn the_tray_menu_mutes_the_microphone_and_stays() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let picks: Rc<RefCell<Vec<Pick>>> = Rc::default();
    let heard = Rc::clone(&picks);
    let menu = TrayMenu::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        || Says {
            line: "Not recording".into(),
            microphone: None,
            muted: Some(false),
        },
        move |p| heard.borrow_mut().push(p),
    )
    .unwrap();
    let (x, y) = common::offscreen();
    menu.open(x, y, true).unwrap();
    assert!(until(&ui, Duration::from_secs(2), || menu.is_open()));
    settle(&ui);
    let label = || menu.menu().unwrap().label(1).to_owned();
    assert_eq!(label(), "Mute the microphone");
    let keys = Keys(menu.window().clone());
    keys.press(VK_DOWN.0);
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert!(menu.is_open());
    assert_eq!(label(), "Unmute the microphone");
    assert_eq!(picks.borrow_mut().pop(), Some(Pick::Mute(true)));
    menu.set_muted(false);
    settle(&ui);
    assert_eq!(label(), "Mute the microphone");
    menu.close().unwrap();
    assert!(until(&ui, Duration::from_secs(2), || !menu.is_open()));

    // The card says what matters more: muted, it goes through nothing.
    let mut says = Says {
        line: "Not recording".into(),
        microphone: Some("Microphone: through VANTA".into()),
        muted: Some(false),
    };
    assert_eq!(says.card(), "Not recording\nMicrophone: through VANTA");
    says.muted = Some(true);
    assert_eq!(says.card(), "Not recording\nMicrophone: muted");
}

/// Capture, where the test's options are.
const CAPTURE: usize = 3;

/// Capture's options: 40 rows, row 35 "Instant replay" ("الإعادة
/// الفورية"), the others "Option n" ("خيار n").
fn page(rows: Rc<RefCell<Vec<NodeId>>>) -> Content {
    Rc::new(move |b, frames: &Making, index: &mut Index<Spot>| {
        let cx = Rc::clone(b.cx());
        let Some(frame) = frames.get(CAPTURE) else {
            return Ok(());
        };
        let column = b.tree().add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props::default(),
        );
        b.tree().append(frame.groups(), column);
        let mut made = Vec::new();
        for i in 0..40 {
            let (en, ar) = if i == 35 {
                ("Instant replay".to_owned(), "الإعادة الفورية".to_owned())
            } else {
                (format!("Option {i}"), format!("خيار {i}"))
            };
            let row = Button::new(&cx, b.tree(), &en, Variant::Secondary)?;
            b.tree().append(column, row.node());
            index.add(
                &en,
                &ar,
                ("Capture", "الالتقاط"),
                Spot {
                    page: CAPTURE,
                    row: row.node(),
                    scroll: Some(frame.scroll().clone()),
                    control: None,
                },
            );
            made.push(row.node());
            b.live(row);
        }
        *rows.borrow_mut() = made;
        Ok(())
    })
}

/// Every page, counted across the groups, made if it is not yet.
fn frames(settings: &SettingsWindow) -> Vec<Frame> {
    (0..pages::all().count())
        .map(|i| settings.frame(i).unwrap())
        .collect()
}

/// Whether `node` is in the window's tree.
fn attached(settings: &SettingsWindow, node: NodeId) -> bool {
    settings
        .view()
        .with_tree(|t| t.parent(node).is_some())
        .unwrap_or(false)
}

/// Whether the window says `text` to assistive technology.
fn says(settings: &SettingsWindow, text: &str) -> bool {
    settings
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .any(|e| e.access.name == text)
}

/// Whether an element named `name` in the settings window tells
/// `text` as its description (a row's caption).
fn tells(settings: &SettingsWindow, name: &str, text: &str) -> bool {
    settings
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .any(|e| e.access.name == name && e.access.description == text)
}

#[test]
fn the_palette_finds_an_option_by_either_name_and_jumps_to_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let rows: Rc<RefCell<Vec<NodeId>>> = Rc::default();
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        page(Rc::clone(&rows)),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    settle(&ui);
    // It opens on Overview; Capture, with the options, is not shown.
    let frames = frames(&settings);
    assert_eq!(settings.place().page, 0);
    assert!(attached(&settings, frames[0].node()));
    assert!(!attached(&settings, frames[CAPTURE].node()));
    let palette = settings.palette().unwrap();
    keys.ctrl(u16::from(b'K'));
    assert!(until(&ui, Duration::from_secs(2), || palette.is_open()));
    settle(&ui);
    // Its field takes the keys once it is laid out.
    let field = palette.field().field_node();
    assert!(until(&ui, Duration::from_secs(2), || window.focused()
        == Some(field)));
    // Before anything is typed it says what to type.
    let says = |text: &str| says(&settings, text);
    assert!(says("Type a setting's name, in Arabic or English"));

    // A row comes under a pointer that rests there: the best match stays the
    // one that Enter opens.
    keys.type_text("o");
    settle(&ui);
    assert!(palette.entries().len() > 2);
    keys.press(0x08);
    settle(&ui);
    keys.point(settings.view(), palette.row_node(1).unwrap());
    settle(&ui);
    keys.type_text("o");
    settle(&ui);
    assert_eq!(palette.current(), Some(0));
    keys.press(0x08);
    keys.send(WM_MOUSEMOVE, 0, 0);
    settle(&ui);

    // Its Arabic name, written without the hamza, finds it; it shows by
    // the English one, with its page.
    keys.type_text("الاعاده");
    settle(&ui);
    let found = palette.entries();
    assert_eq!(
        found.first().map(|e| e.title.as_str()),
        Some("Instant replay")
    );
    assert_eq!(found[0].detail, "Capture");
    assert_eq!(palette.current(), Some(0));

    // Nothing matches: nothing to choose.
    keys.type_text("zzzz");
    settle(&ui);
    assert!(palette.entries().is_empty());
    assert!(says("Nothing found"));
    assert_eq!(palette.current(), None);

    // Its English name, in part.
    for _ in 0.."zzzz".len() + "الاعاده".chars().count() {
        keys.press(0x08);
    }
    keys.type_text("instant");
    settle(&ui);
    assert_eq!(palette.entries().len(), 1);
    keys.press(VK_RETURN.0);
    assert!(until(&ui, Duration::from_secs(2), || !palette.is_open()));
    // Its page shows, chosen in the sidebar too; Overview goes.
    assert_eq!(settings.place().page, CAPTURE);
    assert_eq!(settings.sidebar().unwrap().selected(), CAPTURE);
    assert!(until(&ui, Duration::from_secs(2), || !attached(
        &settings,
        frames[0].node()
    )));
    settle(&ui);
    let target = rows.borrow()[35];
    assert!(until(&ui, Duration::from_secs(2), || window.focused()
        == Some(target)));
    // Brought into view: its row inside the window with room for its
    // focus ring.
    let (_, height) = window.size();
    let ring = vanta_ui::tokens::focus::GAP_PX + vanta_ui::tokens::focus::RING_PX;
    let shown = || {
        settings
            .view()
            .with_tree(|t| t.absolute(target))
            .is_some_and(|r| r.y >= ring && r.y + r.h + ring <= height)
    };
    assert!(until(&ui, Duration::from_secs(2), shown));
}

/// A page chosen from the sidebar joins the window after the palette and the
/// dialogs were made: they still open over it.
#[test]
fn the_palette_opens_over_a_page_that_was_left_and_came_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        no_options(),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    wait(&ui, 300);
    let palette = settings.palette().unwrap();
    // The palette's empty half, under what it says to type.
    let middle = || {
        settings.open_palette().unwrap();
        assert!(until(&ui, Duration::from_secs(2), || palette.is_open()));
        wait(&ui, 400);
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        let across = |of: i32, from: i32, to: i32| (of * from / 100)..(of * to / 100);
        let shown: Vec<[u8; 3]> = across(image.height, 42, 68)
            .flat_map(|y| across(image.width, 32, 68).map(move |x| (x, y)))
            .map(|(x, y)| image.rgb(x, y))
            .collect();
        palette.close().unwrap();
        wait(&ui, 300);
        shown
    };
    let before = middle();
    for page in [pages::general(), pages::overview()] {
        settings.choose(page).unwrap();
        wait(&ui, 400);
        let after = middle();
        let other = before
            .iter()
            .zip(&after)
            .filter(|(a, b)| a.iter().zip(*b).any(|(&a, &b)| a.abs_diff(b) > 2))
            .count();
        assert_eq!(other, 0, "page {page}: pixels that are not the palette's");
    }
}

#[test]
fn the_sidebar_shows_the_page_it_chooses_in_either_language() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (language, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(language);
        let tr = vanta::i18n::tr;
        let settings = SettingsWindow::new(
            &ui,
            Theme::Dark,
            direction,
            Some(common::offscreen()),
            Place::default(),
            no_options(),
        )
        .unwrap();
        let window = settings.window().clone();
        window.show(false);
        let keys = Keys(window.clone());
        keys.send(WM_SETFOCUS, 0, 0);
        settle(&ui);
        let frames = frames(&settings);
        let bar = settings.sidebar().unwrap();
        assert_eq!(frames.len(), pages::all().count());
        // Each page is titled by its name in the sidebar, with its line.
        for (frame, page) in frames.iter().zip(pages::all()) {
            assert_eq!(frame.title(), tr(page.title));
            assert_eq!(frame.description(), tr(page.description));
        }
        // The title bar shows no title but is named by it.
        assert!(settings
            .view()
            .snapshot()
            .unwrap()
            .elements
            .iter()
            .any(|e| e.access.role == Role::TitleBar && e.access.name == "VANTA"));
        // Its title is a heading to assistive technology.
        assert!(settings
            .view()
            .snapshot()
            .unwrap()
            .elements
            .iter()
            .any(|e| e.access.role == Role::Heading && e.access.name == tr("Overview")));
        assert!(says(&settings, tr(pages::GROUPS[0].pages[0].description)));

        // The page sits beside the sidebar, under the title bar.
        let (page, side) = settings
            .view()
            .with_tree(|t| (t.absolute(frames[0].node()), t.absolute(bar.node())))
            .unwrap();
        assert!(page.y >= vanta_ui::tokens::title_bar::HEIGHT, "{page:?}");
        if direction == Direction::Ltr {
            assert!(page.x >= side.x + side.w, "{page:?} {side:?}");
        } else {
            assert!(page.x + page.w <= side.x, "{page:?} {side:?}");
        }

        // A click on Overlay: it comes while Overview goes, then Overview
        // is gone.
        let overlay = pages::index_of("Overlay").unwrap();
        keys.click(settings.view(), bar.items()[overlay]);
        assert_eq!(settings.place().page, overlay);
        assert_eq!(bar.selected(), overlay);
        assert!(until(&ui, Duration::from_secs(1), || attached(
            &settings,
            frames[overlay].node()
        )));
        assert!(attached(&settings, frames[0].node()), "still going");
        assert!(until(&ui, Duration::from_secs(2), || !attached(
            &settings,
            frames[0].node()
        )));
        settle(&ui);
        assert!(says(&settings, tr("Overlay")));
        assert!(says(
            &settings,
            tr(pages::all().nth(overlay).unwrap().description)
        ));

        // Back and forth before the first page is gone: the page chosen
        // last stays, the other goes.
        let island = pages::index_of("Island").unwrap();
        keys.click(settings.view(), bar.items()[island]);
        keys.click(settings.view(), bar.items()[overlay]);
        settle(&ui);
        assert!(until(&ui, Duration::from_secs(2), || !attached(
            &settings,
            frames[island].node()
        )));
        assert!(attached(&settings, frames[overlay].node()));
        assert_eq!(settings.place().page, overlay);

        // The diagnostics dot shows General.
        keys.click(settings.view(), bar.status_node());
        let general = pages::general();
        assert_eq!(settings.place().page, general);
        assert_eq!(bar.selected(), general);
        settle(&ui);
        assert!(until(&ui, Duration::from_secs(2), || !attached(
            &settings,
            frames[overlay].node()
        )));
        assert!(says(&settings, tr("General")));
        drop(keys);
        drop(settings);
        settle(&ui);
    }
    vanta::i18n::set_language("en");
}

/// The window as it opens is lower than the sidebar's list: the wheel over
/// the list brings its last page up, whatever page shows and whatever the
/// others made meanwhile.
#[test]
fn the_wheel_over_the_sidebar_scrolls_its_list() {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let _only = common::exclusive();
    let _data = OwnData::new("wheel");
    App::start(vanta::home::content(), Duration::from_secs(30)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = app.settings().unwrap();
    let window = settings.window().clone();
    // The other pages are made while the user rests.
    let all = pages::all().count();
    assert!(until(&ui, Duration::from_secs(60), || settings
        .made()
        .len()
        == all));
    let bar = settings.sidebar().unwrap();
    let last = *bar.items().last().unwrap();
    let of = |n| settings.view().with_tree(|t| t.absolute(n)).unwrap();
    let list = of(bar.node());
    let keys = Keys(window.clone());
    let turned = |notches: i16| {
        let s = window.scale();
        let mut at = POINT {
            x: ((list.x + list.w / 2.0) * s) as i32,
            y: ((list.y + list.h / 2.0) * s) as i32,
        };
        // SAFETY: a point in and out.
        let _ = unsafe { ClientToScreen(window.hwnd().unwrap(), &mut at) };
        let point = ((at.y as u16 as isize) << 16) | (at.x as u16 as isize);
        let turn = usize::from((notches * 120) as u16) << 16;
        keys.send(WM_MOUSEWHEEL, turn, point);
        until(&ui, Duration::from_millis(300), || false);
        of(last).y
    };
    let first = of(last).y;
    assert!(
        first + of(last).h > list.y + list.h,
        "all of it shows: nothing to scroll"
    );
    let down = turned(-10);
    assert!(down + of(last).h < list.y + list.h, "{down} in {list:?}");
    assert_eq!(turned(10), first);
    // With the palette open over the window, what is under it stays.
    keys.ctrl(b'K'.into());
    until(&ui, Duration::from_millis(500), || false);
    assert_eq!(turned(-10), first);
}

#[test]
fn closed_the_settings_window_goes_after_the_delay_and_the_ui_with_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let delay = Duration::from_millis(400);
    App::start(no_options(), delay).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    // Nothing made with the UI keeps it: it goes when the app lets it go.
    let made = Rc::downgrade(&app.ui().expect("made"));
    let settings = app.settings().expect("made");
    assert!(settings.window().visible());
    let hwnd = settings.window().hwnd().unwrap();
    // It opens on Overview; it will open on Alerts.
    assert_eq!(settings.place(), Place::default());
    let alerts = pages::index_of("Alerts").unwrap();
    settings.choose(alerts).unwrap();
    settings.sidebar().unwrap().set_collapsed(true).unwrap();
    drop(settings);
    // Closing hides it.
    // SAFETY: a message to this thread's window.
    unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
    let settings = app.settings().expect("kept");
    assert!(!settings.window().visible());
    drop(settings);
    // Shown again within the delay, it is the same window.
    let began = Instant::now();
    app.turn(delay / 4).unwrap();
    app.open_settings().unwrap();
    assert_eq!(app.settings().unwrap().window().hwnd(), Some(hwnd));
    // SAFETY: as above.
    unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
    let closed = Instant::now();
    while app.ui().is_some() && began.elapsed() < Duration::from_secs(5) {
        app.turn(Duration::from_millis(50)).unwrap();
    }
    assert!(app.settings().is_none(), "destroyed");
    assert!(app.ui().is_none(), "the UI released");
    assert!(
        made.upgrade().is_none(),
        "the UI kept by what was made with it"
    );
    assert!(closed.elapsed() >= delay, "{:?}", closed.elapsed());
    // Made again, it shows the page it showed, the sidebar as it was.
    app.open_settings().unwrap();
    let settings = app.settings().expect("made");
    assert_eq!(
        settings.place(),
        Place {
            page: alerts,
            collapsed: true
        }
    );
    assert_eq!(settings.sidebar().unwrap().selected(), alerts);
    assert!(settings.sidebar().unwrap().collapsed());
    let frames = frames(&settings);
    assert!(frames[alerts].node() != frames[0].node());
    assert!(attached(&settings, frames[alerts].node()));
    assert!(!attached(&settings, frames[0].node()));
    drop(settings);
    app.quit();
    app.end();
}

/// The Aesthetics page's sections (the bar's look, the clock, the weather)
/// keep nothing of the UI once their window is gone: the UI goes when the
/// app lets it go, and a new one can be made (none could, Windows' queue
/// for this thread still held). Its previews of the bar no longer hear the
/// clock and the weather: each opening left eleven behind.
#[test]
fn the_aesthetics_page_keeps_no_ui_once_its_window_is_gone() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let hear = || {
        (
            vanta::home::clock::heard_by(),
            vanta::home::weather::heard_by(),
        )
    };
    let heard = hear();
    let delay = Duration::from_millis(200);
    App::start(vanta::home::aesthetics::content(), delay).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let made = Rc::downgrade(&app.ui().expect("made"));
    let settings = app.settings().expect("made");
    let hwnd = settings.window().hwnd().unwrap();
    settings.choose(pages::aesthetics()).unwrap();
    settle(&app.ui().unwrap());
    drop(settings);
    assert!(hear().1 > heard.1, "the page's previews hear the weather");
    // SAFETY: a message to this thread's window.
    unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
    let began = Instant::now();
    while app.ui().is_some() && began.elapsed() < Duration::from_secs(5) {
        app.turn(Duration::from_millis(50)).unwrap();
    }
    assert!(app.ui().is_none(), "the UI released");
    assert!(
        made.upgrade().is_none(),
        "the UI kept by the page's sections"
    );
    assert_eq!(hear(), heard, "the previews gone still hear");
    app.open_settings().unwrap();
    assert!(app.settings().is_some(), "a new UI and window");
    app.quit();
    app.end();
}

/// VANTA ended with an exception: the health page's places, kept for its
/// score's rows, kept the window's drawing with them, long after the
/// window was gone. No page keeps any of it: the window opens again.
#[test]
fn no_page_keeps_the_ui_once_its_window_is_gone() {
    let _only = common::exclusive();
    let _data = OwnData::new("kept");
    let delay = Duration::from_millis(200);
    App::start(vanta::home::content(), delay).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().expect("made");
    let settings = app.settings().expect("made");
    let hwnd = settings.window().hwnd().unwrap();
    // Each is made while the user does nothing, not shown.
    let all = pages::all().count();
    assert!(
        until(&ui, Duration::from_secs(60), || settings.made().len()
            == all),
        "made: {:?} of {all}",
        settings.made()
    );
    settle(&ui);
    let made = Rc::downgrade(&ui);
    drop((ui, settings));
    // SAFETY: a message to this thread's window.
    unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
    let began = Instant::now();
    while app.ui().is_some() && began.elapsed() < Duration::from_secs(5) {
        app.turn(Duration::from_millis(50)).unwrap();
    }
    assert!(app.ui().is_none(), "the UI released");
    assert!(made.upgrade().is_none(), "a page keeps the UI");
    app.open_settings().unwrap();
    assert!(app.settings().is_some(), "a new UI and window");
    app.quit();
    app.end();
}

/// F3.1: the language changes while the app runs: the same settings window
/// turns to it, words, direction and the text's locale, on the same page
/// with the sidebar as it was; the choice is saved; the tray menu's words
/// follow when it is built again.
#[test]
fn the_language_changes_while_the_app_runs() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let dir = vanta_core::paths::data_dir().expect("a data folder");
    let file = vanta_core::settings::settings_path(&dir);
    let kept = std::fs::read(&file).ok();
    App::start(no_options(), Duration::from_secs(30)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().unwrap();
    let settings = app.settings().unwrap();
    let hwnd = settings.window().hwnd();
    let general = pages::general();
    settings.choose(general).unwrap();
    settings.sidebar().unwrap().set_collapsed(true).unwrap();
    settle(&ui);
    let place = settings.place();
    assert_eq!(settings.view().direction(), Direction::Ltr);
    assert!(says(&settings, "General"));
    let windows = vanta::i18n::first_is_arabic(&vanta::i18n::windows_languages());
    for (choice, rtl) in [("ar", true), ("en", false), ("auto", windows)] {
        app.set_language(choice).unwrap();
        settle(&ui);
        assert_eq!(vanta::i18n::is_arabic(), rtl, "{choice}");
        assert_eq!(settings.window().hwnd(), hwnd, "the same window");
        assert_eq!(
            settings.view().direction(),
            if rtl { Direction::Rtl } else { Direction::Ltr }
        );
        assert!(
            says(&settings, if rtl { "عام" } else { "General" }),
            "{choice}"
        );
        assert!(
            !says(&settings, if rtl { "General" } else { "عام" }),
            "{choice}"
        );
        assert_eq!(settings.place(), place, "{choice}");
        assert_eq!(
            vanta_core::settings::load_settings(&dir).language,
            choice,
            "saved"
        );
    }
    // The tray menu's status line, said again in the language now.
    vanta::i18n::set_language("en");
    let said = Rc::new(RefCell::new(Vec::new()));
    let menu = {
        let said = Rc::clone(&said);
        TrayMenu::new(
            &ui,
            Theme::Dark,
            Direction::Ltr,
            move || {
                let line = vanta::i18n::tr("Not recording").to_owned();
                said.borrow_mut().push(line.clone());
                line
            },
            |_| {},
        )
        .unwrap()
    };
    assert_eq!(
        said.borrow().last().map(String::as_str),
        Some("Not recording")
    );
    vanta::i18n::set_language("ar");
    menu.restyle(Theme::Dark, Direction::Rtl).unwrap();
    assert_eq!(menu.view().direction(), Direction::Rtl);
    assert_eq!(
        said.borrow().last().map(String::as_str),
        Some("لا يجري التسجيل")
    );
    drop(menu);
    vanta::i18n::set_language("en");
    drop(settings);
    app.quit();
    app.end();
    match kept {
        Some(bytes) => std::fs::write(&file, bytes).unwrap(),
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// `02` §11: a contrast theme turned on while the settings window shows
/// gives it the system's colours, the same window on the same page, and
/// turned off gives it its own again.
#[test]
fn a_contrast_theme_colours_what_shows_while_the_app_runs() {
    use vanta_ui::glass::State;
    use vanta_ui::tokens::{self, Color, BG_BASE};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    App::start(no_options(), Duration::from_secs(30)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().unwrap();
    let settings = app.settings().unwrap();
    let hwnd = settings.window().hwnd().unwrap();
    settings.choose(pages::general()).unwrap();
    settle(&ui);
    let place = settings.place();
    let bytes = |c: Color| [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8);
    // The page's margin, below its header.
    let ground = || {
        let shot = common::capture(hwnd, true).unwrap();
        let [b, g, r, _] = shot.at(shot.width - 8, shot.height / 2);
        [r, g, b]
    };
    let own = bytes(BG_BASE.get(settings.view().theme()));
    assert_eq!(ground(), own);
    let glass = ui.glass().unwrap();
    glass.force(&ui, Some(State::HighContrast));
    let system = tokens::system().unwrap();
    assert_ne!(bytes(system.window), own);
    let limit = Duration::from_secs(5);
    assert!(until(&ui, limit, || ground() == bytes(system.window)));
    settle(&ui);
    assert_eq!(settings.window().hwnd(), Some(hwnd), "the same window");
    assert_eq!(settings.place(), place);
    if let Ok(dir) = std::env::var("VANTA_SHOTS") {
        write_window(settings.window(), &dir, "contrast");
    }
    glass.force(&ui, None);
    assert!(until(&ui, limit, || ground() == own));
    drop(settings);
    app.quit();
    app.end();
}

/// F3.3: the UI is made in the saved typography (here 0.1.0's
/// "segoeui"), and it changes while the app runs: the same settings
/// window is set again in the font and digits chosen, and they are saved;
/// its elements move as the text's size changes, and set back, each is
/// where it was, the sidebar scrolled as it was (on General: Overview's
/// readings change). With `VANTA_SHOTS` Overview is also written there,
/// as it is set each time.
#[test]
fn the_typography_changes_while_the_app_runs() {
    use vanta_ui::text::{Digits, UiFont};
    let _only = common::exclusive();
    vanta::i18n::set_language("ar");
    let dir = vanta_core::paths::data_dir().expect("a data folder");
    let file = vanta_core::settings::settings_path(&dir);
    let kept = std::fs::read(&file).ok();
    let mut s = vanta_core::settings::load_settings(&dir);
    s.language = "ar".into();
    s.ui_font = "segoeui".into();
    s.digits = "arabic-indic".into();
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
    App::start(no_options(), Duration::from_secs(30)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = app.settings().unwrap();
    let hwnd = settings.window().hwnd();
    let general = pages::general();
    settings.choose(general).unwrap();
    settle(&ui);
    wait(&ui, 300);
    let text = ui.text().unwrap();
    assert_eq!(
        text.font(),
        UiFont::Installed("Segoe UI".into()),
        "as saved"
    );
    assert_eq!(text.digits(), Digits::ArabicIndic, "as saved");
    app.set_typography("", "latin").unwrap();
    settle(&ui);
    wait(&ui, 300);
    assert_eq!(text.font(), UiFont::Bundled);
    let shots = std::env::var("VANTA_SHOTS").ok();
    // Each element by name, and its frame.
    let look = |name: &str| {
        if let Some(shots) = &shots {
            settings.choose(pages::overview()).unwrap();
            settle(&ui);
            wait(&ui, 600);
            let image = common::capture(hwnd.unwrap(), true).unwrap();
            std::fs::write(format!("{shots}/{name}.bmp"), image.bmp()).unwrap();
            settings.choose(general).unwrap();
            settle(&ui);
            wait(&ui, 300);
        }
        let snapshot = settings.view().snapshot().unwrap();
        let frames: Vec<_> = snapshot
            .elements
            .iter()
            .map(|e| (e.access.name.clone(), e.rect))
            .collect();
        frames
    };
    let before = look("1-bundled-latin");
    for (font, digits, family) in [
        ("Segoe UI", "arabic-indic", Some("Segoe UI")),
        ("thmanyah", "latin", None),
    ] {
        let made = text.layouts_made();
        app.set_typography(font, digits).unwrap();
        settle(&ui);
        wait(&ui, 300);
        assert_eq!(settings.window().hwnd(), hwnd, "the same window");
        let saved = vanta_core::settings::load_settings(&dir);
        assert_eq!(
            (saved.ui_font.as_str(), saved.digits.as_str()),
            (font, digits)
        );
        let want = match family {
            Some(f) => UiFont::Installed(f.into()),
            None => text
                .fonts()
                .thmanyah()
                .map_or(UiFont::Bundled, UiFont::Installed),
        };
        assert_eq!(text.font(), want, "{font}");
        let indic = digits == "arabic-indic";
        assert_eq!(
            text.digits(),
            if indic {
                Digits::ArabicIndic
            } else {
                Digits::Latin
            }
        );
        if want != UiFont::Bundled {
            assert!(text.layouts_made() > made, "{font}: laid out again");
            let name = match &want {
                UiFont::Installed(f) => f.to_lowercase().replace(' ', "-"),
                UiFont::Bundled => unreachable!(),
            };
            assert_ne!(look(&format!("2-{name}-{digits}")), before, "{font}");
        }
    }
    app.set_typography("", "latin").unwrap();
    settle(&ui);
    wait(&ui, 300);
    assert_eq!(text.font(), UiFont::Bundled);
    assert_eq!(look("3-bundled-latin"), before, "as it was");
    vanta::i18n::set_language("en");
    drop(text);
    drop(settings);
    drop(ui);
    app.quit();
    app.end();
    match kept {
        Some(bytes) => std::fs::write(&file, bytes).unwrap(),
        None => {
            let _ = std::fs::remove_file(&file);
        }
    }
}

const LOOKS: [(bool, Theme, &str); 4] = [
    (false, Theme::Dark, "en-dark"),
    (true, Theme::Dark, "ar-dark"),
    (false, Theme::Light, "en-light"),
    (true, Theme::Light, "ar-light"),
];

/// Waits `ms` with the UI running.
fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

/// What the screen shows where `hwnd` is (a popup, with what is behind
/// it), to `<dir>/<name>.bmp`.
fn write_screen(hwnd: HWND, dir: &str, name: &str) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    let image = unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).unwrap();
        let (width, height) = (r.right - r.left, r.bottom - r.top);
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
    };
    std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
}

/// The window, its frame included, to `<dir>/<name>.bmp`.
fn write_window(window: &Window, dir: &str, name: &str) {
    let image = common::capture(window.hwnd().unwrap(), false).unwrap();
    std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
}

/// The shown window that shows a popup of `owner` (not the one over it
/// that takes the pointer).
fn shown_popup(owner: HWND) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetTopWindow, GetWindow, GetWindowLongPtrW, IsWindowVisible, GWL_EXSTYLE, GW_HWNDNEXT,
        GW_OWNER, WS_EX_TRANSPARENT,
    };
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

/// The gate's pictures (02 §12) in each language and theme: the settings
/// window as the app opens it now (`window-<look>`), the tray menu and the
/// hover card over it (`menu-`, `card-`), and on the test page the
/// palette open (`palette-<look>`), finding one option by its Arabic name
/// (`-one`) and several (`-many`), nothing (`-nothing`), and the option
/// jumped to, its pulse at its brightest (`jump-`). Glass follows Windows
/// (its fallback where transparency effects are off). Looks
/// from `VANTA_LOOKS` (`en-dark`, ..., commas), else all.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test home home_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn home_shots() {
    use vanta::i18n::tr;
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let only = std::env::var("VANTA_LOOKS").unwrap_or_default();
    for (arabic, theme, look) in LOOKS {
        if !only.is_empty() && !only.split(',').any(|l| l == look) {
            continue;
        }
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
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
            Place::default(),
            no_options(),
        )
        .unwrap();
        s.window().show(false);
        settle(&ui);
        wait(&ui, 300);
        write_window(s.window(), &dir, &format!("window-{look}"));
        // The page with the longest title, and General, chosen while the
        // window shows; half way through the change too.
        s.choose(pages::index_of("Screen light and colour").unwrap())
            .unwrap();
        settle(&ui);
        wait(&ui, 200);
        write_window(s.window(), &dir, &format!("light-{look}"));
        s.choose(pages::general()).unwrap();
        wait(&ui, 50);
        write_window(s.window(), &dir, &format!("change-{look}"));
        settle(&ui);
        wait(&ui, 200);
        write_window(s.window(), &dir, &format!("general-{look}"));
        s.sidebar().unwrap().set_collapsed(true).unwrap();
        settle(&ui);
        wait(&ui, 200);
        write_window(s.window(), &dir, &format!("collapsed-{look}"));

        // Where a tray icon's menu opens: the notification area, at the
        // bottom of the screen's right side.
        // SAFETY: plain queries.
        let (x, y) = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
            };
            (
                GetSystemMetrics(SM_CXSCREEN) - 150,
                GetSystemMetrics(SM_CYSCREEN) - 24,
            )
        };
        let menu = TrayMenu::new(
            &ui,
            theme,
            direction,
            || tr("Not recording").to_owned(),
            |_| {},
        )
        .unwrap();
        menu.open(x, y, false).unwrap();
        settle(&ui);
        wait(&ui, 300);
        let owner = menu.window().hwnd().unwrap();
        write_screen(
            shown_popup(owner).expect("the menu"),
            &dir,
            &format!("menu-{look}"),
        );
        menu.close().unwrap();
        settle(&ui);
        wait(&ui, 300);
        let icon = windows::Win32::Foundation::RECT {
            left: x - 12,
            top: y - 12,
            right: x + 12,
            bottom: y + 12,
        };
        menu.show_card(icon).unwrap();
        settle(&ui);
        wait(&ui, 300);
        write_screen(
            shown_popup(owner).expect("the card"),
            &dir,
            &format!("card-{look}"),
        );
        menu.hide_card().unwrap();
        settle(&ui);
        drop(menu);
        drop(s);

        let rows: Rc<RefCell<Vec<NodeId>>> = Rc::default();
        let s = SettingsWindow::new(
            &ui,
            theme,
            direction,
            Some(common::offscreen()),
            Place::default(),
            page(Rc::clone(&rows)),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        let keys = Keys(window.clone());
        keys.send(WM_SETFOCUS, 0, 0);
        settle(&ui);
        let palette = s.palette().unwrap();
        keys.ctrl(u16::from(b'K'));
        let field = palette.field().field_node();
        assert!(until(&ui, Duration::from_secs(2), || window.focused()
            == Some(field)));
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("palette-{look}"));
        keys.type_text("الإعادة");
        settle(&ui);
        // Typing moves nothing: the frame comes on the next beat.
        wait(&ui, 300);
        write_window(&window, &dir, &format!("palette-{look}-one"));
        for _ in 0.."الإعادة".chars().count() {
            keys.press(0x08);
        }
        keys.type_text("option 1");
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("palette-{look}-many"));
        keys.type_text("zz");
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("palette-{look}-nothing"));
        for _ in 0.."option 1zz".len() {
            keys.press(0x08);
        }
        keys.type_text("instant");
        settle(&ui);
        keys.press(VK_RETURN.0);
        // Reached once its page has come.
        let target = rows.borrow()[35];
        assert!(until(&ui, Duration::from_secs(3), || window.focused()
            == Some(target)));
        // The pulse is at its brightest half a beat in.
        wait(&ui, (vanta_ui::tokens::micro::PULSE_EVERY * 500.0) as u64);
        write_window(&window, &dir, &format!("jump-{look}"));
        settle(&ui);
        drop(s);
    }
    vanta::i18n::set_language("en");
}

/// The tray icon's menu and card while VANTA works on the microphone: heard
/// through it, muted, raw (`06` M1, M6), over a plain window.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test home tray_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn tray_shots() {
    use vanta::i18n::tr;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    // SAFETY: plain queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (x, y) = (w - 250, h - 100);
    let states = [
        ("through", true, false),
        ("muted", true, true),
        ("raw", false, false),
    ];
    for (arabic, theme, look) in LOOKS {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        for (state, through, muted) in states {
            // Nothing of the screen's own is in the pictures.
            let options = WindowOptions {
                title: "vanta tray backdrop",
                size: (520.0, 470.0),
                position: Some((w - 650, h - 600)),
                quiet: true,
                theme,
                ..WindowOptions::default()
            };
            let first = Window::new(&ui, &options).unwrap();
            settle(&ui);
            let says = move || Says {
                line: tr("Not recording").to_owned(),
                microphone: Some(
                    tr(match through {
                        true => "Microphone: through VANTA",
                        false => "Microphone: raw",
                    })
                    .to_owned(),
                ),
                muted: Some(muted),
            };
            let menu = TrayMenu::new(&ui, theme, direction, says, |_| {}).unwrap();
            menu.open(x, y, false).unwrap();
            settle(&ui);
            wait(&ui, 300);
            let owner = menu.window().hwnd().unwrap();
            let popup = shown_popup(owner).expect("the menu");
            write_screen(popup, &dir, &format!("menu-{state}-{look}"));
            menu.close().unwrap();
            settle(&ui);
            let second = Window::new(&ui, &options).unwrap();
            wait(&ui, 300);
            let icon = RECT {
                left: x - 12,
                top: y - 12,
                right: x + 12,
                bottom: y + 12,
            };
            menu.show_card(icon).unwrap();
            settle(&ui);
            wait(&ui, 300);
            let popup = shown_popup(owner).expect("the card");
            write_screen(popup, &dir, &format!("card-{state}-{look}"));
            menu.hide_card().unwrap();
            settle(&ui);
            drop((first, second));
        }
    }
    vanta::i18n::set_language("en");
}

/// F3.1's pictures: the same settings window, in each of Windows' colours,
/// in English, turned to Arabic while it shows (as the app turns it, by
/// building its view again), and back: `switch-<theme>-<n>-<language>`.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test home language_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn language_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        vanta::i18n::set_language("en");
        let s = SettingsWindow::new(
            &ui,
            theme,
            Direction::Ltr,
            Some(common::offscreen()),
            Place::default(),
            no_options(),
        )
        .unwrap();
        s.window().show(false);
        settle(&ui);
        wait(&ui, 300);
        let hwnd = s.window().hwnd();
        write_window(s.window(), &dir, &format!("switch-{name}-1-en"));
        for (n, code, direction) in [(2, "ar", Direction::Rtl), (3, "en", Direction::Ltr)] {
            vanta::i18n::set_language(code);
            s.restyle(theme, direction).unwrap();
            settle(&ui);
            wait(&ui, 300);
            assert_eq!(s.window().hwnd(), hwnd);
            write_window(s.window(), &dir, &format!("switch-{name}-{n}-{code}"));
        }
        drop(s);
        settle(&ui);
    }
    vanta::i18n::set_language("en");
}

/// F3.2's reading pass: every page of the settings window in English and
/// Arabic (dark), `page-<n>-<en|ar>`, the Overview also turned down
/// (`-2`, `-3`). The menu, its card and the palette are `home_shots`'.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test home reading_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn reading_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (arabic, lang) in [(false, "en"), (true, "ar")] {
        vanta::i18n::set_language(lang);
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = SettingsWindow::new(
            &ui,
            Theme::Dark,
            direction,
            Some(common::offscreen()),
            Place::default(),
            no_options(),
        )
        .unwrap();
        s.window().show(false);
        settle(&ui);
        wait(&ui, 600);
        for n in 0..pages::all().count() {
            s.choose(n).unwrap();
            settle(&ui);
            wait(&ui, 300);
            write_window(s.window(), &dir, &format!("page-{n:02}-{lang}"));
            if n == pages::overview() {
                let keys = Keys(s.window().clone());
                let (w, h) = s.window().size();
                for turn in 2..=3 {
                    let scale = s.window().scale();
                    let mut p = windows::Win32::Foundation::POINT {
                        x: (w * 0.6 * scale) as i32,
                        y: (h * 0.7 * scale) as i32,
                    };
                    // SAFETY: a point of this thread's window to the screen's.
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(
                            s.window().hwnd().unwrap(),
                            &mut p,
                        );
                    }
                    keys.send(
                        windows::Win32::UI::WindowsAndMessaging::WM_MOUSEWHEEL,
                        ((-360i16) as u16 as usize) << 16,
                        ((p.y as u16 as isize) << 16) | (p.x as u16 as isize),
                    );
                    settle(&ui);
                    wait(&ui, 300);
                    write_window(s.window(), &dir, &format!("page-{n:02}-{lang}-{turn}"));
                }
            }
        }
        drop(s);
        settle(&ui);
    }
    vanta::i18n::set_language("en");
}

/// The visible windows of process `pid` that show a popup (they let the
/// pointer through).
fn popups_of(pid: u32) -> Vec<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
        GWL_EXSTYLE, GW_HWNDNEXT, WS_EX_TRANSPARENT,
    };
    let mut out = Vec::new();
    // SAFETY: plain queries.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            let mut owner = 0;
            GetWindowThreadProcessId(w, Some(&mut owner));
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            if owner == pid && IsWindowVisible(w).as_bool() && ex & WS_EX_TRANSPARENT.0 != 0 {
                out.push(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    out
}

/// What the screen shows over `hwnd`'s rect, and the rect.
fn screen_at(hwnd: HWND) -> (windows::Win32::Foundation::RECT, Vec<u8>) {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = windows::Win32::Foundation::RECT::default();
    // SAFETY: a plain query.
    unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
    (r, screen(r))
}

/// What the screen shows over `r` (physical pixels), BGRA.
fn screen(r: windows::Win32::Foundation::RECT) -> Vec<u8> {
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

/// Escape to each of process `pid`'s UI windows: its menu closes.
fn escape(pid: u32) {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetWindowThreadProcessId, PostMessageW,
    };
    // SAFETY: plain queries, and messages to another process's windows.
    unsafe {
        let mut h = None;
        while let Ok(w) = FindWindowExW(None, h, w!("vanta-ui.window"), None) {
            let mut owner = 0;
            GetWindowThreadProcessId(w, Some(&mut owner));
            if owner == pid {
                let _ = PostMessageW(Some(w), WM_KEYDOWN, WPARAM(0x1B), LPARAM(1));
                let _ = PostMessageW(Some(w), WM_KEYUP, WPARAM(0x1B), LPARAM(1 | (3 << 30)));
            }
            h = Some(w);
        }
    }
}

/// The share of pixels that differ.
fn differ(a: &[u8], b: &[u8]) -> f32 {
    let n = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x[..3] != y[..3])
        .count();
    n as f32 / (a.len() / 4) as f32
}

/// The app itself, in a process of its own as it runs: its tray menu and
/// its hover card show on the screen, although the tray icon's window
/// they belong to never does (a menu of it once came up empty there
/// while F2.1 was built). The app keeps its data in the tests' folder; it adds
/// its icon for the few seconds it runs and quits.
#[test]
fn the_apps_menu_and_card_show_on_the_screen() {
    use std::process::Command;
    use windows::core::w;
    use windows::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_APP, WM_CONTEXTMENU,
    };
    let _only = common::exclusive();
    // SAFETY: this thread's own awareness, for physical pixels.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let data = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("home-data");
    std::fs::create_dir_all(&data).unwrap();
    let mut app = Command::new(env!("CARGO_BIN_EXE_vanta"))
        .arg("--background")
        .env("VANTA_DATA_DIR", &data)
        .spawn()
        .unwrap();
    let pid = app.id();
    let tray = (0..100)
        .find_map(|_| {
            // SAFETY: plain queries.
            let found = unsafe {
                FindWindowW(w!("VANTA.Tray"), w!("VANTA"))
                    .ok()
                    .filter(|&h| {
                        let mut owner = 0;
                        GetWindowThreadProcessId(h, Some(&mut owner));
                        owner == pid
                    })
            };
            if found.is_none() {
                std::thread::sleep(Duration::from_millis(50));
            }
            found
        })
        .expect("the app's tray window");
    let post = |event: u32, x: i32, y: i32| {
        let at = ((x & 0xFFFF) | ((y & 0xFFFF) << 16)) as usize;
        // SAFETY: a message to the app's window, as the notification area
        // sends it (version 4: the event and the icon, the point).
        unsafe {
            PostMessageW(
                Some(tray),
                WM_APP + 1,
                WPARAM(at),
                LPARAM((event | (1 << 16)) as isize),
            )
            .unwrap()
        };
    };
    let shown = || {
        (0..60).find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            popups_of(pid).first().copied()
        })
    };
    let gone = |r| {
        for _ in 0..60 {
            if popups_of(pid).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(400));
        screen(r)
    };

    // The menu, from the keyboard, in the middle of the main screen.
    post(WM_CONTEXTMENU, 900, 500);
    let menu = shown().expect("the menu's window");
    std::thread::sleep(Duration::from_millis(500));
    let (r, open) = screen_at(menu);
    escape(pid);
    let share = differ(&open, &gone(r));
    assert!(share > 0.25, "the menu drew {share}");

    // The card, by a point in the middle of the main screen (it asks
    // Windows where the icon is, and Windows says where the icon is).
    post(0x406, 900, 500); // NIN_POPUPOPEN
    if let Some(card) = shown() {
        std::thread::sleep(Duration::from_millis(500));
        let (r, open) = screen_at(card);
        post(0x407, 900, 500); // NIN_POPUPCLOSE
        let share = differ(&open, &gone(r));
        assert!(share > 0.25, "the card drew {share}");
    }

    // SAFETY: as above.
    unsafe { PostMessageW(Some(tray), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    let quit = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(50));
        app.try_wait().unwrap()
    });
    if quit.is_none() {
        let _ = app.kill();
    }
    let quit = quit.expect("the app did not quit");
    assert!(quit.success(), "it ended with {quit}");
}

/// VANTA was quit with its window open, and ended with an exception in
/// Windows' thread pool: what the first thread still kept of the window
/// went only after Windows had ended every other thread, the software
/// renderer's among them.
#[test]
fn the_app_ends_well_with_its_window_open() {
    use std::process::Command;
    use windows::core::{w, BOOL};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
        PostMessageW,
    };

    /// The process, and whether a window of it as large as VANTA's shows.
    unsafe extern "system" fn large(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the caller's pair, alive for the call; plain
        // queries.
        unsafe {
            let found = &mut *(found.0 as *mut (u32, bool));
            let (mut owner, mut r) = (0, Default::default());
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            found.1 |= owner == found.0
                && IsWindowVisible(hwnd).as_bool()
                && GetWindowRect(hwnd, &mut r).is_ok()
                && r.right - r.left > 600;
        }
        BOOL(1)
    }

    let _only = common::exclusive();
    // The tour of a first start, and the settings of one that has been
    // there before.
    for before in [None, Some("{}")] {
        let data = OwnData::new("ends");
        if let Some(settings) = before {
            std::fs::write(data.0.join("vanta-settings.json"), settings).unwrap();
        }
        let mut app = Command::new(env!("CARGO_BIN_EXE_vanta")).spawn().unwrap();
        let pid = app.id();
        let wait = |mut done: Box<dyn FnMut() -> bool>| {
            (0..200).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                done()
            })
        };
        let shows = wait(Box::new(move || {
            let mut found = (pid, false);
            // SAFETY: the pair outlives the call, which ends before it returns.
            let _ = unsafe { EnumWindows(Some(large), LPARAM(&raw mut found as isize)) };
            found.1
        }));
        // The settings window makes its other pages meanwhile.
        std::thread::sleep(Duration::from_secs(3));
        let mut tray = None;
        // SAFETY: plain queries, and a message to the app's own window.
        unsafe {
            while let Ok(next) = FindWindowExW(None, tray, w!("VANTA.Tray"), w!("VANTA")) {
                let mut owner = 0;
                GetWindowThreadProcessId(next, Some(&mut owner));
                if owner == pid {
                    let _ = PostMessageW(Some(next), WM_CLOSE, WPARAM(0), LPARAM(0));
                    break;
                }
                tray = Some(next);
            }
        }
        let mut ended = None;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(50));
            ended = app.try_wait().unwrap();
            if ended.is_some() {
                break;
            }
        }
        if ended.is_none() {
            let _ = app.kill();
            let _ = app.wait();
        }
        assert!(shows, "its window did not show");
        let ended = ended.expect("the app did not quit");
        assert!(ended.success(), "{before:?}: it ended with {ended}");
    }
}

/// F2.4: in a development build a page with nothing in it yet says so,
/// and its button opens the Overview; a page with content does not.
#[test]
fn an_unfinished_page_says_so_and_leads_to_the_overview() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        no_options(),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    settle(&ui);
    // The Overview has its page.
    let unfinished = "This page is under construction.";
    assert!(!says(&settings, unfinished));
    settings.choose(pages::general()).unwrap();
    settle(&ui);
    assert!(says(&settings, unfinished));
    let button = settings
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .find(|e| e.access.name == "Open Overview" && e.access.role == Role::Button)
        .map(|e| e.access.node)
        .expect("the empty state's button");
    keys.click(settings.view(), button);
    settle(&ui);
    assert_eq!(settings.place().page, pages::overview());
    assert!(!says(&settings, unfinished));
    // From the keyboard: the focus goes to the Overview's item in the
    // sidebar, not nowhere with the button.
    settings.choose(pages::general()).unwrap();
    settle(&ui);
    let button = settings
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .find(|e| e.access.name == "Open Overview" && e.access.role == Role::Button)
        .map(|e| e.access.node)
        .expect("the empty state's button");
    window.focus(Some(button), Some(true));
    keys.press(VK_RETURN.0);
    settle(&ui);
    assert_eq!(settings.place().page, pages::overview());
    let item = settings.sidebar().unwrap().items()[pages::overview()];
    assert_eq!(window.focused(), Some(item));
}

/// The button of the settings window named `name`.
fn button_named(settings: &SettingsWindow, name: &str) -> Option<NodeId> {
    settings
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .find(|e| e.access.name == name && e.access.role == Role::Button)
        .map(|e| e.access.node)
}

#[test]
fn general_offers_the_report_and_the_palette_finds_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::general::content(),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    settle(&ui);
    settings.choose(pages::general()).unwrap();
    settle(&ui);
    // General has its Diagnostics now, not the unfinished page's state.
    // The button says what the row does, as a switch at a row's end does.
    assert!(tells(
        &settings,
        "Export…",
        "Saves the logs and settings in one file, without your name or folders."
    ));
    assert!(says(&settings, "Diagnostics"));
    assert!(!says(&settings, "This page is under construction."));
    assert!(button_named(&settings, "Export…").is_some());

    // Found by its Arabic name, from another page.
    settings.choose(pages::overview()).unwrap();
    settle(&ui);
    let palette = settings.palette().unwrap();
    keys.ctrl(u16::from(b'K'));
    let field = palette.field().field_node();
    assert!(until(&ui, Duration::from_secs(2), || window.focused()
        == Some(field)));
    keys.type_text("تقرير");
    settle(&ui);
    let found = palette.entries();
    assert_eq!(
        found.first().map(|e| e.title.as_str()),
        Some("Export a report")
    );
    assert_eq!(found[0].detail, "General");
    keys.press(VK_RETURN.0);
    assert!(until(&ui, Duration::from_secs(2), || !palette.is_open()));
    assert_eq!(settings.place().page, pages::general());
    // The row's button takes the focus, as a row's control does.
    assert!(until(&ui, Duration::from_secs(2), || button_named(
        &settings,
        "Export…"
    )
    .is_some_and(|export| window.focused() == Some(export))));
}

/// A data folder of the test's own, `VANTA_DATA_DIR` while it lives;
/// removed with what is in it when dropped.
struct OwnData(std::path::PathBuf, Option<std::ffi::OsString>);

impl OwnData {
    fn new(what: &str) -> OwnData {
        let dir = std::env::temp_dir().join(format!("vanta-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        OwnData(dir, before)
    }
}

impl Drop for OwnData {
    fn drop(&mut self) {
        match self.1.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A key of the test's own under the user's, removed whole when dropped.
struct OwnKey(String);

impl Drop for OwnKey {
    fn drop(&mut self) {
        let user = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let _ = user.delete_subkey_all(&self.0);
    }
}

/// Sets the slider named `name` in the window `hwnd` to `value` as a
/// client of UI Automation does, from a thread of its own while this one
/// answers.
fn set_slider(ui: &Rc<Ui>, hwnd: HWND, name: &str, value: f64) {
    use windows::core::Result;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationRangeValuePattern,
        IUIAutomationTreeWalker, UIA_RangeValuePatternId, UIA_SliderControlTypeId,
    };
    /// SAFETY: calls on live elements, on a thread in COM.
    unsafe fn find(
        walker: &IUIAutomationTreeWalker,
        e: &IUIAutomationElement,
        name: &str,
    ) -> Option<IUIAutomationElement> {
        if e.CurrentName().ok()? == name && e.CurrentControlType().ok()? == UIA_SliderControlTypeId
        {
            return Some(e.clone());
        }
        let mut child = walker.GetFirstChildElement(e).ok();
        while let Some(c) = child {
            if let Some(found) = find(walker, &c, name) {
                return Some(found);
            }
            child = walker.GetNextSiblingElement(&c).ok();
        }
        None
    }
    let raw = hwnd.0 as isize;
    let wanted = name.to_owned();
    let client = std::thread::spawn(move || -> Result<bool> {
        // SAFETY: COM on this thread, from start to end; the window handle
        // is the live window the test thread answers for.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let set = (|| {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let walker = uia.RawViewWalker()?;
                let root = uia.ElementFromHandle(HWND(raw as *mut _))?;
                let Some(slider) = find(&walker, &root, &wanted) else {
                    return Ok(false);
                };
                let range: IUIAutomationRangeValuePattern =
                    slider.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
                range.SetValue(value)?;
                Ok(true)
            })();
            CoUninitialize();
            set
        }
    });
    ui.run_until(|| client.is_finished(), Duration::from_secs(60))
        .unwrap();
    assert!(client.is_finished(), "UI Automation did not finish");
    assert!(client.join().unwrap().unwrap(), "no slider {name:?}");
}

/// F4.4: General lists what the ledger holds, a row a change with its
/// Undo: the first six, then "Show all". An Undo puts its value back and
/// the focus on the Undo now in its place; the palette finds "Reset
/// everything", which, set to its end as assistive technology sets it,
/// puts back all the rest. (Values of a key of the test's own, in a data
/// folder of its own.)
#[test]
fn general_lists_what_vanta_changed_and_puts_it_back() {
    use vanta_core::ledger::windows::Windows;
    use vanta_core::ledger::{Change, Hive, Ledger, System, Target, Value};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let data = OwnData::new("changed");
    let key = OwnKey(format!(
        r"Software\VANTA-ledger-test-changed-{}",
        std::process::id()
    ));
    let target = |i: usize| Target::Registry {
        hive: Hive::User,
        key: key.0.clone(),
        name: format!("v{i}"),
    };
    let looks = [
        ("align", "Taskbar alignment"),
        ("combine", "Taskbar buttons"),
        ("search", "Search on the taskbar"),
        ("taskView", "Task view button"),
        ("autoHide", "Hide the taskbar by itself"),
        ("smallIcons", "Small taskbar icons"),
        ("arrows", "Shortcut arrows"),
        ("seconds", "Seconds on the clock"),
    ];
    let mut ledger = Ledger::open(&data.0, &Windows).unwrap();
    for (i, (field, _)) in looks.iter().enumerate() {
        let change = Change {
            target: target(i),
            value: Value::dword(i as u32 + 1),
        };
        ledger
            .apply(&mut Windows, &format!("look:{field}"), vec![change])
            .unwrap();
    }
    drop(ledger);

    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::general::content(),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    settle(&ui);
    settings.choose(pages::general()).unwrap();
    // Each Undo says which change it takes back.
    let undo = |title: &str| -> Option<NodeId> {
        settings
            .view()
            .snapshot()
            .unwrap()
            .elements
            .iter()
            .find(|e| {
                e.access.name == "Undo"
                    && e.access.role == Role::Button
                    && e.access.description == title
            })
            .map(|e| e.access.node)
    };
    let long = Duration::from_secs(10);
    assert!(until(&ui, long, || undo(looks[0].1).is_some()), "read");
    for (_, title) in &looks[..6] {
        assert!(undo(title).is_some(), "{title}");
    }
    assert!(undo(looks[6].1).is_none());
    assert!(tells(&settings, "Show all", "2 more changes"));

    // "Show all": the rest, the focus on the first of them.
    let show = button_named(&settings, "Show all").unwrap();
    window.focus(Some(show), None);
    keys.press(VK_RETURN.0);
    assert!(until(&ui, long, || undo(looks[7].1).is_some()));
    assert!(button_named(&settings, "Show all").is_none());
    assert!(until(&ui, long, || window.focused().is_some()
        && window.focused() == undo(looks[6].1)));

    // An Undo: its value back, the others as they were.
    let first = undo(looks[0].1).unwrap();
    window.focus(Some(first), None);
    keys.press(VK_RETURN.0);
    assert!(until(&ui, long, || undo(looks[0].1).is_none()), "undone");
    assert_eq!(Windows.read(&target(0)).unwrap(), Value::Missing);
    assert_eq!(Windows.read(&target(1)).unwrap(), Value::dword(2));
    assert!(until(&ui, long, || window.focused().is_some()
        && window.focused() == undo(looks[1].1)));

    // Found from the palette, then set to its end.
    let palette = settings.palette().unwrap();
    keys.ctrl(u16::from(b'K'));
    let field = palette.field().field_node();
    assert!(until(&ui, Duration::from_secs(2), || window.focused()
        == Some(field)));
    keys.type_text("reset");
    settle(&ui);
    let found = palette.entries();
    assert_eq!(
        found.first().map(|e| e.title.as_str()),
        Some("Reset everything")
    );
    keys.press(VK_RETURN.0);
    assert!(until(&ui, Duration::from_secs(2), || !palette.is_open()));
    let slider = || {
        settings
            .view()
            .snapshot()
            .unwrap()
            .elements
            .iter()
            .find(|e| e.access.name == "Reset everything" && e.access.role == Role::Slider)
            .map(|e| (e.access.node, e.access.description.clone()))
    };
    let (node, description) = slider().unwrap();
    assert_eq!(description, "Puts back every change above.");
    assert!(until(&ui, Duration::from_secs(2), || window.focused()
        == Some(node)));
    set_slider(&ui, window.hwnd().unwrap(), "Reset everything", 100.0);
    assert!(until(&ui, long, || says(
        &settings,
        "Nothing: Windows is as VANTA found it"
    )));
    for i in 0..looks.len() {
        assert_eq!(Windows.read(&target(i)).unwrap(), Value::Missing, "v{i}");
    }
    assert!(Ledger::open(&data.0, &Windows)
        .unwrap()
        .entries()
        .is_empty());
    assert!(slider().is_none(), "nothing left to reset");
    assert!(undo(looks[1].1).is_none());

    // Something changed on another page since: the list has it, though it
    // was read already.
    let change = Change {
        target: target(0),
        value: Value::dword(1),
    };
    Ledger::open(&data.0, &Windows)
        .unwrap()
        .apply(&mut Windows, "look:align", vec![change])
        .unwrap();
    vanta::home::changed::elsewhere();
    assert!(until(&ui, long, || undo(looks[0].1).is_some()), "listed");

    // Something wrote there and said nothing (TRIM turned on by a drive's
    // repair was not in the list, nor its Undo): seen when the page is
    // shown again.
    let change = Change {
        target: target(1),
        value: Value::dword(1),
    };
    Ledger::open(&data.0, &Windows)
        .unwrap()
        .apply(&mut Windows, "look:combine", vec![change])
        .unwrap();
    settings.choose(0).unwrap();
    settle(&ui);
    settings.choose(pages::general()).unwrap();
    assert!(until(&ui, long, || undo(looks[1].1).is_some()), "seen");
    drop(settings);
    settle(&ui);
}

/// F4.4's pictures, from a ledger of ten changes of the test's own (a key
/// of its own; a file in its own data folder, held open so that it cannot
/// be removed): the
/// list (`list-<look>`), all of it (`all-<look>`), an undo that failed
/// (`failed-<look>`), the palette's jump to "Reset everything"
/// (`reset-<look>`), its thumb dragged part of the way (`drag-<look>`), at
/// the window's smallest (`narrow-<look>`), after the reset with the one
/// change it could not put back (`left-<look>`), empty (`empty-<look>`),
/// and a ledger that cannot be read in a window opened again
/// (`unread-<look>`). `VANTA_SHOTS=<folder> cargo test -p vanta --test
/// home changed_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn changed_shots() {
    use vanta_core::ledger::windows::Windows;
    use vanta_core::ledger::{Change, Hive, Ledger, Target, Value};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    };
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let only = std::env::var("VANTA_LOOKS").unwrap_or_default();
    let key = OwnKey(format!(
        r"Software\VANTA-ledger-test-shots-{}",
        std::process::id()
    ));
    let sources = [
        "tweak:game_mode_on",
        "tweak:game_dvr_off",
        "look:align",
        "tweak:fse_off",
        "accent",
        "look:arrows",
        "tweak:hags_on",
        "look:seconds",
        "app-icons",
        "tweak:power_ultimate",
    ];
    let long = Duration::from_secs(10);
    for (arabic, theme, look) in LOOKS {
        if !only.is_empty() && !only.split(',').any(|l| l == look) {
            continue;
        }
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let tr = vanta::i18n::tr;
        let data = OwnData::new("shots");
        let stuck = data.0.join("icons.bin");
        let mut ledger = Ledger::open(&data.0, &Windows).unwrap();
        for (i, source) in sources.iter().enumerate() {
            let target = if *source == "app-icons" {
                Target::File {
                    path: stuck.clone(),
                }
            } else {
                Target::Registry {
                    hive: Hive::User,
                    key: key.0.clone(),
                    name: format!("v{i}"),
                }
            };
            let value = match target {
                Target::File { .. } => Value::Bytes { bytes: vec![1] },
                _ => Value::dword(1),
            };
            ledger
                .apply(&mut Windows, source, vec![Change { target, value }])
                .unwrap();
        }
        drop(ledger);
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&stuck)
                .unwrap()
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
                page: pages::general(),
                collapsed: false,
            },
            vanta::home::general::content(),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        let keys = Keys(window.clone());
        keys.send(WM_SETFOCUS, 0, 0);
        let element = |name: &str, role: Role| {
            s.view()
                .snapshot()
                .unwrap()
                .elements
                .iter()
                .find(|e| e.access.name == name && e.access.role == role)
                .map(|e| (e.access.node, e.rect))
        };
        let undos = || -> Vec<NodeId> {
            s.view()
                .snapshot()
                .unwrap()
                .elements
                .iter()
                .filter(|e| e.access.name == tr("Undo") && e.access.role == Role::Button)
                .map(|e| e.access.node)
                .collect()
        };
        let shot = |name: &str| {
            settle(&ui);
            wait(&ui, 300);
            write_window(&window, &dir, &format!("{name}-{look}"));
        };
        assert!(until(&ui, long, || undos().len() == 6), "read");
        shot("list");

        let (show, _) = element(tr("Show all"), Role::Button).unwrap();
        window.focus(Some(show), Some(true));
        keys.press(VK_RETURN.0);
        assert!(until(&ui, long, || undos().len() == sources.len()));
        shot("all");

        // The file cannot be removed: its undo fails, and it stays.
        window.focus(Some(undos()[8]), Some(true));
        keys.press(VK_RETURN.0);
        let failed = tr("Some changes could not be put back. They are still listed below.");
        assert!(until(&ui, long, || says(&s, failed)));
        window.focus(Some(undos()[0]), Some(true));
        shot("failed");

        let palette = s.palette().unwrap();
        keys.ctrl(u16::from(b'K'));
        let field = palette.field().field_node();
        assert!(until(&ui, Duration::from_secs(2), || window.focused()
            == Some(field)));
        keys.type_text(if arabic { "إعادة" } else { "reset" });
        settle(&ui);
        keys.press(VK_RETURN.0);
        assert!(until(&ui, Duration::from_secs(2), || !palette.is_open()));
        wait(&ui, (vanta_ui::tokens::micro::PULSE_EVERY * 500.0) as u64);
        write_window(&window, &dir, &format!("reset-{look}"));
        settle(&ui);

        // The thumb held part of the way along.
        let (_, r) = element(tr("Reset everything"), Role::Slider).unwrap();
        let forward = if arabic { -1.0 } else { 1.0 };
        let x = if arabic { r.x + r.w - 20.0 } else { r.x + 20.0 };
        let y = r.y + r.h / 2.0;
        let scale = window.scale();
        let at = |x: f32, y: f32| -> isize {
            let (x, y) = ((x * scale).round() as i32, (y * scale).round() as i32);
            ((y as u16 as isize) << 16) | (x as u16 as isize)
        };
        keys.send(WM_MOUSEMOVE, 0, at(x, y));
        keys.send(WM_LBUTTONDOWN, 1, at(x, y));
        keys.send(WM_MOUSEMOVE, 1, at(x + forward * 40.0, y));
        keys.send(WM_MOUSEMOVE, 1, at(x + forward * 90.0, y));
        wait(&ui, 300);
        write_window(&window, &dir, &format!("drag-{look}"));
        keys.send(WM_LBUTTONUP, 0, at(x + forward * 90.0, y));
        settle(&ui);

        // At its smallest, where the names have least room.
        let hwnd = window.hwnd().unwrap();
        let mut was = RECT::default();
        let (w, h) = vanta::home::tokens::WINDOW_MIN;
        // SAFETY: the window's own handle; no move, no order, no focus.
        unsafe {
            GetWindowRect(hwnd, &mut was).unwrap();
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                (w * scale).round() as i32,
                (h * scale).round() as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        window.focus(Some(undos()[0]), Some(true));
        shot("narrow");
        // SAFETY: as above.
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                was.right - was.left,
                was.bottom - was.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        settle(&ui);

        // The reset from the keys: all back but the file.
        let (slide, _) = element(tr("Reset everything"), Role::Slider).unwrap();
        window.focus(Some(slide), Some(true));
        let step = if arabic { VK_LEFT.0 } else { VK_RIGHT.0 };
        for _ in 0..4 {
            keys.press(step);
        }
        assert!(until(&ui, long, || undos().len() == 1), "reset");
        shot("left");

        drop(held);
        window.focus(Some(undos()[0]), Some(true));
        keys.press(VK_RETURN.0);
        assert!(until(&ui, long, || says(
            &s,
            tr("Nothing: Windows is as VANTA found it")
        )));
        shot("empty");
        drop(s);
        settle(&ui);

        std::fs::write(data.0.join(vanta_core::ledger::FILE), "{").unwrap();
        let s = SettingsWindow::new(
            &ui,
            theme,
            direction,
            Some(common::offscreen()),
            Place {
                page: pages::general(),
                collapsed: false,
            },
            vanta::home::general::content(),
        )
        .unwrap();
        s.window().show(false);
        assert!(until(&ui, long, || says(
            &s,
            tr("What VANTA changed could not be read.")
        )));
        settle(&ui);
        wait(&ui, 300);
        write_window(s.window(), &dir, &format!("unread-{look}"));
        drop(s);
        settle(&ui);
        drop(data);
    }
    vanta::i18n::set_language("en");
}

/// F4.3's pictures: General with its Diagnostics (`general-<look>`), the
/// palette finding it (`find-<look>`), the row it reaches
/// (`jump-<look>`) and the button with the focus (`focus-<look>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test home general_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn general_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let only = std::env::var("VANTA_LOOKS").unwrap_or_default();
    for (arabic, theme, look) in LOOKS {
        if !only.is_empty() && !only.split(',').any(|l| l == look) {
            continue;
        }
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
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
                page: pages::general(),
                collapsed: false,
            },
            vanta::home::general::content(),
        )
        .unwrap();
        let window = s.window().clone();
        window.show(false);
        let keys = Keys(window.clone());
        keys.send(WM_SETFOCUS, 0, 0);
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("general-{look}"));
        let palette = s.palette().unwrap();
        keys.ctrl(u16::from(b'K'));
        let field = palette.field().field_node();
        assert!(until(&ui, Duration::from_secs(2), || window.focused()
            == Some(field)));
        keys.type_text(if arabic { "تقرير" } else { "report" });
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("find-{look}"));
        keys.press(VK_RETURN.0);
        assert!(until(&ui, Duration::from_secs(2), || !palette.is_open()));
        // The pulse is at its brightest half a beat in.
        wait(&ui, (vanta_ui::tokens::micro::PULSE_EVERY * 500.0) as u64);
        write_window(&window, &dir, &format!("jump-{look}"));
        settle(&ui);
        let export = button_named(&s, vanta::i18n::tr("Export…")).expect("the button");
        window.focus(Some(export), Some(true));
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("focus-{look}"));
        // The pointer over the row, away from its button: the whole row
        // is its target.
        let group = s
            .view()
            .snapshot()
            .unwrap()
            .elements
            .iter()
            .find(|e| {
                e.access.name == vanta::i18n::tr("Diagnostics") && e.access.role == Role::Group
            })
            .map(|e| e.access.node)
            .expect("the group");
        keys.point(s.view(), group);
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("hover-{look}"));
        // At its smallest, where the caption has least room.
        let (w, h) = vanta::home::tokens::WINDOW_MIN;
        let scale = window.scale();
        // SAFETY: the window's own handle; no move, no order, no focus.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
            };
            SetWindowPos(
                window.hwnd().unwrap(),
                None,
                0,
                0,
                (w * scale).round() as i32,
                (h * scale).round() as i32,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        settle(&ui);
        wait(&ui, 300);
        write_window(&window, &dir, &format!("narrow-{look}"));
        drop(s);
    }
    vanta::i18n::set_language("en");
}

/// A feature for the Overview's strip that only remembers.
struct Fake(std::cell::Cell<bool>);

impl vanta::home::overview::Feature for Fake {
    fn is_on(&self) -> bool {
        self.0.get()
    }
    fn state(&self) -> String {
        if self.0.get() {
            "Keeping the last 30 seconds".into()
        } else {
            "Off".into()
        }
    }
    fn set_on(&self, on: bool) {
        self.0.set(on);
    }
}

#[test]
fn the_overview_reads_only_while_it_is_seen() {
    use vanta::sensors;
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MINIMIZE, SW_RESTORE};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let delay = Duration::from_millis(400);
    App::start(no_options(), delay).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let settings = app.settings().expect("made");
    let overview = settings.overview().clone();
    let ui = app.ui().unwrap();
    // It opens on Overview: a reading at once, then one a second.
    assert!(overview.watching());
    assert!(until(&ui, Duration::from_secs(4), || overview.readings() >= 3));
    let figures = overview.figures();
    assert_eq!(figures.len(), 4);
    assert!(
        figures[0].ends_with('%') && figures[2].ends_with('%'),
        "{figures:?}"
    );
    assert!(!overview.apps().iter().all(String::is_empty));

    // Another page: no readings, and the readings' thread ends.
    settings.choose(pages::general()).unwrap();
    assert!(!overview.watching());
    assert!(until(&ui, Duration::from_secs(3), || !sensors::running()));
    let read = overview.readings();
    wait(&ui, 1500);
    assert_eq!(overview.readings(), read);
    // The sparklines are as they were left, and go on.
    let before = overview.lines();
    assert!(before[0].len() >= 2 && before[2].len() >= 3, "{before:?}");
    settings.choose(pages::overview()).unwrap();
    assert_eq!(overview.lines(), before);
    assert!(until(&ui, Duration::from_secs(3), || overview.readings() > read));
    assert!(overview.lines()[2].len() > before[2].len());

    // Minimized, it rests; restored, it reads again.
    let hwnd = settings.window().hwnd().unwrap();
    // SAFETY: this thread's window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
    assert!(!overview.watching());
    assert!(until(&ui, Duration::from_secs(3), || !sensors::running()));
    let read = overview.readings();
    // SAFETY: as above.
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
    }
    assert!(overview.watching());
    assert!(until(&ui, Duration::from_secs(3), || overview.readings() > read));
    drop(ui);
    drop(settings);

    // Closed (hidden), it rests at once; then the window and the UI go.
    // SAFETY: a message to this thread's window.
    unsafe { SendMessageW(hwnd, WM_CLOSE, None, None) };
    assert!(!overview.watching());
    let began = Instant::now();
    while app.ui().is_some() && began.elapsed() < Duration::from_secs(5) {
        app.turn(Duration::from_millis(50)).unwrap();
    }
    assert!(!sensors::running(), "nothing reads with the window closed");
    assert!(app.ui().is_none());
    let before = overview.lines();
    drop(overview);
    assert_eq!(
        vanta::home::overview::Overview::alive(),
        0,
        "the page went with the window"
    );
    // Opened again, its sparklines are not empty.
    app.open_settings().unwrap();
    let after = app.settings().expect("made").overview().lines();
    assert!(after[2].starts_with(&before[2]), "{before:?} {after:?}");
    app.quit();
    app.end();
}

#[test]
fn the_strip_turns_a_feature_on_and_off() {
    use vanta::home::overview::{provide, withdraw, Slot};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let feature = Rc::new(Fake(std::cell::Cell::new(true)));
    provide(Slot::Replay, feature.clone());
    let settings = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        no_options(),
    )
    .unwrap();
    let window = settings.window().clone();
    window.show(false);
    let keys = Keys(window.clone());
    keys.send(WM_SETFOCUS, 0, 0);
    settle(&ui);
    let strip = settings.overview().strip();
    // A test build shows the slots with nothing in them, without a switch.
    assert_eq!(strip.len(), 4);
    for (slot, row, toggle) in &strip {
        assert_eq!(toggle.is_some(), *slot == Slot::Replay, "{slot:?}");
        let _ = row;
    }
    let (_, row, toggle) = strip.iter().find(|(s, _, _)| *s == Slot::Replay).unwrap();
    let toggle = toggle.clone().unwrap();
    assert!(toggle.is_on());
    assert!(tells(
        &settings,
        "Instant replay",
        "Keeping the last 30 seconds"
    ));
    // Pressing the row turns the feature off and says so. The strip is at
    // the page's end: brought into view first.
    let frame = settings.frame(pages::overview()).unwrap().clone();
    let node = row.node();
    settings
        .view()
        .with_tree(|t| frame.scroll().bring_into_view(t, node, false));
    assert!(
        until(&ui, Duration::from_secs(2), || frame
            .scroll()
            .state()
            .offset
            .1
            > 0.0),
        "the strip is below the first screen"
    );
    settle(&ui);
    keys.click(settings.view(), row.node());
    settle(&ui);
    assert!(!feature.is_on_now());
    assert!(!toggle.is_on());
    assert!(tells(&settings, "Instant replay", "Off"));
    // Turned on elsewhere, the strip follows with the next reading.
    feature.0.set(true);
    assert!(until(&ui, Duration::from_secs(3), || toggle.is_on()));
    withdraw(Slot::Replay);
    // Nothing the strip made keeps the window's things alive.
    let cx = Rc::downgrade(&settings.view().cx().unwrap());
    drop((keys, strip, toggle, frame, settings));
    settle(&ui);
    assert!(
        cx.upgrade().is_none(),
        "the page's things went with the window"
    );
}

impl Fake {
    fn is_on_now(&self) -> bool {
        self.0.get()
    }
}

#[test]
#[ignore = "writes pictures; run by hand"]
fn overview_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let only = std::env::var("VANTA_LOOKS").unwrap_or_default();
    for (arabic, theme, look) in LOOKS {
        if !only.is_empty() && !only.split(',').any(|l| l == look) {
            continue;
        }
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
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
            Place::default(),
            no_options(),
        )
        .unwrap();
        s.window().show(false);
        settle(&ui);
        // A few readings: the sparklines have a shape, the icons came.
        let overview = s.overview().clone();
        assert!(until(&ui, Duration::from_secs(10), || overview.readings() >= 6));
        wait(&ui, 300);
        write_window(s.window(), &dir, &format!("overview-{look}"));
        // Its end: what VANTA is doing.
        if let Some((_, row, _)) = overview.strip().last() {
            let frame = s.frame(pages::overview()).unwrap().clone();
            let node = row.node();
            s.view()
                .with_tree(|t| frame.scroll().bring_into_view(t, node, false));
            settle(&ui);
            wait(&ui, 1200);
            write_window(s.window(), &dir, &format!("overview-end-{look}"));
        }
        // At its smallest, the sidebar open.
        // Windows keeps it no smaller than its least size.
        // SAFETY: this thread's window.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOMOVE, SWP_NOZORDER};
            SetWindowPos(
                s.window().hwnd().unwrap(),
                None,
                0,
                0,
                200,
                200,
                SWP_NOMOVE | SWP_NOZORDER,
            )
            .unwrap();
        }
        let frame = s.frame(pages::overview()).unwrap().clone();
        frame.scroll().scroll_to((0.0, 0.0), false);
        settle(&ui);
        wait(&ui, 1200);
        write_window(s.window(), &dir, &format!("overview-narrow-{look}"));
        if let Some((_, row, _)) = overview.strip().last() {
            let node = row.node();
            s.view()
                .with_tree(|t| frame.scroll().bring_into_view(t, node, false));
            settle(&ui);
            wait(&ui, 1200);
            write_window(s.window(), &dir, &format!("overview-narrow-end-{look}"));
        }
        drop(s);
        settle(&ui);
    }
    vanta::i18n::set_language("en");
}

/// The names of the window `hwnd`'s elements as a client of UI Automation
/// reads them, depth first, from a thread of its own while this one
/// answers.
fn names(ui: &Rc<Ui>, hwnd: HWND) -> Vec<String> {
    use windows::core::Result;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    };
    /// `r`'s element, or none for a null one (no such element).
    fn some<T>(r: Result<T>) -> Result<Option<T>> {
        match r {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.code().is_ok() => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// SAFETY: calls on live elements, on a thread in COM.
    unsafe fn visit(
        walker: &IUIAutomationTreeWalker,
        e: &IUIAutomationElement,
        out: &mut Vec<String>,
    ) -> Result<()> {
        assert!(out.len() < 5000, "the tree does not end");
        out.push(e.CurrentName()?.to_string());
        let mut child = some(walker.GetFirstChildElement(e))?;
        while let Some(c) = child {
            visit(walker, &c, out)?;
            child = some(walker.GetNextSiblingElement(&c))?;
        }
        Ok(())
    }
    let raw = hwnd.0 as isize;
    let reader = std::thread::spawn(move || -> Result<Vec<String>> {
        // SAFETY: COM on this thread, from start to end; the window handle
        // is the live window the test thread answers for.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let read = (|| {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let walker = uia.RawViewWalker()?;
                let root = uia.ElementFromHandle(HWND(raw as *mut _))?;
                let mut out = Vec::new();
                visit(&walker, &root, &mut out)?;
                Ok(out)
            })();
            CoUninitialize();
            read
        }
    });
    ui.run_until(|| reader.is_finished(), Duration::from_secs(120))
        .unwrap();
    assert!(reader.is_finished(), "UI Automation did not finish reading");
    reader.join().unwrap().unwrap()
}

/// The readings come with no event for each (`Poster::post_quiet`); a
/// client of UI Automation still reads the tiles' numbers as they are when
/// it asks.
#[test]
fn assistive_technology_reads_the_numbers_as_they_are() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        no_options(),
    )
    .unwrap();
    s.window().show(false);
    settle(&ui);
    let overview = s.overview().clone();
    assert!(until(&ui, Duration::from_secs(4), || overview.readings() >= 2));
    let hwnd = s.window().hwnd().unwrap();
    // Each tile's figure: the element after its title.
    let read = |ui: &Rc<Ui>| -> Vec<String> {
        let names = names(ui, hwnd);
        ["Processor", "Graphics card", "Memory", "Game"]
            .iter()
            .map(|t| {
                let at = names
                    .iter()
                    .position(|n| n == t)
                    .unwrap_or_else(|| panic!("no {t} in {names:?}"));
                names[at + 1].clone()
            })
            .collect()
    };
    let before = read(&ui);
    // Until a number has changed since the client read them.
    assert!(
        until(&ui, Duration::from_secs(30), || overview.figures()
            != before),
        "no number changed in 30 s: {before:?}"
    );
    overview.set_watching(false);
    assert_eq!(read(&ui), overview.figures());
}

/// What the Overview costs while it reads, against the window at rest on
/// another page: processor cycles of the process and of this (the UI)
/// thread, as milliseconds a second (printed; run by hand with
/// `--release --ignored --nocapture`). Cycles, not the times Windows keeps,
/// which it counts in whole clock ticks.
#[test]
#[ignore = "prints costs; by hand"]
fn overview_costs() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryProcessCycleTime(process: isize, cycles: *mut u64) -> i32;
        fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
    }
    /// The process's and this thread's cycles so far.
    fn cycles() -> (u64, u64) {
        let (mut p, mut t) = (0, 0);
        // SAFETY: the pseudo handles of this process (-1) and thread (-2),
        // out-pointers to locals.
        unsafe {
            assert_ne!(QueryProcessCycleTime(-1, &mut p), 0);
            assert_ne!(QueryThreadCycleTime(-2, &mut t), 0);
        }
        (p, t)
    }
    // Cycles a millisecond: this thread spinning for 300 ms.
    let (_, t0) = cycles();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(300) {
        std::hint::spin_loop();
    }
    let per_ms = (cycles().1 - t0) as f64 / start.elapsed().as_secs_f64() / 1000.0;
    let a_second = |(p, t): (u64, u64), at: Instant| {
        let (p2, t2) = cycles();
        let s = at.elapsed().as_secs_f64();
        ((p2 - p) as f64 / per_ms / s, (t2 - t) as f64 / per_ms / s)
    };
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        no_options(),
    )
    .unwrap();
    s.window().show(false);
    settle(&ui);
    // As `xtask measure` after its rest: a minute, the lines full.
    wait(&ui, 65_000);
    let secs = 30;
    let (c, t) = (cycles(), Instant::now());
    wait(&ui, secs * 1000);
    let reading = a_second(c, t);
    s.choose(pages::general()).unwrap();
    settle(&ui);
    wait(&ui, 3000);
    let (c, t) = (cycles(), Instant::now());
    wait(&ui, secs * 1000);
    let resting = a_second(c, t);
    eprintln!(
        "a second, ms (process, UI thread): Overview reading {:.2}, {:.2}; another page {:.2}, {:.2}",
        reading.0, reading.1, resting.0, resting.1
    );
}

/// Every page chosen in the sidebar, then the window built again with it:
/// both pictures, in `VANTA_SHOTS`, for what a page made out of sight got
/// wrong (`<page>-chosen.bmp`, `<page>-built.bmp`). Run by hand: the
/// pages read this PC.
#[test]
#[ignore = "writes pictures; run by hand"]
fn pages_from_the_sidebar_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let data = std::env::temp_dir().join(format!("vanta-home-pages-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &data);
    vanta::i18n::set_language("ar");
    App::start(vanta::home::content(), Duration::from_secs(30)).unwrap();
    let app = App::running().unwrap();
    app.set_settings_position(common::offscreen());
    app.open_settings().unwrap();
    let ui = app.ui().unwrap();
    ui.motion().force_reduced(Some(true));
    let run = |ms| {
        ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
    };
    run(1500);
    for (i, page) in pages::all().enumerate().skip(1) {
        let s = app.settings().unwrap();
        let write = |how: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), true).unwrap();
            let name = page.title.replace(' ', "-").to_lowercase();
            std::fs::write(format!("{dir}/{i:02}-{name}-{how}.bmp"), image.bmp()).unwrap();
        };
        s.choose(i).unwrap();
        run(1500);
        write("chosen");
        app.rebuild().unwrap();
        run(700);
        write("built");
    }
    app.quit();
    app.end();
    std::env::remove_var("VANTA_DATA_DIR");
    let _ = std::fs::remove_dir_all(&data);
}

/// G1: maximised on a screen of 2560 x 1440 two thirds of the window were
/// empty. What a page holds is beside each other there, from its start to
/// its end where it has enough; in the window VANTA opens, under each
/// other.
#[test]
fn a_page_uses_the_width_of_a_large_window() {
    let _only = common::exclusive();
    let _data = OwnData::new("width");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let s = large(&ui, Direction::Ltr);
    // A page's width, the room for it, and where its groups begin.
    let look = |s: &SettingsWindow, i: usize| {
        let frame = s.frame(i).unwrap();
        s.view()
            .with_tree(|t| {
                let groups = t.absolute(frame.groups());
                let room = t.absolute(frame.node()).w - 2.0 * 32.0;
                let mut starts = Vec::new();
                let mut all = vec![frame.groups()];
                while let Some(n) = all.pop() {
                    if matches!(t.kind(n), vanta_ui::layout::Kind::Columns(_)) {
                        all.extend(t.children(n));
                    } else if t.absolute(n).h > 0.0 {
                        starts.push(t.absolute(n).x as i32);
                    }
                }
                starts.sort_unstable();
                starts.dedup();
                (groups.w, room, starts.len())
            })
            .unwrap()
    };
    for (i, page) in pages::all().enumerate() {
        s.choose(i).unwrap();
        wait(&ui, 300);
        let (wide, room, columns) = look(&s, i);
        eprintln!("{}: {wide} of {room}, {columns} columns", page.title);
        let whole = [
            "Overview",
            "Overlay",
            "Island",
            "Aesthetics",
            "Capture",
            "General",
        ];
        if whole.contains(&page.title) {
            assert!(wide > room * 0.97, "{}: {wide} of {room}", page.title);
            let right = if page.title == "Overview" { 1 } else { 3 };
            assert_eq!(columns, right, "{}", page.title);
        }
    }
    drop(s);
    settle(&ui);
    let s = SettingsWindow::at_scale(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::content(),
        1.0,
    )
    .unwrap();
    s.window().show(false);
    for (i, page) in pages::all().enumerate() {
        s.choose(i).unwrap();
        wait(&ui, 300);
        let (wide, room, columns) = look(&s, i);
        assert_eq!(columns, 1, "{}", page.title);
        assert!((wide - room).abs() <= 1.0, "{}: {wide} {room}", page.title);
    }
}

/// Every page in a window as large as a screen of 2560 x 1440 at 100 %
/// gives it (G1): pictures in `VANTA_SHOTS`. Run by hand: the pages read
/// this PC.
#[test]
#[ignore = "writes pictures; run by hand"]
fn pages_on_a_large_screen_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let _data = OwnData::new("large");
    for (language, direction) in [("ar", Direction::Rtl), ("en", Direction::Ltr)] {
        vanta::i18n::set_language(language);
        let ui = Ui::new().unwrap();
        ui.motion().force_reduced(Some(true));
        let s = large(&ui, direction);
        for (i, page) in pages::all().enumerate() {
            s.choose(i).unwrap();
            wait(&ui, 1500);
            let image = common::capture(s.window().hwnd().unwrap(), true).unwrap();
            let name = page.title.replace(' ', "-").to_lowercase();
            std::fs::write(format!("{dir}/{i:02}-{name}-{language}.bmp"), image.bmp()).unwrap();
        }
    }
    vanta::i18n::set_language("en");
}

/// The settings window with the app's pages, as wide as a screen of
/// 2560 x 1440 makes it: on a smaller screen, drawn smaller.
fn large(ui: &Rc<Ui>, direction: Direction) -> SettingsWindow {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SetWindowPos, SM_CXSCREEN, SWP_NOMOVE, SWP_NOZORDER,
    };
    // SAFETY: no memory is passed.
    let scale = unsafe { GetSystemMetrics(SM_CXSCREEN) } as f32 / 2560.0;
    let s = SettingsWindow::at_scale(
        ui,
        Theme::Dark,
        direction,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::content(),
        scale,
    )
    .unwrap();
    let px = |v: f32| (v * scale) as i32;
    // SAFETY: this thread's window.
    unsafe {
        let hwnd = s.window().hwnd().unwrap();
        let how = SWP_NOMOVE | SWP_NOZORDER;
        SetWindowPos(hwnd, None, 0, 0, px(2560.0), px(1392.0), how).unwrap();
    }
    s.window().show(false);
    settle(ui);
    s
}

/// The settings window on Overview, with [`page`]'s options, not shown.
fn with_options(ui: &Rc<Ui>, rows: &Rc<RefCell<Vec<NodeId>>>) -> SettingsWindow {
    vanta::i18n::set_language("en");
    SettingsWindow::new(
        ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        page(Rc::clone(rows)),
    )
    .unwrap()
}

/// `08` §1's first frame: the window opens with the page it shows and
/// nothing else; the others are made while it is seen and the user does
/// nothing. A search finds what they hold before that.
#[test]
fn the_window_opens_with_one_page_and_makes_the_rest_after() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let rows: Rc<RefCell<Vec<NodeId>>> = Rc::default();
    let settings = with_options(&ui, &rows);
    assert_eq!(settings.made(), vec![0]);
    // Not while it is hidden.
    wait(&ui, 800);
    assert_eq!(settings.made(), vec![0]);
    // What is searched for is found whatever is made.
    let found = settings.with_index(|i| i.find("instant").len());
    assert_eq!(found, 1);
    settings.window().show(false);
    let all: Vec<usize> = (0..pages::all().count()).collect();
    assert!(until(&ui, Duration::from_secs(10), || settings.made() == all));
}

/// A page not shown, made again when what it shows changed: the options
/// it had are found in the one made now, and a jump to one reaches it.
#[test]
fn a_jump_reaches_a_page_made_again() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let rows: Rc<RefCell<Vec<NodeId>>> = Rc::default();
    let settings = with_options(&ui, &rows);
    settings.window().show(false);
    let option = || settings.option("Instant replay", "Capture").unwrap();
    let _ = option();
    let before = rows.borrow()[35];
    assert!(!settings.again("Capture"), "it is not shown");
    assert!(!settings.made().contains(&CAPTURE));
    settings.jump(option()).unwrap();
    let after = rows.borrow()[35];
    assert_ne!(before, after);
    let window = settings.window().clone();
    assert!(until(&ui, Duration::from_secs(3), || window.focused()
        == Some(after)));
    assert_eq!(settings.place().page, CAPTURE);
    // Shown, it is made again where it is: scrolled as it was.
    wait(&ui, 300);
    let at = || {
        let frame = settings.frame(CAPTURE).unwrap();
        frame.scroll().state().offset.1
    };
    let was = at();
    assert!(was > 100.0, "{was}");
    assert!(settings.again("Capture"));
    assert_ne!(rows.borrow()[35], after);
    wait(&ui, 200);
    assert!((at() - was).abs() < 1.0, "{} after {was}", at());
}

/// Only the page shown and the one left last stay drawn: the window keeps
/// its memory (`08` §1) however many are visited.
#[test]
fn the_pages_left_do_not_stay_drawn() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let rows: Rc<RefCell<Vec<NodeId>>> = Rc::default();
    let settings = with_options(&ui, &rows);
    settings.window().show(false);
    let all: Vec<usize> = (0..pages::all().count()).collect();
    assert!(until(&ui, Duration::from_secs(10), || settings.made() == all));
    let drawn = || ui.surfaces().live();
    let go = |i: usize| {
        settings.choose(i).unwrap();
        wait(&ui, 300);
        assert!(until(&ui, Duration::from_secs(5), || {
            // All made is not enough: the page left the longest ago may
            // still wait to be let go of.
            !settings.view().unfinished() && !settings.resting() && settings.made() == all
        }));
    };
    // Two short pages, then Capture, whose 40 options are drawn.
    go(CAPTURE - 1);
    go(CAPTURE + 1);
    let short = drawn();
    go(CAPTURE);
    let shown = rows.borrow()[0];
    let with = drawn();
    assert!(with > short + 30, "{with} after {short}");
    // Left last, it is as it was.
    go(CAPTURE - 1);
    assert_eq!(rows.borrow()[0], shown);
    assert!(drawn() > short + 30, "{} after {short}", drawn());
    // One more: it is made anew, and not drawn.
    go(CAPTURE + 1);
    assert_ne!(rows.borrow()[0], shown);
    assert!(drawn() < short + 10, "{} after {short}", drawn());
}

/// By hand: every option of every page, a line each (its page, its name),
/// written to the file `VANTA_OPTIONS` names: what the functional proof of
/// a release goes through.
#[test]
#[ignore = "writes the list of options"]
fn every_option_is_listed() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_OPTIONS") else {
        return;
    };
    vanta::i18n::set_language("en");
    let _data = OwnData::new("options");
    let ui = Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::content(),
    )
    .unwrap();
    s.window().show(false);
    for i in 0..pages::all().count() {
        assert!(s.frame(i).is_some(), "page {i}");
        ui.run_until(|| false, Duration::from_millis(400)).unwrap();
    }
    let lines: Vec<String> = s.with_index(|index| {
        (0..index.len())
            .filter_map(|i| index.get(i))
            .map(|o| format!("{} | {}", o.page_en, o.en))
            .collect()
    });
    assert!(lines.len() > 100, "{}", lines.len());
    std::fs::write(out, lines.join("\n")).unwrap();
}
