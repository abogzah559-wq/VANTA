//! The Aesthetics page (`04` S7): its section rail, its preview, its
//! kits and the options 0.1.0 had there. Windows of their own, off the
//! screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/samples.rs"]
mod samples;

use std::rc::Rc;
use std::time::Duration;

use vanta::home::pages;
use vanta::home::settings::{Place, SettingsWindow};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Role, Widget};
use vanta_ui::window::Window;

/// Waits `ms` with the UI running.
fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

/// Lets what moves come to rest.
fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// The Aesthetics page in a window of its own, off the screen.
fn page(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> SettingsWindow {
    let s = SettingsWindow::new(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    s.window().show(false);
    settle(ui);
    s
}

/// The rail's items, in order, and which is marked.
fn rail(s: &SettingsWindow) -> (Vec<String>, Option<usize>) {
    let snapshot = s.view().snapshot().expect("the page is shown");
    let list = snapshot
        .elements
        .iter()
        .position(|e| e.access.role == Role::TabList && e.access.name == "On this page")
        .expect("the page has a section rail");
    let items: Vec<_> = snapshot.elements[list + 1..]
        .iter()
        .take_while(|e| e.access.role == Role::Tab)
        .collect();
    (
        items.iter().map(|e| e.access.name.clone()).collect(),
        items.iter().position(|e| e.access.selected == Some(true)),
    )
}

/// A click in the middle of the rail's item named `name`.
fn choose(s: &SettingsWindow, name: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let snapshot = s.view().snapshot().expect("the page is shown");
    let item = snapshot
        .elements
        .iter()
        .find(|e| e.access.role == Role::Tab && e.access.name == name)
        .expect("the rail has the item");
    let r = s
        .view()
        .with_tree(|t| t.absolute(item.access.node))
        .unwrap();
    let k = s.window().scale();
    let x = ((r.x + r.w / 2.0) * k).round() as i32;
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
    let hwnd = s.window().hwnd().unwrap();
    for (msg, keys) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

/// The page's scroll view.
fn scroll(s: &SettingsWindow) -> vanta_ui::widgets::scroll::ScrollView {
    s.frame(pages::aesthetics()).unwrap().scroll().clone()
}

/// The window, its frame included, to `<dir>/<name>.bmp`.
fn write_window(window: &Window, dir: &str, name: &str) {
    let image = common::capture(window.hwnd().unwrap(), false).unwrap();
    std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
}

#[test]
fn the_rail_names_every_section_and_follows_the_scroll() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let (names, marked) = rail(&s);
    // `04`'s order; App windows only on Windows 11.
    let mut all = vec!["Kits", "Taskbar", "Clock", "Weather"];
    if vanta::tweaks::is_windows_11() {
        all.push("App windows");
    }
    all.extend(["Desktop", "Widgets", "Advanced"]);
    assert_eq!(names, all, "{names:?}");
    assert_eq!(marked, Some(0), "the first section is marked at the top");
    // Choosing Weather scrolls to it, and it stays marked.
    let weather = names.iter().position(|n| n == "Weather").unwrap();
    choose(&s, "Weather");
    settle(&ui);
    wait(&ui, 200);
    assert_eq!(rail(&s).1, Some(weather), "the section chosen is marked");
    let offset = scroll(&s).state().offset.1;
    assert!(offset > 100.0, "the page scrolled to Weather: {offset}");
    // Scrolled back to the top, the first section is marked again.
    scroll(&s).scroll_to((0.0, 0.0), false);
    settle(&ui);
    wait(&ui, 200);
    assert_eq!(rail(&s).1, Some(0), "the section in view is marked");
    s.window().close();
}

/// What a row says is read whole in both languages, however long.
#[test]
fn no_caption_is_cut() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for (language, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(language);
        let s = page(&ui, Theme::Dark, direction);
        let cut = common::cut_texts(&ui, || scroll(&s));
        s.window().close();
        assert!(cut.is_empty(), "{language}: {cut:#?}");
    }
    vanta::i18n::set_language("en");
}

/// The page, dark and light, English and Arabic (`aesthetics-<look>`, two
/// kits in it; `kits-<look>`, none), and scrolled to its Clock section (`clock-<look>`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test aesthetics
/// aesthetics_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn aesthetics_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let data = OwnData::new("shots");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        wait(&ui, 400);
        write_window(s.window(), &dir, &format!("kits-{look}"));
        s.window().close();
        data.two_kits();
        let s = page(&ui, theme, direction);
        wait(&ui, 400);
        write_window(s.window(), &dir, &format!("aesthetics-{look}"));
        for k in vanta::home::kits::all() {
            vanta::home::kits::remove(&k.id);
        }
        choose(&s, vanta::i18n::tr("Clock"));
        settle(&ui);
        wait(&ui, 300);
        write_window(s.window(), &dir, &format!("clock-{look}"));
        // S7's sections, each scrolled to.
        let mut sections = vec!["Desktop", "Widgets", "Advanced"];
        if vanta::tweaks::is_windows_11() {
            sections.insert(0, "App windows");
        }
        for name in sections {
            choose(&s, vanta::i18n::tr(name));
            settle(&ui);
            wait(&ui, 300);
            let file = name.to_lowercase().replace(' ', "-");
            write_window(s.window(), &dir, &format!("{file}-{look}"));
            // The Widgets section runs past the window: its end too.
            if name == "Widgets" {
                let end = scroll(&s).state().offset.1 + 700.0;
                scroll(&s).scroll_to((0.0, end), false);
                settle(&ui);
                wait(&ui, 300);
                write_window(s.window(), &dir, &format!("{file}2-{look}"));
            }
        }
        s.window().close();
        wait(&ui, 100);
    }
}

/// A data folder of the test's own, `VANTA_DATA_DIR` while it lives;
/// removed with what is in it when dropped. The widgets panel opens off
/// the screen.
struct OwnData(std::path::PathBuf, Option<std::ffi::OsString>);

impl OwnData {
    fn new(what: &str) -> OwnData {
        let dir = std::env::temp_dir().join(format!("vanta-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        vanta::home::widgets_panel::use_work_area(Some(common::offscreen_work()));
        // The bar runs as an English Windows' taskbar does, whatever this
        // PC's language is.
        vanta::i18n::pretend_windows_reads(Some(false));
        OwnData(dir, before)
    }

    fn saved(&self) -> vanta_core::settings::Settings {
        vanta_core::settings::load_settings(&self.0)
    }
}

impl OwnData {
    /// Takes in a kit named `name`, made of what is on and `change`; what
    /// is on stays.
    fn kit(&self, name: &str, change: impl FnOnce(&mut vanta_core::settings::Settings)) {
        use vanta::home::kits;
        use vanta_core::settings::persist_settings;
        let was = self.saved();
        let mut s = was.clone();
        change(&mut s);
        persist_settings(&self.0, &s).unwrap();
        let file = self.0.join(format!("{name}.vantakit"));
        kits::export(name, &file).unwrap();
        persist_settings(&self.0, &was).unwrap();
        kits::import(&file).expect("a kit made here is taken in");
    }

    /// Two kits: what is on, and a warm one far from it.
    fn two_kits(&self) {
        use vanta_core::bar_look::{Back, Glass};
        self.kit("Plain", |_| {});
        self.kit("Rosy", |s| {
            s.bar_look.back = Back::Glass(Glass::Smoked);
            s.bar_look.line = false;
            s.accent = Some([0xD9, 0x6B, 0x27]);
        });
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

/// Scrolls the card named `name` to the top of the page's scroll (under
/// the preview, which stays at the top); its node.
fn card_in_view(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) -> vanta_ui::layout::NodeId {
    let node = {
        let snapshot = s.view().snapshot().expect("the page is shown");
        snapshot
            .elements
            .iter()
            .find(|e| e.access.role == Role::Button && e.access.name == name)
            .expect("the kit has a card")
            .access
            .node
    };
    // Until it shows: a first scroll before the page has measured what
    // it holds stops short (the whole workspace's run, under load).
    into_view(ui, s, node);
    node
}

/// Presses the card named `name`, scrolled into view first.
fn press_card(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let node = card_in_view(ui, s, name);
    click_node(s, node);
}

/// The element of `role` named `name`, scrolled into view; its node and
/// whether it is enabled.
fn in_view(
    ui: &Rc<Ui>,
    s: &SettingsWindow,
    role: Role,
    name: &str,
) -> (vanta_ui::layout::NodeId, bool) {
    let find = || {
        let snapshot = s.view().snapshot().expect("the page is shown");
        snapshot
            .elements
            .iter()
            .find(|e| e.access.role == role && e.access.name == name)
            .map(|e| (e.access.node, e.access.enabled))
            .unwrap_or_else(|| panic!("no {role:?} named {name}"))
    };
    let (node, _) = find();
    into_view(ui, s, node);
    find()
}

/// Scrolls the page until `node` is in view, below the preview: again
/// while the page is still measuring what it holds (a scroll before that
/// stops short).
fn into_view(ui: &Rc<Ui>, s: &SettingsWindow, node: vanta_ui::layout::NodeId) {
    for _ in 0..20 {
        // Where the window shows it now (its place after any scroll).
        let r = s
            .view()
            .snapshot()
            .and_then(|snap| snap.elements.into_iter().find(|e| e.access.node == node))
            .expect("the element is on the page")
            .rect;
        let area = s
            .view()
            .with_tree(|t| t.absolute(scroll(s).node()))
            .unwrap();
        if r.y >= area.y && r.y + r.h <= area.y + area.h {
            return;
        }
        let offset = scroll(s).state().offset.1;
        scroll(s).scroll_to((0.0, (offset + r.y - area.y - 120.0).max(0.0)), false);
        settle(ui);
        wait(ui, 100);
    }
}

/// A click in the middle of `node`.
fn click_node(s: &SettingsWindow, node: vanta_ui::layout::NodeId) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    // Where the window shows it: after a scroll, not where it was laid out
    // (a click there pressed the card above Ember's, or none).
    let r = s
        .view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.node == node)
        .expect("the element is shown")
        .rect;
    let k = s.window().scale();
    let x = ((r.x + r.w / 2.0) * k).round() as i32;
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
    let hwnd = s.window().hwnd().unwrap();
    for (msg, keys) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

#[test]
fn a_kit_card_puts_its_kit_on_and_undo_puts_it_back() {
    use vanta::home::aesthetics_kits as section;
    use vanta_core::kit::Worn;
    let _only = common::exclusive();
    let data = OwnData::new("kits");
    data.two_kits();
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let (names, _) = rail(&s);
    assert_eq!(names[0], "Kits", "the kits come first: {names:?}");
    // The user's own alone, by name; the one of what is on is worn.
    let kits = section::shown_kits();
    let named: Vec<_> = kits.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(named, ["Plain", "Rosy"]);
    let tiles = section::tiles();
    assert!(tiles[0].chosen() && !tiles[1].chosen());
    let first = Worn::of(&data.saved());

    press_card(&ui, &s, "Rosy");
    let warm = &kits[1];
    // The first fade of a run waits for its surface to be made.
    let on = {
        let (warm, dir) = (warm.clone(), data.0.clone());
        move || warm.worn(&vanta_core::settings::load_settings(&dir))
    };
    ui.run_until(on, Duration::from_secs(3)).unwrap();
    let saved = data.saved();
    assert!(warm.worn(&saved), "the kit is on");
    assert_eq!(saved.accent, warm.accent, "with its accent");
    assert!(section::tiles()[1].chosen() && !section::tiles()[0].chosen());
    let undo = section::undo_toast().expect("a toast offers to undo it");
    let toaster = section::toaster().unwrap();
    assert!(toaster.showing().contains(&undo));
    // It lasts longer than Windows' time for notifications.
    wait(&ui, 6000);
    assert!(
        toaster.showing().contains(&undo),
        "Undo still offered at 6 s"
    );

    toaster.act(undo);
    wait(&ui, 600);
    assert_eq!(
        Worn::of(&data.saved()),
        first,
        "Undo puts back what it changed"
    );
    assert!(section::tiles()[0].chosen() && !section::tiles()[1].chosen());
    assert!(section::undo_toast().is_none());

    // Putting the worn kit on changes nothing and offers no Undo.
    press_card(&ui, &s, "Plain");
    wait(&ui, 400);
    assert!(section::undo_toast().is_none(), "nothing to undo");
    s.window().close();
}

/// VANTA brings no kit: with none of the user's the section says how to
/// have one, and there is none to take off the list.
#[test]
fn without_a_kit_the_section_says_how_to_have_one() {
    use vanta::home::aesthetics_kits as section;
    let _only = common::exclusive();
    let _data = OwnData::new("no-kits");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert!(section::shown_kits().is_empty() && section::tiles().is_empty());
    let elements = s.view().snapshot().expect("the page is shown").elements;
    assert!(elements
        .iter()
        .any(|e| e.access.name.starts_with("No kits yet.")));
    let button = |name: &str| {
        elements
            .iter()
            .find(|e| e.access.role == Role::Button && e.access.name.starts_with(name))
            .unwrap_or_else(|| panic!("no {name}"))
            .access
            .enabled
    };
    assert!(button("Import") && button("Export") && !button("Remove"));
    s.window().close();
}

#[test]
fn a_kit_saved_to_a_file_is_taken_back_once_and_removed() {
    use vanta::home::kits::{self, NotAdded};
    use vanta_core::kit::{self as core_kit, Refused};
    let _only = common::exclusive();
    let data = OwnData::new("kit-files");
    let file = data.0.join("Mine.vantakit");
    kits::export("Mine", &file).unwrap();
    let k = kits::import(&file).expect("a kit saved here is taken back");
    assert_eq!(k.name, "Mine");
    assert_eq!(kits::all().len(), 1);
    assert_eq!(kits::import(&file).unwrap_err(), NotAdded::Twice);
    // Worn now (it was made from what is on), it is the kit worn.
    assert_eq!(kits::worn().map(|w| w.name), Some("Mine".into()));
    // Another with its name, however it is written, is refused.
    let other = data.0.join("other.vantakit");
    kits::export("mine", &other).unwrap();
    assert_eq!(kits::import(&other).unwrap_err(), NotAdded::Twice);
    // 0.1.0's kits are refused as older.
    let old = data.0.join("old.vantakit");
    std::fs::write(&old, r#"{"vanta_kit":1,"kit":{"name":"Old"}}"#).unwrap();
    assert_eq!(
        kits::import(&old).unwrap_err(),
        NotAdded::Refused(Refused::Older)
    );
    // Six at most.
    for i in 2..=core_kit::MINE_MOST {
        let f = data.0.join(format!("k{i}.vantakit"));
        kits::export(&format!("Mine {i}"), &f).unwrap();
        kits::import(&f).unwrap();
    }
    let f = data.0.join("seven.vantakit");
    kits::export("Seven", &f).unwrap();
    assert_eq!(kits::import(&f).unwrap_err(), NotAdded::Full);
    assert!(kits::remove(&k.id));
    assert_eq!(kits::all().len(), core_kit::MINE_MOST - 1);
    assert!(kits::import(&f).is_ok(), "room again once one is removed");
}

#[test]
fn the_fade_covers_a_surface_then_goes_after_400_ms() {
    use vanta::home::fade;
    use windows::Win32::Foundation::RECT;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let (x, y) = common::offscreen();
    let covers = fade::cover(
        &ui,
        &[RECT {
            left: x,
            top: y,
            right: x + 200,
            bottom: y + 40,
        }],
    );
    assert_eq!(covers.len(), 1);
    covers.fade(&ui);
    ui.run_until(|| fade::last().is_some(), Duration::from_secs(3))
        .unwrap();
    let (took, count) = fade::last().unwrap();
    assert_eq!(count, 1);
    assert!(
        took >= Duration::from_millis(380) && took < Duration::from_millis(1000),
        "{took:?}"
    );
}

#[test]
fn a_title_bar_made_dark_gets_its_own_back() {
    use vanta::window_look::{self, Saved};
    if !vanta::tweaks::is_windows_11() {
        return;
    }
    let _only = common::exclusive();
    let _data = OwnData::new("window-look");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    for theme in [Theme::Light, Theme::Dark] {
        let s = page(&ui, theme, Direction::Ltr);
        let hwnd = s.window().hwnd().unwrap();
        let own = window_look::dark_of(hwnd).expect("Windows says");
        assert_eq!(own, theme == Theme::Dark, "the window's own choice");
        window_look::dress_window(
            hwnd,
            &Saved {
                dark: true,
                ..Saved::default()
            },
        );
        assert_eq!(window_look::dark_of(hwnd), Some(true), "made dark");
        window_look::dress_window(hwnd, &Saved::default());
        assert_eq!(window_look::dark_of(hwnd), Some(own), "its own again");
        s.window().close();
        wait(&ui, 100);
    }
}

/// A backdrop the app chose for its window stays when only the corners are
/// chosen, and comes back once the title bars are Windows' own again.
/// Before, any choice put Windows' plain title bar on every window.
#[test]
fn a_windows_own_backdrop_stays_and_comes_back() {
    use vanta::window_look::{self, Corners, Saved, TitleBar};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
    };
    /// `DWMWA_SYSTEMBACKDROP_TYPE`, and its Acrylic and Mica.
    const BACKDROP: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
    const ACRYLIC: u32 = 3;
    const MICA: u32 = 2;
    fn backdrop(hwnd: HWND) -> u32 {
        let mut value = 0u32;
        // SAFETY: `value` is live for the call and its size is passed.
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                BACKDROP,
                std::ptr::from_mut(&mut value).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        }
        .expect("Windows says");
        value
    }
    if !vanta::tweaks::is_windows_11() || !window_look::title_bars_here() {
        return;
    }
    let _only = common::exclusive();
    let _data = OwnData::new("window-backdrop");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let hwnd = s.window().hwnd().unwrap();
    // SAFETY: the value is live for the call and its size is passed.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            BACKDROP,
            std::ptr::from_ref(&ACRYLIC).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .unwrap();
    let square = Saved {
        corners: Corners::Square,
        ..Saved::default()
    };
    window_look::dress_window(hwnd, &square);
    assert_eq!(backdrop(hwnd), ACRYLIC, "only the corners were chosen");
    let mica = Saved {
        title_bar: TitleBar::Mica,
        ..square.clone()
    };
    window_look::dress_window(hwnd, &mica);
    assert_eq!(backdrop(hwnd), MICA);
    window_look::dress_window(hwnd, &square);
    assert_eq!(backdrop(hwnd), ACRYLIC, "its own again");
    window_look::dress_window(hwnd, &Saved::default());
    assert_eq!(backdrop(hwnd), ACRYLIC, "nothing chosen: its own still");
    s.window().close();
    wait(&ui, 100);
}

/// What each choice of corners makes of a window, on the screen itself: more
/// of what is behind it shows at its corner with Windows' round ones than
/// with small ones, and none with square ones. By hand, on a screen that is
/// on: a window of 300 by 200 pixels shows there for a second, over a black
/// one of its own.
#[test]
#[ignore = "by hand: shows a window on the screen"]
fn native_a_windows_corners_are_seen_round_small_and_square() {
    use vanta::window_look::{self, Corners, Saved};
    use windows::core::w;
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::Graphics::Gdi::{
        CreateSolidBrush, DeleteObject, FillRect, GetDC, GetPixel, ReleaseDC,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    if !vanta::tweaks::is_windows_11() {
        return;
    }
    let _only = common::exclusive();
    // SAFETY: windows of this test on its own thread, gone at its end, and
    // reads of the screen's pixels.
    unsafe {
        let made = |style, at: (i32, i32), size: (i32, i32)| {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                style,
                at.0,
                at.1,
                size.0,
                size.1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let fill = |hwnd: HWND, colour: u32| {
            let mut r = windows::Win32::Foundation::RECT::default();
            GetClientRect(hwnd, &mut r).unwrap();
            let (dc, brush) = (GetDC(Some(hwnd)), CreateSolidBrush(COLORREF(colour)));
            FillRect(dc, &r, brush);
            let _ = DeleteObject(brush.into());
            ReleaseDC(Some(hwnd), dc);
        };
        let behind = made(WS_POPUP, (100, 100), (380, 280));
        let window = made(WS_POPUP | WS_THICKFRAME, (140, 140), (300, 200));
        for hwnd in [behind, window] {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        let black = |corners: Corners| {
            window_look::dress_window(
                window,
                &Saved {
                    corners,
                    ..Saved::default()
                },
            );
            for _ in 0..15 {
                fill(behind, 0);
                fill(window, 0x00FF_FFFF);
                DwmFlush().unwrap();
            }
            let mut r = windows::Win32::Foundation::RECT::default();
            windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
                window,
                windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS,
                std::ptr::from_mut(&mut r).cast(),
                std::mem::size_of_val(&r) as u32,
            )
            .unwrap();
            let screen = GetDC(None);
            let mut count = 0;
            for y in 0..14 {
                for x in 0..14 {
                    count += u32::from(GetPixel(screen, r.left + x, r.top + y).0 == 0);
                }
            }
            ReleaseDC(None, screen);
            count
        };
        let seen = [
            black(Corners::Windows),
            black(Corners::Small),
            black(Corners::Square),
            black(Corners::Windows),
        ];
        let _ = DestroyWindow(window);
        let _ = DestroyWindow(behind);
        eprintln!("behind the corner, round, small, square, round: {seen:?}");
        assert_eq!(seen[2], 0, "square");
        assert!(seen[0] > seen[1] && seen[1] > 0, "{seen:?}");
        assert_eq!(seen[3], seen[0], "Windows' own again");
    }
}

/// Where `node` shows, `part` of the way along it (0 to 1), as a mouse
/// message says it.
fn along(s: &SettingsWindow, node: vanta_ui::layout::NodeId, part: f32) -> isize {
    let r = s
        .view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.node == node)
        .expect("the element is shown")
        .rect;
    let k = s.window().scale();
    let x = ((r.x + r.w * part) * k).round() as i32;
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    ((y as u16 as isize) << 16) | (x as u16 as isize)
}

/// A slider held down shows what it does and writes nothing; let go, it is
/// saved. Before, every step of a drag was written to the settings, and
/// every bar followed it.
#[test]
fn a_slider_is_saved_once_it_is_let_go() {
    use vanta_core::settings::Settings;
    let _only = common::exclusive();
    let data = OwnData::new("sliders");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    type Saved = fn(&Settings) -> u8;
    let sliders: [(&str, Saved); 3] = [
        ("Icon size", |s| s.bar_look.icon),
        ("Time size", |s| s.clock.size),
        ("Temperature size", |s| s.weather.size),
    ];
    for (name, of) in sliders {
        let (node, on) = in_view(&ui, &s, Role::Slider, name);
        assert!(on, "{name} is live");
        let before = of(&data.saved());
        let at = along(&s, node, 0.8);
        send(s.window(), 0x0200, 0, at);
        send(s.window(), 0x0201, 1, at);
        wait(&ui, 100);
        assert_eq!(of(&data.saved()), before, "{name}: not while it is held");
        if name == "Icon size" {
            let shown = vanta::home::aesthetics::preview_look().unwrap();
            assert_ne!(shown.icon, before, "the preview follows it");
        }
        send(s.window(), 0x0202, 0, at);
        wait(&ui, 100);
        assert_ne!(of(&data.saved()), before, "{name}: kept once let go");
    }
    s.window().close();
    wait(&ui, 100);
}

/// The cards and the layout's select show what is in force: a kit put on
/// changes the select, and a look that is no longer the kit's unmarks its
/// card. Before, both kept what they had when the page was made.
#[test]
fn the_cards_and_the_layout_follow_what_is_in_force() {
    use vanta::home::aesthetics_kits as section;
    let _only = common::exclusive();
    let data = OwnData::new("in-force");
    vanta::i18n::set_language("en");
    data.kit("Plain", |_| {});
    let mut first = data.saved();
    first.bar_layout = "split".into();
    vanta_core::settings::persist_settings(&data.0, &first).unwrap();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let layout = || {
        s.view()
            .snapshot()
            .expect("the page is shown")
            .elements
            .into_iter()
            .find(|e| e.access.role == Role::ComboBox && e.access.name == "Layout")
            .and_then(|e| e.access.value)
    };
    assert_eq!(layout().as_deref(), Some("Split"));
    assert!(!section::tiles()[0].chosen(), "the kit is not split");

    press_card(&ui, &s, "Plain");
    // The first fade of a run waits for its surface to be made.
    let dir = data.0.clone();
    let on = move || vanta_core::settings::load_settings(&dir).bar_layout == "windows";
    assert!(ui.run_until(on, Duration::from_secs(3)).unwrap());
    wait(&ui, 100);
    assert_eq!(layout().as_deref(), Some("Windows"), "the select follows");
    assert!(section::tiles()[0].chosen());

    // The line is the kit's: without it, another look is worn.
    let (line, _) = in_view(&ui, &s, Role::Switch, "Line along the edge");
    click_node(&s, line);
    wait(&ui, 100);
    assert!(!section::tiles()[0].chosen(), "no longer the kit");
    click_node(&s, line);
    wait(&ui, 100);
    assert!(section::tiles()[0].chosen(), "the kit again");
    s.window().close();
    wait(&ui, 100);
}

/// Chosen with the VANTA bar off, the taskbar's look, the clock and the
/// weather showed nowhere but in the preview, and nothing said so: they
/// passed for options that do nothing. Each says it now, until the bar is
/// on.
#[test]
fn what_needs_the_bar_says_so_while_it_is_off() {
    use vanta::home::aesthetics_off::{follow, sections};
    let _only = common::exclusive();
    let _data = OwnData::new("bar-off");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let says = || {
        let snapshot = s.view().snapshot().expect("the page is shown");
        let notes = snapshot.elements.iter();
        notes
            .filter(|e| e.access.name.starts_with("The VANTA bar is off"))
            .count()
    };
    assert!(!vanta::home::bar::on());
    assert_eq!(sections(), [true, true, true], "taskbar, clock, weather");
    assert!(says() >= 1, "and it is read out");
    let button = in_view(&ui, &s, Role::Button, "Turn on the VANTA bar");
    assert!(button.1, "with the way to turn it on beside it");

    // The clock without the bar shows: its note goes, the others stay.
    let free = vanta_core::clock::Clock {
        free: true,
        ..Default::default()
    };
    let seen = vanta::home::clock::as_if(&free, || {
        follow();
        vanta::home::clock_free::wanted()
    });
    wait(&ui, 50);
    assert_eq!(sections(), [true, !seen, true]);
    follow();
    wait(&ui, 50);
    assert_eq!(sections(), [true, true, true]);
    s.window().close();
    wait(&ui, 100);
}

/// The preview and the rows for a floating bar follow the Floating switch
/// and the edge. Before, both stayed as they were until the look changed.
#[test]
fn the_preview_follows_the_bars_layout() {
    let _only = common::exclusive();
    let _data = OwnData::new("layout");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let shown = || vanta::home::aesthetics::preview().unwrap().layout();
    let live = || in_view(&ui, &s, Role::Slider, "Round corners").1;
    assert!(!shown().floating && !shown().top);
    assert!(!live(), "only while the bar floats");

    let (floating, _) = in_view(&ui, &s, Role::Switch, "Floating");
    click_node(&s, floating);
    wait(&ui, 100);
    assert!(shown().floating, "the preview's bar floats");
    assert!(live());

    let (top, _) = in_view(&ui, &s, Role::RadioButton, "Top");
    click_node(&s, top);
    wait(&ui, 100);
    assert!(shown().top, "and is at the top");

    // What the edit mode drops.
    use vanta::home::bar_layout::{Element, Zones};
    let zones = Zones::new(vec![Element::Clock], vec![Element::Apps], vec![]);
    vanta::home::bar::save_zones(&zones);
    assert_eq!(shown().saved, zones.to_saved());
    s.window().close();
    wait(&ui, 100);
}

/// A calendar's link is kept when its field is left, not only on Enter;
/// not at each letter.
#[test]
fn a_calendars_link_is_kept_when_its_field_is_left() {
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    let _data = OwnData::new("calendar-link");
    vanta::i18n::set_language("en");
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::Calendar];
    w.calendar = String::new();
    vanta::widgets::save(&w);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let (field, on) = in_view(&ui, &s, Role::Edit, "Calendar file or link");
    assert!(on, "the piece is on");
    s.window().focus(Some(field), Some(false));
    type_into(s.window(), "C:/none/mine.ics");
    wait(&ui, 50);
    assert_eq!(vanta::widgets::current().calendar, "", "not at each letter");
    s.window().focus(None, Some(false));
    wait(&ui, 50);
    assert_eq!(vanta::widgets::current().calendar, "C:/none/mine.ics");
    s.window().close();
    wait(&ui, 100);
    w.on = false;
    vanta::widgets::save(&w);
}

/// "Forget" takes the days an earlier run counted too, with the piece off.
#[test]
fn what_an_earlier_run_counted_is_forgotten_too() {
    use vanta::widgets::watch;
    let _only = common::exclusive();
    let data = OwnData::new("counted");
    assert!(watch::empty());
    let file = data.0.join("screen-time.json");
    std::fs::write(&file, "[]").unwrap();
    assert!(!watch::empty(), "an earlier run left it");
    watch::clear();
    assert!(!file.exists());
    assert!(watch::empty());
}

#[test]
fn the_mouse_hook_is_held_only_while_a_choice_needs_it() {
    use vanta::home::mouse::{self, Wants};
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let double = Wants {
        desktop_double: true,
        ..Wants::default()
    };
    let drag = Wants {
        alt_drag: true,
        ..Wants::default()
    };
    // The hook has a thread of its own, which wakes nothing here: it is
    // looked at again and again, as long as a busy PC may take.
    let comes_to = |held: bool| {
        (0..200).any(|_| {
            mouse::held() == held || {
                ui.run_until(|| false, Duration::from_millis(50)).unwrap();
                false
            }
        })
    };
    // Each choice, and from one to another; nothing the hook answers to is
    // pressed here.
    for wants in [double, drag] {
        mouse::follow(wants);
        // A game in front would take it away; nothing on this screen is one.
        assert!(comes_to(true), "held while on");
    }
    mouse::follow(Wants::default());
    assert!(comes_to(false), "let go when off");
}

/// Sends `msg` to `window` as Windows would.
fn send(window: &Window, msg: u32, w: usize, l: isize) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    // A key that closed it has nothing to come up in.
    let Some(hwnd) = window.hwnd() else {
        return;
    };
    // SAFETY: a message to a live window of this thread.
    unsafe {
        SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l)));
    }
}

/// Types `text` into what has the keys in `window`.
fn type_into(window: &Window, text: &str) {
    for c in text.encode_utf16() {
        send(window, 0x0102, usize::from(c), 1);
    }
}

/// A key pressed and let go in `window`.
fn key(window: &Window, vk: u16) {
    send(window, 0x0100, usize::from(vk), 1);
    send(window, 0x0101, usize::from(vk), 0xC000_0001_u32 as isize);
}

/// Whether the panel shows a line reading `text`.
fn panel_says(text: &str) -> bool {
    vanta::home::widgets_panel::snapshot()
        .is_some_and(|s| s.elements.iter().any(|e| e.access.name == text))
}

#[test]
fn the_widgets_panel_opens_at_the_far_edge_with_its_pieces() {
    use vanta::home::widgets_panel as panel;
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("panel");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::Search, Kind::World, Kind::Timer, Kind::Notes];
    w.cities = vec!["London".into()];
    w.notes = "first line\nsecond line".into();
    vanta::widgets::save(&w);
    panel::toggle();
    assert!(panel::is_open());
    let window = panel::window().unwrap();
    settle(&ui);
    assert_eq!(
        panel::cards(),
        [
            "Search and calculator",
            "World clocks",
            "Focus timer and stopwatch",
            "Quick notes"
        ]
    );
    // At the main screen's far edge, 12 DIP in, as tall as its work area.
    let (x, y) = window.position().unwrap();
    let s = window.scale();
    let (w_dip, h_dip) = window.size();
    let (work, _) = common::offscreen_work();
    let edge = (12.0 * s).round() as i32;
    assert_eq!(x + (w_dip * s).round() as i32, work.right - edge);
    assert_eq!(y, work.top + edge);
    assert!(((y as f32 + h_dip * s) - (work.bottom - edge) as f32).abs() <= 1.0);
    // The search takes the keys: a sum is worked out, Escape empties it,
    // and a second Escape closes the panel.
    type_into(&window, "12*3+6");
    wait(&ui, 100);
    assert!(panel_says("\u{200e}= 42"), "the sum shows");
    key(&window, 0x1B);
    wait(&ui, 50);
    assert!(panel::is_open(), "Escape first empties the search");
    assert!(!panel_says("\u{200e}= 42"));
    key(&window, 0x1B);
    wait(&ui, 50);
    assert!(!panel::is_open(), "a second Escape closes it");
    // Where Windows reads right to left the bar ends at the left, and the
    // panel opens there, in whichever language VANTA is.
    vanta::i18n::pretend_windows_reads(Some(true));
    panel::toggle();
    let (x, _) = panel::window().unwrap().position().unwrap();
    assert_eq!(x, work.left + edge);
    panel::toggle();
}

/// On a PC with neither Wi-Fi nor Bluetooth their card was there, with
/// nothing in it.
#[test]
fn the_radios_card_is_only_where_there_is_a_radio() {
    use vanta::home::widgets_panel as panel;
    use vanta::widgets::radios::{self, Radios};
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("panel-radios");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::World, Kind::Toggles];
    vanta::widgets::save(&w);
    let none = Radios {
        known: true,
        ..Radios::default()
    };
    let shows = |cards: &[&str]| {
        let shown = || panel::cards() == cards;
        ui.run_until(shown, Duration::from_secs(5)).unwrap()
    };
    radios::pretend(Some(none));
    panel::toggle();
    assert!(shows(&["World clocks"]), "{:?}", panel::cards());
    panel::toggle();
    // The first one's window goes in its turn.
    wait(&ui, 300);
    // A Bluetooth adapter is plugged in: the next time it opens.
    radios::pretend(Some(Radios {
        bluetooth: Some(true),
        ..none
    }));
    panel::toggle();
    let both = ["Wi-Fi and Bluetooth", "World clocks"];
    assert!(shows(&both), "{:?}", panel::cards());
    assert!(panel_says("Bluetooth") && !panel_says("Wi-Fi"));
    panel::toggle();
    radios::pretend(None);
}

#[test]
fn the_panels_timer_is_the_islands_and_its_notes_are_kept() {
    use vanta::home::{island, widgets_panel as panel};
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("panel-timer");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::Timer, Kind::Notes];
    w.notes = String::new();
    vanta::widgets::save(&w);
    island::shared().timer().stop();
    panel::toggle();
    let window = panel::window().unwrap();
    settle(&ui);
    // Start: the island's own timer runs.
    let snapshot = panel::snapshot().unwrap();
    let r = snapshot
        .elements
        .iter()
        .find(|e| e.access.name == "Start" && e.access.role == Role::Button)
        .expect("the timer's Start")
        .rect;
    let at = (((r.y + r.h / 2.0) * window.scale()) as isize) << 16
        | ((r.x + r.w / 2.0) * window.scale()) as isize;
    send(&window, 0x0200, 0, at);
    send(&window, 0x0201, 1, at);
    send(&window, 0x0202, 0, at);
    wait(&ui, 100);
    assert!(
        island::shared().timer().running(),
        "the island's timer runs"
    );
    island::shared().timer().stop();
    island::timer_changed();
    // The notes: typed lines are written as the panel closes.
    let notes = panel::snapshot()
        .unwrap()
        .elements
        .iter()
        .find(|e| e.access.name == "Quick notes" && e.access.role == Role::Edit)
        .expect("the notes")
        .access
        .node;
    window.focus(Some(notes), Some(false));
    type_into(&window, "milk");
    key(&window, 0x0D);
    type_into(&window, "eggs");
    panel::toggle();
    assert!(!panel::is_open());
    assert_eq!(vanta::widgets::current().notes, "milk\neggs");
}

#[test]
fn the_explorer_styling_is_off_by_default_and_hands_over_only_explorers_looks() {
    use vanta::shell_mods::{self, Mods};
    let _only = common::exclusive();
    let data = OwnData::new("explorer");
    vanta::i18n::set_language("en");
    // Nothing reaches this PC's Explorer: what would is kept here.
    shell_mods::record_handed();
    // A file 0.1.0 wrote: a Start look and taskbar add-ons, no switch.
    std::fs::write(
        data.0.join("shell-mods.json"),
        r#"{"start_theme":"glass","hide_start":true,"clock_style":"bold"}"#,
    )
    .unwrap();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    choose(&s, "Advanced");
    settle(&ui);
    if let Err(why) = shell_mods::explorer_offered() {
        // Not on this Windows: the section says why, and has no switch.
        let snapshot = s.view().snapshot().unwrap();
        assert!(
            !snapshot
                .elements
                .iter()
                .any(|e| e.access.name == "Experimental Explorer styling"),
            "{why:?}: nothing to switch on"
        );
        return;
    }
    let (switch, _) = in_view(&ui, &s, Role::Switch, "Experimental Explorer styling");
    let checked = |name: &str| {
        let snapshot = s.view().snapshot().unwrap();
        snapshot
            .elements
            .iter()
            .find(|e| e.access.role == Role::Switch && e.access.name == name)
            .and_then(|e| e.access.checked)
    };
    assert_eq!(
        checked("Experimental Explorer styling"),
        Some(vanta_ui::widgets::Checked::Off),
        "off by default"
    );
    let (_, start_on) = in_view(&ui, &s, Role::ComboBox, "Start menu");
    assert!(!start_on, "the looks are greyed while it is off");
    assert!(
        shell_mods::handed().is_empty(),
        "nothing handed to Explorer"
    );

    // On: Explorer's own looks only, never the taskbar's add-ons.
    click_node(&s, switch);
    settle(&ui);
    assert!(shell_mods::load().experimental, "saved");
    let expected = Mods {
        start_theme: "glass".into(),
        experimental: true,
        ..Mods::default()
    };
    assert_eq!(shell_mods::handed(), std::slice::from_ref(&expected));
    let (_, start_on) = in_view(&ui, &s, Role::ComboBox, "Start menu");
    assert!(start_on, "the looks can be chosen");
    let (_, glass_on) = in_view(&ui, &s, Role::Switch, "Bright edge");
    assert!(glass_on, "the Start menu's glass can be changed");
    assert!(
        shell_mods::load().hide_start,
        "the old choice is kept, not used"
    );

    // Off again: Windows' own looks are handed back.
    let (switch, _) = in_view(&ui, &s, Role::Switch, "Experimental Explorer styling");
    click_node(&s, switch);
    settle(&ui);
    assert_eq!(shell_mods::handed(), [expected, Mods::default()]);
    assert!(!shell_mods::load().experimental);

    // The breaker trips while the page shows: its switch is greyed and the
    // note says why, at once.
    for _ in 0..2 {
        vanta::shell_guard::loaded(1);
        vanta::shell_guard::gone();
    }
    assert!(vanta::shell_guard::tripped());
    vanta::home::aesthetics_advanced::stopped();
    vanta::home::aesthetics_advanced::arrived();
    settle(&ui);
    let (_, live) = in_view(&ui, &s, Role::Switch, "Experimental Explorer styling");
    vanta::shell_guard::retry();
    assert!(!live, "stopped by the breaker");
    s.window().close();
}

#[test]
fn the_panels_radio_switches_show_what_windows_says() {
    use vanta::home::widgets_panel as panel;
    use vanta::widgets::radios::{self, Kind as Radio};
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("panel-radios");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::Toggles];
    vanta::widgets::save(&w);
    panel::toggle();
    // Windows is asked as it opens; the switches show its answer.
    let switch = |name: &str| {
        panel::snapshot().and_then(|s| {
            s.elements
                .iter()
                .find(|e| e.access.role == Role::Switch && e.access.name == name)
                .map(|e| (e.access.enabled, e.access.checked))
        })
    };
    ui.run_until(|| radios::last().known, Duration::from_secs(10))
        .unwrap();
    wait(&ui, 200);
    let now = radios::last();
    for (kind, name) in [(Radio::WiFi, "Wi-Fi"), (Radio::Bluetooth, "Bluetooth")] {
        match now.of(kind) {
            // None here: no line for it.
            None => assert_eq!(switch(name), None, "{name}"),
            Some(on) => {
                let checked = if on {
                    vanta_ui::widgets::Checked::On
                } else {
                    vanta_ui::widgets::Checked::Off
                };
                assert_eq!(switch(name), Some((true, Some(checked))), "{name}");
            }
        }
    }
    panel::toggle();
    assert!(!panel::is_open());
}

#[test]
fn the_panels_head_lies_on_the_chosen_theme() {
    use vanta::home::widgets_panel as panel;
    use vanta::widgets::Kind;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let data = OwnData::new("panel-theme");
    samples::theme(&data.0, "ember");
    let id = "ember".to_owned();
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = vec![Kind::Timer];
    vanta::widgets::save(&w);
    for current in [Some(id), None] {
        let mut s = data.saved();
        s.themes.current.clone_from(&current);
        vanta_core::settings::persist_settings(&data.0, &s).unwrap();
        panel::toggle();
        settle(&ui);
        assert_eq!(panel::head_themed(), current.is_some(), "{current:?}");
        // The head is the same either way.
        assert_eq!(panel::cards(), ["Focus timer and stopwatch"]);
        assert!(panel_says("Widgets") && panel_says("Close"));
        panel::toggle();
        assert!(!panel::is_open());
    }
}

/// The widgets panel with every piece offered, dark and light, English
/// and Arabic: its top (`panel-<look>`), scrolled down three times (`panel2-`
/// to `panel4-`), and its top over Ember (`panel-ember-<look>`). On this
/// screen, at its far edge. `VANTA_SHOTS=<folder> cargo test -p vanta
/// --test aesthetics widgets_panel_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn widgets_panel_shots() {
    use vanta::home::widgets_panel as panel;
    use vanta::widgets::Kind;
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let data = OwnData::new("panel-shots");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut w = vanta::widgets::current();
    w.on = true;
    w.pieces = Kind::ALL
        .into_iter()
        .filter(|k| vanta::home::aesthetics_widgets::offered(*k))
        .collect();
    w.cities = vec!["Makkah".into(), "London".into(), "New York".into()];
    w.notes = "Pick up the parcel\nCall back after 6".into();
    vanta::widgets::save(&w);
    samples::theme(&data.0, "ember");
    let ember = Some("ember".to_owned());
    let shot = |name: &str| {
        let window = panel::window().unwrap();
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
    };
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        panel::picture_in(Some(theme));
        for themed in [None, ember.clone()] {
            let mut s = data.saved();
            s.themes.current.clone_from(&themed);
            vanta_core::settings::persist_settings(&data.0, &s).unwrap();
            panel::toggle();
            settle(&ui);
            wait(&ui, 400);
            if themed.is_some() {
                shot(&format!("panel-ember-{look}"));
            } else {
                shot(&format!("panel-{look}"));
                let window = panel::window().unwrap();
                // The wheel's point is one of the screen's.
                let (x, y) = window.position().unwrap();
                let (wd, hd) = window.size();
                let k = window.scale();
                let sx = x + (wd / 2.0 * k) as i32;
                let sy = y + (hd / 2.0 * k) as i32;
                let at = ((sy as u16 as isize) << 16) | (sx as u16 as isize);
                for page in 2..=4 {
                    // Wheel notches down, over the middle.
                    for _ in 0..6 {
                        send(&window, 0x020A, (-120_i32 as u32 as usize) << 16, at);
                    }
                    settle(&ui);
                    wait(&ui, 300);
                    shot(&format!("panel{page}-{look}"));
                }
            }
            panel::toggle();
            wait(&ui, 100);
        }
    }
    panel::picture_in(None);
}

#[test]
fn a_white_swatch_shows_its_edge_on_a_light_card() {
    let _only = common::exclusive();
    let _data = OwnData::new("swatch");
    vanta::i18n::set_language("en");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Light, Direction::Ltr);
    // A white swatch of a row that is offered: a row not offered for the
    // chosen fill is dimmed, its edge with it.
    let node = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .into_iter()
        .find(|e| {
            e.access.role == Role::RadioButton && e.access.name == "White" && e.access.enabled
        })
        .expect("an offered white swatch")
        .access
        .node;
    into_view(&ui, &s, node);
    // Where the window shows it (scrolled into view).
    let r = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .into_iter()
        .find(|e| e.access.node == node)
        .unwrap()
        .rect;
    let k = s.window().scale();
    // Across its middle, from the card beside it into the swatch: the
    // edge is the darkest there is. Looked at again while the window may
    // still show the frame from before the scroll.
    let darkest = || {
        let image = common::capture(s.window().hwnd().unwrap(), true).unwrap();
        let y = ((r.y + r.h / 2.0) * k) as i32;
        (((r.x - 4.0) * k) as i32..((r.x + r.w + 4.0) * k) as i32)
            .map(|x| {
                let [b, g, red, _] = image.at(x, y);
                b.min(g).min(red)
            })
            .min()
            .unwrap()
    };
    let mut seen = darkest();
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while seen > 232 && std::time::Instant::now() < until {
        wait(&ui, 100);
        seen = darkest();
    }
    // A card's own edge (6 % black) left it at 240 and over: as faint as
    // the card's; an input's (12 %) stands out.
    assert!(seen <= 232, "the white swatch's edge is {seen}");
    s.window().close();
}

/// `07` P0: with the overlay on the side the widgets panel opens on, the
/// panel's row says so under it, naming the overlay and why, and its
/// switch reads it. Moved away, the note goes. The table reaches an
/// option's row as Fix does.
#[test]
fn a_row_in_conflict_says_so_under_it() {
    use vanta_core::conflicts::Feature;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let data = OwnData::new("conflicts");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    vanta::widgets::save(&w);
    let mut saved = data.saved();
    saved.overlay_enabled = true;
    saved.overlay.in_games_only = false;
    // A template that may stand at the side.
    saved.overlay.template = vanta_core::overlay::Template::Minimal;
    saved.overlay.place = vanta_core::overlay::Place::Right;
    saved.overlay.monitor = 0;
    vanta_core::settings::persist_settings(&data.0, &saved).unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let says = "Conflicts with “The overlay's place”. The overlay stands on the side the \
                widgets panel opens on and covers part of it. Move the overlay.";
    let note = || {
        vanta::home::conflicts::notes()
            .into_iter()
            .find(|(f, _)| *f == Feature::WidgetsPanel)
            .and_then(|(_, n)| n)
    };
    let until = |done: &dyn Fn() -> bool| ui.run_until(done, Duration::from_secs(3)).unwrap();
    assert!(until(&|| note().as_deref() == Some(says)), "{:?}", note());
    settle(&ui);
    let snapshot = s.view().snapshot().expect("the page is shown");
    assert!(
        snapshot
            .elements
            .iter()
            .any(|e| e.access.role == Role::Switch && e.access.description.ends_with(says)),
        "the panel's switch reads the note"
    );
    // The rows the table watches say nothing else.
    for (f, n) in vanta::home::conflicts::notes() {
        assert!(f == Feature::WidgetsPanel || n.is_none(), "{f:?}: {n:?}");
    }
    // The overlay moved to the other side: the note goes.
    saved.overlay.place = vanta_core::overlay::Place::Left;
    vanta_core::settings::persist_settings(&data.0, &saved).unwrap();
    vanta::home::conflicts::changed();
    assert!(until(&|| note().is_none()), "{:?}", note());
    // Reached as Fix does: the page scrolls to the row and its switch
    // takes the focus.
    scroll(&s).scroll_to((0.0, 0.0), false);
    settle(&ui);
    let switch = s
        .with_index(|index| {
            index
                .named("Widgets panel", "Aesthetics")
                .and_then(|i| index.get(i))
                .and_then(|o| o.at.control)
        })
        .expect("the panel's switch is in the index");
    vanta::home::conflicts::reach("Aesthetics", "Widgets panel");
    let window = s.window().clone();
    assert!(until(&|| window.focused() == Some(switch)));
    assert!(
        until(&|| scroll(&s).state().offset.1 > 100.0),
        "the page scrolled to it"
    );
    let mut off = vanta::widgets::current();
    off.on = false;
    vanta::widgets::save(&off);
    s.window().close();
}

/// The table is asked while a page with its rows shows, and when one is
/// turned to; a page without costs nothing (it was asked every five seconds
/// on every page: half of what the open Overview took).
#[test]
fn only_a_page_with_such_rows_asks_the_table() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("conflicts-asked");
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let checks = vanta::home::conflicts::checks;
    let more = |than: u64, within: u64| {
        ui.run_until(|| checks() > than, Duration::from_secs(within))
            .unwrap()
    };
    assert!(more(checks(), 8), "every few seconds on the page itself");
    s.show_page(pages::overview()).unwrap();
    settle(&ui);
    let before = checks();
    assert!(!more(before, 7), "nothing on the Overview");
    s.show_page(pages::aesthetics()).unwrap();
    assert!(checks() > before, "at once when it is turned to");
    s.window().close();
}

/// `07` P9: with the Overlay page there too, the panel's note has its Fix,
/// which leads to where the overlay's place is chosen; the same note under
/// that row leads back. The overlay moved away there, both notes go.
#[test]
fn a_fix_leads_to_the_overlays_place_and_back() {
    use vanta_core::conflicts::Feature;
    use vanta_core::overlay::{Place as At, Template};
    const VK_RETURN: u16 = 0x0D;
    const VK_HOME: u16 = 0x24;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let data = OwnData::new("overlay-place");
    let ui = Ui::new().unwrap();
    let mut w = vanta::widgets::current();
    w.on = true;
    vanta::widgets::save(&w);
    let mut saved = data.saved();
    saved.overlay_enabled = true;
    saved.overlay.in_games_only = false;
    saved.overlay.template = Template::Minimal;
    saved.overlay.place = At::Right;
    vanta_core::settings::persist_settings(&data.0, &saved).unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: pages::aesthetics(),
            collapsed: false,
        },
        Rc::new(|b, making, index| {
            vanta::home::aesthetics::content()(b, making, index)?;
            vanta::home::overlay_page::content()(b, making, index)
        }),
    )
    .unwrap();
    s.window().show(false);
    let until = |done: &dyn Fn() -> bool| ui.run_until(done, Duration::from_secs(5)).unwrap();
    let noted = |of: Feature| {
        vanta::home::conflicts::notes()
            .iter()
            .any(|(f, n)| *f == of && n.is_some())
    };
    let named = |role: Role, name: &str| {
        s.view().snapshot().and_then(|snap| {
            snap.elements
                .iter()
                .find(|e| e.access.role == role && e.access.name == name)
                .map(|e| e.access.clone())
        })
    };
    let press = |role: Role, name: &str, vk: u16| {
        assert!(until(&|| named(role, name).is_some()), "no {name}");
        let node = named(role, name).unwrap().node;
        s.window().focus(Some(node), Some(true));
        key(s.window(), vk);
    };
    assert!(until(&|| noted(Feature::WidgetsPanel)));
    settle(&ui);
    press(Role::Button, "Fix, Widgets panel", VK_RETURN);
    assert!(until(&|| s.place().page == pages::overlay()));
    let window = s.window().clone();
    let middle = || named(Role::RadioButton, "Middle").map(|a| a.node);
    assert!(until(&|| middle().is_some() && window.focused() == middle()));
    assert!(until(&|| noted(Feature::OverlayPlace)));
    settle(&ui);
    // Back to the panel, by the same note under the overlay's place.
    press(Role::Button, "Fix, Height", VK_RETURN);
    assert!(until(&|| s.place().page == pages::aesthetics()));
    vanta::home::conflicts::reach("Overlay", "Height");
    assert!(until(&|| middle().is_some() && window.focused() == middle()));
    // Moved to the other side.
    press(Role::RadioButton, "Right", VK_HOME);
    assert_eq!(data.saved().overlay.place, At::Left);
    assert!(until(&|| {
        !noted(Feature::OverlayPlace) && !noted(Feature::WidgetsPanel)
    }));
    let mut off = vanta::widgets::current();
    off.on = false;
    vanta::widgets::save(&off);
    s.window().close();
}

/// A Fix leads to a row on a page the window has not made yet: the page is
/// made and shown, and the row's switch has the focus.
#[test]
fn a_fix_reaches_a_page_not_made_yet() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _data = OwnData::new("reach");
    let ui = Ui::new().unwrap();
    let s = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place::default(),
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    s.window().show(false);
    assert_eq!(s.made(), vec![pages::overview()]);
    vanta::home::conflicts::reach("Aesthetics", "Widgets panel");
    assert_eq!(s.place().page, pages::aesthetics());
    let window = s.window().clone();
    let there = || {
        let row = s.with_index(|index| {
            let i = index.named("Widgets panel", "Aesthetics")?;
            index.get(i)?.at.control
        });
        row.is_some() && window.focused() == row
    };
    assert!(ui.run_until(there, Duration::from_secs(5)).unwrap());
    // The page scrolls to it once it is laid out, and stays there.
    let scrolled = || scroll(&s).state().offset.1 > 100.0;
    assert!(ui.run_until(scrolled, Duration::from_secs(5)).unwrap());
    settle(&ui);
    assert!(scrolled());
    s.window().close();
}

/// `07` P0's note on a real row: the overlay on the widgets panel's side,
/// the Widgets section scrolled to, dark and light, English and Arabic
/// (`conflict-<look>`). `VANTA_SHOTS=<folder> cargo test -p vanta --test
/// aesthetics conflict_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn conflict_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let data = OwnData::new("conflict-shots");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut w = vanta::widgets::current();
    w.on = true;
    vanta::widgets::save(&w);
    let mut saved = data.saved();
    saved.overlay_enabled = true;
    saved.overlay.in_games_only = false;
    saved.overlay.template = vanta_core::overlay::Template::Minimal;
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        // The panel opens at the far edge: right in English, left in
        // Arabic.
        saved.overlay.place = if arabic {
            vanta_core::overlay::Place::Left
        } else {
            vanta_core::overlay::Place::Right
        };
        vanta_core::settings::persist_settings(&data.0, &saved).unwrap();
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        wait(&ui, 300);
        choose(&s, vanta::i18n::tr("Widgets"));
        settle(&ui);
        wait(&ui, 400);
        write_window(s.window(), &dir, &format!("conflict-{look}"));
        s.window().close();
        wait(&ui, 100);
    }
    vanta::i18n::set_language("en");
    let mut off = vanta::widgets::current();
    off.on = false;
    vanta::widgets::save(&off);
    ui.motion().force_reduced(None);
}
