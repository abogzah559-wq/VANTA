//! The Desktop page (`07` P3.1, P3.6) with screens, a background and a
//! desktop given in place of Windows' ([`vanta::home::desktop::use_windows`],
//! [`vanta::home::clean_desktop::use_windows`]): nothing here reads or
//! changes Windows' background or desktop (the lab VM's run does). Windows
//! of their own, off the screen; a data folder of the test's own.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::clean_desktop::{self, Gave, Now};
use vanta::home::desktop::{self, Given};
use vanta::home::desktop_engine;
use vanta::home::pages;
use vanta::home::settings::{Place, SettingsWindow};
use vanta::i18n::tr;
use vanta_core::desktop::{Facts, Source};
use vanta_core::desktop_background::{DesktopBackground, Fit, Screen, ScreenPicture};
use vanta_core::ledger::{Album, Value};
use vanta_core::wallpaper_engine::Wallpaper;
use vanta_ui::clip;
use vanta_ui::layout::{Direction, NodeId};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Role, Widget};

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// A data folder of the test's own with two pictures, `VANTA_DATA_DIR`
/// while it lives, and Windows given in place of the real one.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    red: String,
    blue: String,
    own: String,
    /// What the page is given in place of Windows.
    given: Given,
}

const LEFT: &str = r"\\?\DISPLAY#LEFT#1";
const RIGHT: &str = r"\\?\DISPLAY#RIGHT#2";

impl Lab {
    fn new(what: &str, screens: usize) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-desktop-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let picture = |name: &str, rgb: [u8; 3]| {
            let path = dir.join(name);
            image::RgbImage::from_pixel(64, 36, image::Rgb(rgb))
                .save(&path)
                .unwrap();
            path.display().to_string()
        };
        let (red, blue, own) = (
            picture("red.png", [220, 40, 40]),
            picture("blue.png", [40, 60, 220]),
            picture("own.png", [40, 200, 90]),
        );
        let all = [
            Screen {
                id: LEFT.into(),
                rect: [0, 0, 1920, 1080],
            },
            Screen {
                id: RIGHT.into(),
                rect: [1920, 0, 3840, 1080],
            },
        ];
        let screens: Vec<Screen> = all.into_iter().take(screens).collect();
        let given = Given {
            shows: Some(Value::Desktop {
                pictures: screens
                    .iter()
                    .map(|s| (s.id.clone(), own.clone()))
                    .collect(),
                fit: Fit::Fill.position(),
                slideshow: None,
                spotlight: false,
            }),
            screens,
            recent: vec![red.clone(), blue.clone()],
            ..Given::default()
        };
        desktop::use_windows(Some(given.clone()));
        // No Wallpaper Engine library of this PC's.
        desktop_engine::use_library(Some((Vec::new(), false)));
        clean_desktop::use_windows(Some(Now {
            icons: true,
            arrows: true,
            names: Some(true),
        }));
        Lab {
            dir,
            before,
            red,
            blue,
            own,
            given,
        }
    }

    /// Gives the page what `change` makes of the first given.
    fn give(&self, change: impl FnOnce(&mut Given)) {
        let mut given = self.given.clone();
        change(&mut given);
        desktop::use_windows(Some(given));
    }

    fn saved(&self) -> vanta_core::settings::Settings {
        vanta_core::settings::load_settings(&self.dir)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        desktop::use_windows(None);
        desktop_engine::use_library(None);
        clean_desktop::use_windows(None);
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The Desktop page in a window of its own, off the screen, its preview
/// drawn.
fn page(ui: &Rc<Ui>, direction: Direction, scale: f32) -> SettingsWindow {
    let s = open(ui, direction, scale);
    drawn(ui);
    s
}

/// [`page`], whether or not there is a picture to draw in its preview.
fn open(ui: &Rc<Ui>, direction: Direction, scale: f32) -> SettingsWindow {
    let s = SettingsWindow::at_scale(
        ui,
        Theme::Dark,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::desktop(),
            collapsed: false,
        },
        desktop::content(),
        scale,
    )
    .unwrap();
    s.window().show(false);
    settle(ui);
    s
}

/// Waits until every screen of the preview shows a picture.
fn drawn(ui: &Rc<Ui>) {
    ui.run_until(
        || {
            let p = desktop::preview();
            !p.is_empty()
                && p.iter()
                    .all(|(_, px)| px.bgra.chunks(4).any(|c| c[..3] != [0, 0, 0]))
        },
        Duration::from_secs(10),
    )
    .unwrap();
    settle(ui);
}

fn node(s: &SettingsWindow, role: Role, name: &str) -> NodeId {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.role == role && e.access.name == name)
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        .access
        .node
}

fn has(s: &SettingsWindow, role: Role, name: &str) -> bool {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .iter()
        .any(|e| e.access.role == role && e.access.name == name)
}

/// Scrolls the page until `node` is in view.
///
/// A page made again meanwhile (a thread's answer came) has another of the
/// same role and name in its place: that one is followed, and given back.
fn into_view(ui: &Rc<Ui>, s: &SettingsWindow, mut node: NodeId) -> NodeId {
    let elements = || s.view().snapshot().expect("the page is shown").elements;
    let first = (elements().into_iter())
        .find(|e| e.access.node == node)
        .expect("the element is on the page")
        .access;
    for _ in 0..30 {
        let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
        let all = elements();
        let it = (all.iter().find(|e| e.access.node == node))
            .or_else(|| {
                all.iter()
                    .find(|e| e.access.role == first.role && e.access.name == first.name)
            })
            .expect("the element is on the page");
        node = it.access.node;
        let r = it.rect;
        let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
        if r.y >= area.y && r.y + r.h <= area.y + area.h {
            return node;
        }
        let offset = scroll.state().offset.1;
        scroll.scroll_to((0.0, (offset + r.y - area.y - 120.0).max(0.0)), false);
        settle(ui);
        wait(ui, 100);
    }
    node
}

/// A click in the middle of `node`, where the window shows it.
fn click_node(s: &SettingsWindow, node: NodeId) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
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

/// Waits for the change started to be made and the window built again.
fn done(ui: &Rc<Ui>) {
    wait(ui, 100);
    ui.run_until(|| !desktop::busy(), Duration::from_secs(10))
        .unwrap();
    wait(ui, 300);
    settle(ui);
}

/// Clicks the element `name` of `role`, brought into view first.
fn click(ui: &Rc<Ui>, s: &SettingsWindow, role: Role, name: &str) {
    let n = into_view(ui, s, node(s, role, name));
    click_node(s, n);
    done(ui);
}

/// The control `name` of `role`, focused, takes the key `vk`.
fn press(ui: &Rc<Ui>, s: &SettingsWindow, role: Role, name: &str, vk: u16) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let n = into_view(ui, s, node(s, role, name));
    let window = s.window().clone();
    window.focus(Some(n), Some(true));
    let hwnd = window.hwnd().unwrap();
    for (msg, l) in [(WM_KEYDOWN, 1), (WM_KEYUP, 1 | (3 << 30))] {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(usize::from(vk))), Some(LPARAM(l))) };
    }
    done(ui);
}

/// The source "Video": one up from the last, Wallpaper Engine.
fn to_video(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    press(ui, s, Role::ComboBox, name, VK_END);
    press(ui, s, Role::ComboBox, name, VK_UP);
}

const VK_DOWN: u16 = 0x28;
const VK_UP: u16 = 0x26;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;

/// A video Windows itself carries (its first start's), read only.
const WINDOWS_VIDEO: &str = r"C:\Windows\SystemApps\Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy\media\oobe-intro.mp4";

fn video_choice(path: &str) -> DesktopBackground {
    DesktopBackground {
        path: path.to_owned(),
        fit: Fit::Fill,
        screens: Vec::new(),
        view: None,
        views: Vec::new(),
    }
}

/// `left` on the left screen and `right` on the right one.
fn one_each(left: &str, right: &str) -> DesktopBackground {
    DesktopBackground {
        screens: [(LEFT, left), (RIGHT, right)]
            .map(|(screen, path)| ScreenPicture {
                screen: screen.to_owned(),
                path: path.to_owned(),
            })
            .into(),
        ..video_choice(left)
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// What the page gave Windows last: each screen's file.
fn last_given() -> Vec<(String, String)> {
    match desktop::gave().last() {
        Some(Value::Desktop { pictures, .. }) => pictures.clone(),
        other => panic!("no pictures given: {other:?}"),
    }
}

#[test]
fn a_recent_picture_goes_on_every_screen_and_put_back_forgets_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("recent", 2);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(has(&s, Role::ComboBox, "Personalize your background"));
    assert!(
        !has(&s, Role::Slider, "Dim"),
        "nothing of VANTA's chosen: nothing to adjust"
    );
    assert!(has(&s, Role::Button, tr("Put back")), "the way back");
    assert!(
        has(&s, Role::ComboBox, "Screens"),
        "two screens: how they share"
    );
    // Nothing given to Windows until a choice is made.
    assert!(desktop::gave().is_empty());
    assert!(
        !has_enabled(&s, "Put back"),
        "nothing of VANTA's to put back"
    );

    click(&ui, &s, Role::Button, &file_name(&lab.blue));
    assert_eq!(
        last_given(),
        [
            (LEFT.to_owned(), lab.blue.clone()),
            (RIGHT.to_owned(), lab.blue.clone())
        ],
        "the same picture on every screen, as it is"
    );
    let saved = lab.saved();
    assert_eq!(vanta_core::desktop::source(&saved), Some(Source::Picture));
    assert_eq!(saved.desktop_background.as_ref().unwrap().path, lab.blue);
    assert!(has(&s, Role::Slider, "Dim"), "the adjustments");
    drawn(&ui);
    // The preview shows it: blue on both screens.
    for (_, px) in desktop::preview() {
        let mid = ((px.height / 2) * px.width + px.width / 2) as usize * 4;
        assert!(
            px.bgra[mid] > 150 && px.bgra[mid + 2] < 90,
            "{:?}",
            &px.bgra[mid..mid + 4]
        );
    }

    assert!(has_enabled(&s, "Put back"));
    click(&ui, &s, Role::Button, tr("Put back"));
    let saved = lab.saved();
    assert_eq!(saved.desktop_background, None);
    assert_eq!(vanta_core::desktop::source(&saved), None);
    assert!(!has_enabled(&s, "Put back"));

    // Put back at once, the picture still on its way: Windows' own stays.
    let blue = node(&s, Role::Button, &file_name(&lab.blue));
    let blue = into_view(&ui, &s, blue);
    click_node(&s, blue);
    desktop::put_back();
    done(&ui);
    assert_eq!(lab.saved().desktop_background, None);
    let own = || {
        let shown = desktop::preview();
        !shown.is_empty()
            && shown.iter().all(|(_, px)| {
                let mid = ((px.height / 2) * px.width + px.width / 2) as usize * 4;
                px.bgra[mid] < 150 && px.bgra[mid + 1] > 150
            })
    };
    ui.run_until(own, Duration::from_secs(10)).unwrap();
    settle(&ui);
    assert!(own(), "the picture stays after it was put back");
    assert!(!has_enabled(&s, "Put back"));
    s.window().close();
    let _ = lab.own.len();
}

/// Whether the switch `name` is on.
fn is_on(s: &SettingsWindow, name: &str) -> bool {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .iter()
        .find(|e| e.access.role == Role::Switch && e.access.name == tr(name))
        .and_then(|e| e.access.checked)
        == Some(vanta_ui::widgets::Checked::On)
}

#[test]
fn the_clean_desktop_hides_the_arrows_and_the_names_and_says_when_they_show() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("clean", 1);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    for name in [
        "Icons on the desktop",
        "Double-click hides the icons",
        "Shortcut arrows",
        "Names under the icons",
    ] {
        assert!(is_on(&s, name) || name.starts_with("Double"), "{name}");
        assert!(
            s.with_index(|i| i.named(name, "Desktop")).is_some(),
            "{name}"
        );
    }

    // The arrows: one change, and Explorer draws them once it starts again.
    click(&ui, &s, Role::Switch, "Shortcut arrows");
    done(&ui);
    assert_eq!(clean_desktop::gave(), vec![Gave::Arrows(false)]);
    assert!(!is_on(&s, "Shortcut arrows"));
    assert!(has(
        &s,
        Role::Status,
        "The shortcut arrows change once Explorer starts again, which closes its folder windows."
    ));
    click(&ui, &s, Role::Button, "Restart Explorer");
    done(&ui);
    assert!(!has(&s, Role::Button, "Restart Explorer"), "said once");
    // Changed and changed back before Explorer starts again: nothing to
    // restart for.
    click(&ui, &s, Role::Switch, "Shortcut arrows");
    done(&ui);
    assert!(has(&s, Role::Button, "Restart Explorer"));
    click(&ui, &s, Role::Switch, "Shortcut arrows");
    done(&ui);
    assert!(
        !has(&s, Role::Button, "Restart Explorer"),
        "as Explorer draws them"
    );

    // The names, and the icons: each its own change.
    click(&ui, &s, Role::Switch, "Names under the icons");
    done(&ui);
    assert!(!is_on(&s, "Names under the icons"));
    click(&ui, &s, Role::Switch, "Icons on the desktop");
    done(&ui);
    assert!(!is_on(&s, "Icons on the desktop"));
    click(&ui, &s, Role::Switch, "Shortcut arrows");
    done(&ui);
    assert_eq!(
        clean_desktop::gave(),
        vec![
            Gave::Arrows(false),
            Gave::Arrows(true),
            Gave::Arrows(false),
            Gave::Names(false),
            Gave::Icons(false),
            Gave::Arrows(true),
        ]
    );
    assert!(is_on(&s, "Shortcut arrows"));
    s.window().close();
    // The same group on the Aesthetics page (its Desktop section).
    let aesthetics = SettingsWindow::new(
        &ui,
        Theme::Dark,
        Direction::Ltr,
        Some(common::offscreen()),
        Place {
            page: pages::aesthetics(),
            collapsed: false,
        },
        vanta::home::aesthetics::content(),
    )
    .unwrap();
    for name in [
        "Icons on the desktop",
        "Shortcut arrows",
        "Names under the icons",
    ] {
        assert!(
            aesthetics
                .with_index(|i| i.named(name, "Aesthetics"))
                .is_some(),
            "{name} on Aesthetics"
        );
    }
    aesthetics.window().close();
}

#[test]
fn names_windows_cannot_read_leave_their_switch_waiting() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("unread", 1);
    clean_desktop::use_windows(Some(Now {
        icons: true,
        arrows: true,
        names: None,
    }));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    let names = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .iter()
        .find(|e| e.access.role == Role::Switch && e.access.name == tr("Names under the icons"))
        .map(|e| e.access.enabled);
    assert_eq!(names, Some(false), "Explorer is not there to ask");
    assert!(s.view().snapshot().unwrap().elements.iter().any(|e| {
        e.access.role == Role::Switch
            && e.access.description == "Windows could not say whether the names show."
    }));
    s.window().close();
}

/// A double click on the desktop shows or hides the icons: the page
/// follows, though the window was open.
#[test]
fn the_icons_switch_follows_a_double_click_on_the_desktop() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _lab = Lab::new("double", 1);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(is_on(&s, "Icons on the desktop"));
    clean_desktop::use_windows(Some(Now {
        icons: false,
        arrows: true,
        names: Some(true),
    }));
    std::thread::spawn(clean_desktop::icons_changed)
        .join()
        .unwrap();
    done(&ui);
    assert!(!is_on(&s, "Icons on the desktop"));
    s.window().close();
}

fn has_enabled(s: &SettingsWindow, name: &str) -> bool {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .iter()
        .any(|e| e.access.role == Role::Button && e.access.name == tr(name) && e.access.enabled)
}

#[test]
fn each_screen_takes_its_own_picture_and_dim_gives_windows_a_copy() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("each", 2);
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Screens", VK_DOWN);
    assert!(
        has(&s, Role::ComboBox, "Screen"),
        "which screen a picture goes on"
    );
    click(&ui, &s, Role::Button, &file_name(&lab.red));
    assert_eq!(
        last_given(),
        [
            (LEFT.to_owned(), lab.red.clone()),
            (RIGHT.to_owned(), lab.own.clone())
        ],
        "the first screen takes it; the other keeps what it showed"
    );
    press(&ui, &s, Role::ComboBox, "Screen", VK_DOWN);
    click(&ui, &s, Role::Button, &file_name(&lab.blue));
    assert_eq!(
        last_given(),
        [
            (LEFT.to_owned(), lab.red.clone()),
            (RIGHT.to_owned(), lab.blue.clone())
        ]
    );

    // Dimmed: Windows is given copies, the originals untouched.
    press(&ui, &s, Role::Slider, "Dim", VK_END);
    assert!((lab.saved().picture_dim - 0.8).abs() < 1e-6);
    let given = last_given();
    let copies = vanta::desktop_copy::folder(&lab.dir);
    for (_, file) in &given {
        assert!(
            file.starts_with(&copies.display().to_string()),
            "{file} is a copy"
        );
        let px = image::open(file).unwrap().to_rgb8().get_pixel(5, 5).0;
        assert!(px.iter().all(|c| *c < 60), "darkened: {px:?}");
    }
    let red = image::open(&lab.red).unwrap().to_rgb8().get_pixel(5, 5).0;
    assert_eq!(red, [220, 40, 40], "the original as it was");

    // A tint: off until switched on; then its colour and strength.
    assert!(!has(&s, Role::Slider, "Tint strength"));
    click(&ui, &s, Role::Switch, "Tint");
    let saved = lab.saved();
    assert!(saved.desktop.tint.is_some(), "the first colour");
    assert!(has(&s, Role::Slider, "Tint strength"));
    click(&ui, &s, Role::Switch, "Tint");
    assert_eq!(lab.saved().desktop.tint, None);
    s.window().close();
}

/// The rows under "Screen" are those of the screen picked there, not of
/// the one the page was made for.
#[test]
fn the_rows_follow_the_screen_picked() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("picked", 2);
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Picture);
    st.desktop_background = Some(DesktopBackground {
        fit: Fit::Custom,
        ..one_each(&lab.red, &lab.blue)
    });
    let (night, neon) = (
        paper(&lab, "1", "Night Sea", "scene", &[]),
        paper(&lab, "2", "Neon City", "scene", &[]),
    );
    st.desktop.engine = Some(one_each(&night.file, &neon.file));
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    desktop_engine::use_library(Some((vec![night, neon], true)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Screen", VK_DOWN);
    press(&ui, &s, Role::Slider, "Zoom", VK_END);
    press(&ui, &s, Role::Slider, "Up and down", VK_HOME);
    let bg = lab.saved().desktop_background.unwrap();
    let (left, right) = (bg.view_for(LEFT), bg.view_for(RIGHT));
    assert_eq!((right.zoom, right.y), (4.0, -1.0), "the screen picked");
    assert_eq!((left.zoom, left.y), (1.0, 0.0), "the other as it was");
    s.window().close();

    // Wallpaper Engine's: the wallpaper chosen is that screen's.
    let mut st = lab.saved();
    st.desktop.source = Some(Source::WallpaperEngine);
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    lab.give(|_| {});
    let s = page(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Screen", VK_DOWN);
    click(&ui, &s, Role::Switch, "In My collection");
    assert_eq!(lab.saved().desktop.library.mine, ["2"]);
    s.window().close();
}

/// Whether the control `name` of `role` can be used.
fn usable(s: &SettingsWindow, role: Role, name: &str) -> bool {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .iter()
        .find(|e| e.access.role == role && e.access.name == name)
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        .access
        .enabled
}

/// The fit the page gave Windows last.
fn fit_given() -> Fit {
    match desktop::gave().last() {
        Some(Value::Desktop { fit, .. }) => Fit::from_position(*fit),
        other => panic!("nothing given: {other:?}"),
    }
}

/// Before a picture is chosen here, the fit and the screens change the one
/// Windows shows: once they saved an empty choice, and the preview went
/// black.
#[test]
fn before_a_picture_is_chosen_the_rows_change_the_one_windows_shows() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("before", 2);
    let own = [
        (LEFT.to_owned(), lab.own.clone()),
        (RIGHT.to_owned(), lab.own.clone()),
    ];
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    // The quality is of the picture VANTA gives: none yet.
    assert!(!usable(&s, Role::Switch, "Full quality"));
    assert!(said(&s, "Choose a picture first."));
    press(&ui, &s, Role::ComboBox, "Choose a fit", VK_DOWN);
    assert_eq!((last_given(), fit_given()), (own.to_vec(), Fit::Fit));
    let bg = lab.saved().desktop_background.unwrap();
    assert_eq!((bg.path, bg.fit), (lab.own.clone(), Fit::Fit));
    assert!(usable(&s, Role::Switch, "Full quality"), "one is chosen");
    drawn(&ui);
    for (_, px) in desktop::preview() {
        let mid = ((px.height / 2) * px.width + px.width / 2) as usize * 4;
        assert!(px.bgra[mid + 1] > 150, "{:?}", &px.bgra[mid..mid + 4]);
    }
    s.window().close();

    // One picture across them all.
    let mut st = lab.saved();
    st.desktop_background = None;
    st.desktop.source = None;
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    lab.give(|_| {});
    let s = page(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Screens", VK_END);
    assert_eq!((last_given(), fit_given()), (own.to_vec(), Fit::Span));
    assert_eq!(value(&s, Role::ComboBox, "Screens"), "Across all screens");
    // Before a video is chosen: kept for the first one.
    to_video(&ui, &s, "Personalize your background");
    press(&ui, &s, Role::ComboBox, "Screens", VK_END);
    assert_eq!(value(&s, Role::ComboBox, "Screens"), "Across all screens");
    assert_eq!(lab.saved().desktop.video.unwrap().fit, Fit::Span);
    s.window().close();

    // Windows shows a plain colour: nothing to change yet.
    let mut st = lab.saved();
    st.desktop_background = None;
    st.desktop.source = None;
    st.desktop.video = None;
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    lab.give(|g| {
        g.shows = Some(Value::Desktop {
            pictures: vec![(LEFT.into(), String::new()), (RIGHT.into(), String::new())],
            fit: Fit::Fill.position(),
            slideshow: None,
            spotlight: false,
        });
    });
    let s = open(&ui, Direction::Ltr, 1.0);
    for name in ["Choose a fit", "Screens"] {
        assert!(!usable(&s, Role::ComboBox, name), "{name}");
    }
    s.window().close();
}

#[test]
fn the_slideshows_rows_wait_for_an_album_and_keep_the_page_on_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("no-album", 1);
    // Windows runs a slideshow of its own.
    let windows_own = |g: &mut Given| {
        g.shows = Some(Value::Desktop {
            pictures: Vec::new(),
            fit: Fit::Fill.position(),
            slideshow: Some(Album {
                folder: r"C:\Windows\Web".into(),
                tick: 600_000,
                shuffle: false,
            }),
            spotlight: false,
        });
    };
    lab.give(windows_own);
    let ui = Ui::new().unwrap();
    let s = open(&ui, Direction::Ltr, 1.0);
    assert!(!usable(&s, Role::ComboBox, "Change picture every"));
    assert!(!usable(&s, Role::ComboBox, "Choose a fit"));
    assert!(!usable(&s, Role::Switch, "Shuffle the picture order"));
    assert!(said(&s, "Choose an album first."));
    s.window().close();

    // An album kept from before Put back: its fit is the slideshow's, not
    // a picture chosen.
    let mut st = lab.saved();
    st.desktop.album = lab.dir.display().to_string();
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    lab.give(windows_own);
    let s = open(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Choose a fit", VK_DOWN);
    assert_eq!(
        vanta_core::desktop::source(&lab.saved()),
        Some(Source::Slideshow)
    );
    assert!(has(&s, Role::ComboBox, "Change picture every"));
    match desktop::gave().last() {
        Some(Value::Desktop {
            slideshow: Some(album),
            ..
        }) => assert_eq!(album.folder, lab.dir.display().to_string()),
        other => panic!("no slideshow given: {other:?}"),
    }
    assert_eq!(fit_given(), Fit::Fit);
    s.window().close();
}

#[test]
fn a_slideshow_gives_windows_its_album() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("album", 1);
    let mut st = lab.saved();
    st.desktop.album = lab.dir.display().to_string();
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(
        !has(&s, Role::ComboBox, "Screens"),
        "one screen: nothing to share"
    );
    press(
        &ui,
        &s,
        Role::ComboBox,
        "Personalize your background",
        VK_DOWN,
    );
    match desktop::gave().last() {
        Some(Value::Desktop {
            pictures,
            slideshow: Some(album),
            ..
        }) => {
            assert!(pictures.is_empty());
            assert_eq!(album.folder, lab.dir.display().to_string());
            assert_eq!(album.tick, 1_800_000, "Windows' 30 minutes at first");
        }
        other => panic!("no slideshow given: {other:?}"),
    }
    assert!(has(&s, Role::ComboBox, "Change picture every"));
    assert!(
        !has(&s, Role::Slider, "Dim"),
        "its pictures show as they are"
    );
    // The preview shows its first picture (by name: blue).
    drawn(&ui);
    s.window().close();
}

#[test]
fn the_video_plays_over_windows_picture_silently_at_first_until_put_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("video", 2);
    // A video chosen before; Windows' own when this PC has it (its
    // thumbnail is the preview), else a file that only needs to be there.
    let clip = if std::path::Path::new(WINDOWS_VIDEO).is_file() {
        WINDOWS_VIDEO.to_owned()
    } else {
        let path = lab.dir.join("sea.mp4");
        std::fs::write(&path, b"a video").unwrap();
        path.display().to_string()
    };
    let mut st = lab.saved();
    st.desktop.video = Some(video_choice(&clip));
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(desktop::gave().is_empty());
    to_video(&ui, &s, "Personalize your background");
    let saved = lab.saved();
    assert_eq!(vanta_core::desktop::source(&saved), Some(Source::Video));
    assert!(
        desktop::gave().is_empty(),
        "Windows keeps its picture under the video"
    );
    assert_eq!(
        vanta_core::desktop::players(&saved, &[LEFT.into(), RIGHT.into()]),
        [(None, clip.clone())],
        "one player for both screens"
    );
    assert!(saved.video_wallpaper_muted, "silent at first");
    assert!(has(&s, Role::Switch, "Play its sound"));
    assert!(!has(&s, Role::Slider, "Volume"));
    assert!(has(&s, Role::Slider, "Dim"), "its adjustments");
    assert!(has(&s, Role::ComboBox, "Choose a fit"));
    assert!(has(&s, Role::ComboBox, "Screens"));
    assert!(
        !has(&s, Role::Switch, "Full quality"),
        "Windows' picture quality is a picture's"
    );
    if clip == WINDOWS_VIDEO {
        drawn(&ui);
    }
    assert!(
        !has(
            &s,
            Role::Alert,
            "The video is not there any more. Choose it again."
        ),
        "its file is there"
    );

    click(&ui, &s, Role::Switch, "Play its sound");
    assert!(!lab.saved().video_wallpaper_muted);
    assert!(has(&s, Role::Slider, "Volume"));

    // Across all screens: still one player, the video laid over both.
    press(&ui, &s, Role::ComboBox, "Screens", VK_END);
    let saved = lab.saved();
    assert_eq!(saved.desktop.video.as_ref().unwrap().fit, Fit::Span);
    assert_eq!(saved.desktop_background, None, "the picture's untouched");

    // Put back: the video stops, nothing of VANTA's is left.
    assert!(has_enabled(&s, "Put back"), "a video plays");
    click(&ui, &s, Role::Button, tr("Put back"));
    let saved = lab.saved();
    assert_eq!(saved.desktop.video, None);
    assert!(vanta_core::desktop::players(&saved, &[LEFT.into()]).is_empty());
    s.window().close();
}

#[test]
fn the_video_pauses_by_itself_as_its_switches_say() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("pause", 1);
    let clip = lab.dir.join("sea.mp4");
    std::fs::write(&clip, b"a video").unwrap();
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Video);
    st.desktop.video = Some(video_choice(&clip.display().to_string()));
    // 0.1.0's choice is kept until the page makes one.
    st.video_wallpaper_pause_battery = false;
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    for name in [
        "While the PC is busy",
        "While a program is full screen",
        "While a game is running",
        "While Remote Desktop is used",
        "While the screens are off",
        "While a maximised window covers it",
    ] {
        assert!(is_on(&s, name), "{name} is on at first");
    }
    assert!(!is_on(&s, "While on battery"), "as 0.1.0 had it");
    assert!(has(&s, Role::Slider, "Busy level"));
    assert_eq!(lab.saved().desktop.pause, None, "nothing chosen yet");
    // The plan's name for the group finds it, in either language.
    for typed in ["Smart pause", "الإيقاف التلقائي", "Remote Desktop"] {
        assert!(
            s.with_index(|index| !index.find(typed).is_empty()),
            "{typed} is found"
        );
    }

    // The level, then the busy switch off: the level goes.
    press(&ui, &s, Role::Slider, "Busy level", VK_END);
    assert_eq!(vanta_core::desktop::pause(&lab.saved()).above, 90);
    click(&ui, &s, Role::Switch, "While the PC is busy");
    let p = lab.saved().desktop.pause.expect("chosen");
    assert!(!p.busy && p.game && !p.battery && p.above == 90, "{p:?}");
    assert!(!has(&s, Role::Slider, "Busy level"));
    for name in [
        "While a game is running",
        "While on battery",
        "While Remote Desktop is used",
    ] {
        click(&ui, &s, Role::Switch, name);
    }
    let p = lab.saved().desktop.pause.expect("chosen");
    assert!(!p.game && p.battery && !p.remote && p.screen_off, "{p:?}");
    s.window().close();

    // A picture has nothing to pause.
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Picture);
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(!has(&s, Role::Switch, "While the PC is busy"));
    s.window().close();
}

/// The value a control reads out.
fn value(s: &SettingsWindow, role: Role, name: &str) -> String {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.role == role && e.access.name == name)
        .and_then(|e| e.access.value)
        .unwrap_or_default()
}

/// Whether a caption on the page says `text`.
fn said(s: &SettingsWindow, text: &str) -> bool {
    let elements = s.view().snapshot().unwrap().elements;
    let found = elements.iter().any(|e| e.access.description.contains(text));
    if !found {
        for e in &elements {
            if !e.access.description.is_empty() {
                eprintln!("said: {:?} / {}", e.access.name, e.access.description);
            }
        }
    }
    found
}

#[test]
fn the_quality_rows_follow_what_the_video_is() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("quality", 1);
    let clip = lab.dir.join("sea.mp4");
    std::fs::write(&clip, b"a video").unwrap();
    let path = clip.display().to_string();
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Video);
    st.desktop.video = Some(video_choice(&path));
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    let video = |size: (u32, u32), rate: f64, hdr: bool| Facts { size, rate, hdr };

    // Not read yet: no rows.
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(!has(&s, Role::Slider, "Frames drawn"));
    s.window().close();

    // A 4K video at 60 a second on a 4K screen, on a PC with two cards.
    lab.give(|g| {
        g.screens[0].rect = [0, 0, 3840, 2160];
        g.videos = vec![(path.clone(), video((3840, 2160), 60.0, false))];
        g.card = Some("Intel(R) UHD Graphics".into());
    });
    let s = page(&ui, Direction::Ltr, 1.0);
    assert_eq!(value(&s, Role::ComboBox, "Resolution"), "Native (2160p)");
    assert_eq!(value(&s, Role::Slider, "Frames drawn"), "60 a second");
    assert!(is_on(&s, "Use power-saving graphics"));
    assert!(
        said(&s, "on Intel UHD Graphics,"),
        "the card is named plainly"
    );
    assert!(!has(&s, Role::Switch, "Play in HDR"), "not an HDR video");
    for typed in ["Quality", "الجودة", "FPS", "Resolution"] {
        assert!(
            s.with_index(|index| !index.find(typed).is_empty()),
            "{typed} is found"
        );
    }
    press(&ui, &s, Role::ComboBox, "Resolution", VK_DOWN);
    assert_eq!(lab.saved().desktop.quality.lines, 1440);
    press(&ui, &s, Role::ComboBox, "Resolution", VK_END);
    assert_eq!(lab.saved().desktop.quality.lines, 720);
    press(&ui, &s, Role::Slider, "Frames drawn", VK_HOME);
    assert_eq!(lab.saved().video_wallpaper_fps_cap, 1);
    press(&ui, &s, Role::Slider, "Frames drawn", VK_END);
    assert_eq!(lab.saved().video_wallpaper_fps_cap, 100);
    click(&ui, &s, Role::Switch, "Use power-saving graphics");
    assert!(!lab.saved().desktop.quality.integrated);
    s.window().close();

    // The same video on a 1080p screen: 720p is the only cap that draws
    // fewer lines.
    lab.give(|g| g.videos = vec![(path.clone(), video((3840, 2160), 60.0, false))]);
    let s = page(&ui, Direction::Ltr, 1.0);
    press(&ui, &s, Role::ComboBox, "Resolution", VK_HOME);
    assert_eq!(value(&s, Role::ComboBox, "Resolution"), "Native (1080p)");
    press(&ui, &s, Role::ComboBox, "Resolution", VK_DOWN);
    assert_eq!(lab.saved().desktop.quality.lines, 720);
    s.window().close();

    // A 1080p HDR video at 100 a second on a PC with one card: 720p only
    // below its own; the slider's end is its own rate.
    lab.give(|g| g.videos = vec![(path.clone(), video((1920, 1080), 100.0, true))]);
    let s = page(&ui, Direction::Ltr, 1.0);
    assert_eq!(value(&s, Role::ComboBox, "Resolution"), "720p");
    press(&ui, &s, Role::ComboBox, "Resolution", VK_HOME);
    assert_eq!(lab.saved().desktop.quality.lines, 0);
    // 100 from before is this video's own.
    assert_eq!(value(&s, Role::Slider, "Frames drawn"), "100 a second");
    press(&ui, &s, Role::Slider, "Frames drawn", VK_HOME);
    press(&ui, &s, Role::Slider, "Frames drawn", VK_END);
    assert_eq!(lab.saved().video_wallpaper_fps_cap, 0, "the video's own");
    assert!(!has(&s, Role::Switch, "Use power-saving graphics"));
    assert!(is_on(&s, "Play in HDR"));
    // No screen in HDR mode: it says it shows in SDR.
    assert!(said(&s, "No screen has HDR on in Windows now"));
    click(&ui, &s, Role::Switch, "Play in HDR");
    assert!(!lab.saved().desktop.quality.hdr);
    s.window().close();
    lab.give(|g| {
        g.videos = vec![(path.clone(), video((1920, 1080), 100.0, true))];
        g.hdr_screens = true;
    });
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(said(
        &s,
        "Shows the video in HDR on screens where Windows has HDR on"
    ));
    s.window().close();

    // On two screens at once, one player draws for both: HDR needs both.
    // Its lines are one screen's, not the two joined.
    lab.give(|g| {
        g.screens[0].rect = [0, 0, 1920, 1080];
        g.screens.push(Screen {
            id: RIGHT.into(),
            rect: [0, 1080, 1920, 2160],
        });
        g.videos = vec![(path.clone(), video((3840, 2160), 100.0, true))];
        g.hdr_screens = true;
    });
    let s = open(&ui, Direction::Ltr, 1.0);
    assert!(said(&s, "for every screen it plays on"));
    assert_eq!(value(&s, Role::ComboBox, "Resolution"), "Native (1080p)");
    s.window().close();

    // A 720p video has nothing below its own.
    lab.give(|g| g.videos = vec![(path.clone(), video((1280, 720), 30.0, false))]);
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(!has(&s, Role::ComboBox, "Resolution"));
    assert_eq!(value(&s, Role::Slider, "Frames drawn"), "30 a second");
    s.window().close();

    // A picture has none.
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Picture);
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(!has(&s, Role::Slider, "Frames drawn"));
    s.window().close();
}

/// Types `text` into what has the keys in the page's window.
fn type_into(s: &SettingsWindow, text: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHAR};
    let hwnd = s.window().hwnd().unwrap();
    for c in text.encode_utf16() {
        // SAFETY: a message to a live window of this thread.
        unsafe { SendMessageW(hwnd, WM_CHAR, Some(WPARAM(usize::from(c))), Some(LPARAM(1))) };
    }
}

const VK_RETURN: u16 = 0x0D;

/// A Wallpaper Engine wallpaper of the lab's: its preview one of the
/// lab's pictures.
fn paper(lab: &Lab, id: &str, title: &str, kind: &str, tags: &[&str]) -> Wallpaper {
    Wallpaper {
        file: lab.dir.join(id).join("project.json").display().to_string(),
        id: id.to_owned(),
        title: title.to_owned(),
        kind: kind.to_owned(),
        preview: Some(lab.blue.clone()),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        media: None,
    }
}

#[test]
fn the_wallpaper_engine_library_is_searched_chosen_from_and_collected() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("engine", 2);
    let mut found = vec![
        paper(&lab, "1", "Night Sea", "video", &["Nature", "Relaxing"]),
        paper(&lab, "2", "Neon City", "scene", &["Cyberpunk"]),
        paper(&lab, "3", "Old Site", "web", &[]),
    ];
    for i in 1..=23 {
        found.push(paper(
            &lab,
            &format!("f{i}"),
            &format!("Filler {i:02}"),
            "scene",
            &[],
        ));
    }
    let neon = found[1].file.clone();
    desktop_engine::use_library(Some((found, true)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    press(
        &ui,
        &s,
        Role::ComboBox,
        "Personalize your background",
        VK_END,
    );
    assert_eq!(
        vanta_core::desktop::source(&lab.saved()),
        Some(Source::WallpaperEngine)
    );
    assert!(!has(&s, Role::ComboBox, "Choose a fit"), "it fits itself");
    assert!(!has(&s, Role::Slider, "Dim"), "Wallpaper Engine draws it");
    // The first 24, then Show all.
    assert!(has(&s, Role::Button, "Night Sea"));
    assert!(has(&s, Role::Button, "Filler 21"));
    assert!(!has(&s, Role::Button, "Filler 22"));
    assert!(has(&s, Role::Button, "Show all"));

    // A word of the title; then a kind none of those is: nothing.
    let search = node(&s, Role::Edit, "Search wallpapers");
    let search = into_view(&ui, &s, search);
    click_node(&s, search);
    type_into(&s, "night");
    settle(&ui);
    assert!(has(&s, Role::Button, "Night Sea"));
    assert!(!has(&s, Role::Button, "Neon City"));
    assert!(!has(&s, Role::Button, "Show all"));
    click(&ui, &s, Role::ToggleButton, "Scene");
    assert!(!has(&s, Role::Button, "Night Sea"));
    click(&ui, &s, Role::Button, "Show every wallpaper");
    assert!(has(&s, Role::Button, "Neon City"));
    assert!(has(&s, Role::Button, "Show all"));

    // Chosen: on both screens, its preview in the preview.
    click(&ui, &s, Role::Button, "Neon City");
    let saved = lab.saved();
    assert_eq!(saved.desktop.engine.as_ref().unwrap().path, neon);
    assert!(saved.desktop.engine.as_ref().unwrap().screens.is_empty());
    assert_eq!(saved.desktop_background, None, "Windows' picture is left");
    drawn(&ui);

    // My collection, and a collection of its own.
    click(&ui, &s, Role::Switch, "In My collection");
    assert_eq!(lab.saved().desktop.library.mine, ["2"]);
    press(&ui, &s, Role::ComboBox, "In collection", VK_END);
    let name = node(&s, Role::Edit, "Name the collection");
    let name = into_view(&ui, &s, name);
    click_node(&s, name);
    type_into(&s, " Calm ");
    press(&ui, &s, Role::Edit, "Name the collection", VK_RETURN);
    let library = lab.saved().desktop.library;
    assert_eq!(library.collections.len(), 1);
    assert_eq!(library.collections[0].name, "Calm");
    assert_eq!(library.collections[0].items, ["2"]);
    assert!(!has(&s, Role::Edit, "Name the collection"));

    // Shown by collection; deleting it keeps the wallpapers.
    press(&ui, &s, Role::ComboBox, "Collection", VK_END);
    assert!(has(&s, Role::Button, "Neon City"));
    assert!(!has(&s, Role::Button, "Night Sea"));
    click(&ui, &s, Role::Button, "Delete collection");
    assert!(lab.saved().desktop.library.collections.is_empty());
    assert!(has(&s, Role::Button, "Night Sea"));
    press(&ui, &s, Role::ComboBox, "Collection", VK_END);
    assert!(has(&s, Role::Button, "Neon City"), "My collection");
    assert!(!has(&s, Role::Button, "Night Sea"));
    press(&ui, &s, Role::ComboBox, "Collection", VK_HOME);
    click(&ui, &s, Role::Button, "Show all");
    assert!(has(&s, Role::Button, "Filler 23"));
    s.window().close();

    // Nothing found and Wallpaper Engine not installed: where to get it.
    let mut st = lab.saved();
    st.desktop.engine = None;
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    desktop_engine::use_library(Some((Vec::new(), false)));
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(has(&s, Role::Button, "Get Wallpaper Engine"));
    assert!(!has(&s, Role::Edit, "Search wallpapers"));
    s.window().close();
}

#[test]
fn what_needs_wallpaper_engine_is_greyed_and_a_video_plays_without_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("needs", 1);
    // A video wallpaper on disk (its project.json and file), and a scene.
    let mut sea = paper(&lab, "1", "Night Sea", "video", &[]);
    let folder = lab.dir.join("1");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("project.json"),
        r#"{"title":"Night Sea","type":"video","file":"sea.mp4"}"#,
    )
    .unwrap();
    std::fs::write(folder.join("sea.mp4"), b"video").unwrap();
    sea.media = Some(folder.join("sea.mp4").display().to_string());
    let city = paper(&lab, "2", "Neon City", "scene", &[]);
    let found = vec![sea.clone(), city.clone()];

    // Not installed: the scene is greyed and cannot be chosen.
    desktop_engine::use_library(Some((found.clone(), false)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    press(
        &ui,
        &s,
        Role::ComboBox,
        "Personalize your background",
        VK_END,
    );
    assert!(!has_enabled(&s, "Neon City"), "it needs Wallpaper Engine");
    assert!(has_enabled(&s, "Night Sea"), "VANTA plays a video itself");
    click(&ui, &s, Role::Button, "Neon City");
    assert_eq!(lab.saved().desktop.engine, None, "nothing chosen");

    // The video: played by VANTA, so its sound and every pause reason.
    click(&ui, &s, Role::Button, "Night Sea");
    assert_eq!(lab.saved().desktop.engine.unwrap().path, sea.file);
    assert_eq!(
        vanta_core::desktop::players(&lab.saved(), &[]),
        vec![(None, sea.media.clone().unwrap())]
    );
    assert!(has(&s, Role::Switch, "Play its sound"));
    assert!(has(&s, Role::Switch, "While on battery"));
    assert!(!has(&s, Role::Button, "Open Wallpaper Engine"));
    s.window().close();

    // Installed, the scene chosen: its frame rate and quality are
    // Wallpaper Engine's; it pauses for every reason (`-control pause`).
    let mut st = lab.saved();
    st.desktop.engine.as_mut().unwrap().path = city.file.clone();
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    desktop_engine::use_library(Some((found, true)));
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(has_enabled(&s, "Neon City"));
    assert!(has(&s, Role::Button, "Open Wallpaper Engine"));
    assert!(!has(&s, Role::Switch, "Play its sound"));
    assert!(has(&s, Role::Switch, "While the PC is busy"));
    assert!(has(&s, Role::Switch, "While on battery"));
    assert!(vanta_core::desktop::players(&lab.saved(), &[]).is_empty());
    s.window().close();
}

#[test]
fn a_video_that_is_gone_is_said_so() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let lab = Lab::new("gone", 1);
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Video);
    st.desktop.video = Some(video_choice(
        &lab.dir.join("moved-away.mp4").display().to_string(),
    ));
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Direction::Ltr, 1.0);
    assert!(has(
        &s,
        Role::Alert,
        "The video is not there any more. Choose it again."
    ));
    s.window().close();
}

#[test]
fn no_text_is_clipped_at_any_scale_in_either_language() {
    let _only = common::exclusive();
    let lab = Lab::new("clip", 2);
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut clipped = Vec::new();
    // The picture's rows, then the video's (its sound on: every row).
    for (video, arabic) in [(false, false), (false, true), (true, false), (true, true)] {
        if video {
            let mut st = lab.saved();
            st.desktop.source = Some(Source::Video);
            st.desktop.video = Some(video_choice(&lab.red));
            st.video_wallpaper_muted = false;
            vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
        }
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        for scale in [0.85f32, 1.0, 1.5] {
            let s = page(&ui, direction, scale);
            wait(&ui, 300);
            let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
            let mut y = 0.0;
            loop {
                scroll.scroll_to((0.0, y), false);
                settle(&ui);
                clip::watch(true);
                ui.surfaces().redraw_all().unwrap();
                let drawn = clip::take();
                clip::watch(false);
                for d in drawn.iter().filter(|d| d.clipped(scale)) {
                    clipped.push(format!(
                        "{}{} {:.0} %: {:?}{}",
                        if video { "video " } else { "" },
                        if arabic { "ar" } else { "en" },
                        scale * 100.0,
                        d.text,
                        if d.cut { " cut" } else { "" }
                    ));
                }
                let state = scroll.state();
                if state.offset.1 + 1.0 >= state.extent.h - state.viewport.h || y > 40_000.0 {
                    break;
                }
                y += state.viewport.h * 0.8;
            }
            s.window().close();
            wait(&ui, 100);
        }
    }
    vanta::i18n::set_language("en");
    assert!(clipped.is_empty(), "clipped: {clipped:#?}");
}

/// The gate's pictures (`02` §12): the page in both languages and looks,
/// written to `VANTA_SHOTS`.
#[test]
#[ignore = "pictures for the design gate"]
fn desktop_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let lab = Lab::new("shots", 2);
    // Wallpaper Engine's library, read from a sample of its layout
    // (`VANTA_WE_SAMPLE`: a folder whose `Steam` is a Steam folder).
    let library = std::env::var_os("VANTA_WE_SAMPLE")
        .map(|root| {
            use vanta_core::wallpaper_engine as we;
            let steam = we::steam_libraries_at(&PathBuf::from(root).join("Steam"));
            we::read_library(&we::library_roots(None, &steam))
        })
        .unwrap_or_default();
    desktop_engine::use_library(Some((library.clone(), true)));
    // Windows' own pictures, as a PC has them.
    let web = r"C:\Windows\Web\Wallpaper";
    let windows: Vec<String> = [
        ("Windows", "img0.jpg"),
        ("Windows", "img19.jpg"),
        ("ThemeA", "img20.jpg"),
        ("ThemeB", "img24.jpg"),
        ("ThemeC", "img28.jpg"),
    ]
    .iter()
    .map(|(theme, file)| std::path::Path::new(web).join(theme).join(file))
    .filter(|p| p.is_file())
    .map(|p| p.display().to_string())
    .collect();
    desktop::use_windows(Some(Given {
        shows: Some(Value::Desktop {
            pictures: vec![
                (LEFT.into(), windows[0].clone()),
                (RIGHT.into(), windows[0].clone()),
            ],
            fit: Fit::Fill.position(),
            slideshow: None,
            spotlight: false,
        }),
        screens: vec![
            Screen {
                id: LEFT.into(),
                rect: [0, 0, 1920, 1080],
            },
            Screen {
                id: RIGHT.into(),
                rect: [1920, 0, 3840, 1080],
            },
        ],
        recent: windows.clone(),
        videos: vec![(
            WINDOWS_VIDEO.into(),
            Facts {
                size: (3840, 2160),
                rate: 60.0,
                hdr: true,
            },
        )],
        card: Some("Intel(R) UHD Graphics".into()),
        hdr_screens: true,
    }));
    let mut st = lab.saved();
    st.desktop.source = Some(Source::Picture);
    st.picture_dim = 0.25;
    st.desktop.video = Some(video_choice(WINDOWS_VIDEO));
    st.desktop_background = Some(vanta_core::desktop_background::DesktopBackground {
        path: windows[1].clone(),
        fit: Fit::Fill,
        screens: Vec::new(),
        view: None,
        views: Vec::new(),
    });
    vanta_core::settings::persist_settings(&lab.dir, &st).unwrap();
    let ui = Ui::new().unwrap();
    for (lang, direction) in [("en", Direction::Ltr), ("ar", Direction::Rtl)] {
        vanta::i18n::set_language(lang);
        for theme in [Theme::Dark, Theme::Light] {
            let s = SettingsWindow::at_scale(
                &ui,
                theme,
                direction,
                Some(common::offscreen()),
                Place {
                    page: pages::desktop(),
                    collapsed: false,
                },
                desktop::content(),
                1.0,
            )
            .unwrap();
            s.window().show(false);
            wait(&ui, 600);
            drawn(&ui);
            wait(&ui, 300);
            let look = if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            };
            let shot = |name: &str| {
                let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
                std::fs::write(
                    out.join(format!("desktop-{lang}-{look}{name}.bmp")),
                    image.bmp(),
                )
                .unwrap();
            };
            // VANTA_SHOTS_ENGINE: only Wallpaper Engine's.
            let all = std::env::var_os("VANTA_SHOTS_ENGINE").is_none();
            if all {
                shot("");
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                scroll.scroll_to((0.0, 100_000.0), false);
                settle(&ui);
                wait(&ui, 300);
                shot("-down");
                // The clean desktop, the arrows just hidden: Explorer's banner.
                click(&ui, &s, Role::Switch, tr("Shortcut arrows"));
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                scroll.scroll_to((0.0, 100_000.0), false);
                settle(&ui);
                wait(&ui, 300);
                shot("-clean");
                // Back as Explorer draws them: the banner goes.
                click(&ui, &s, Role::Switch, tr("Shortcut arrows"));
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                // One picture each: the screen it goes on is marked.
                scroll.scroll_to((0.0, 0.0), false);
                settle(&ui);
                press(&ui, &s, Role::ComboBox, tr("Screens"), VK_DOWN);
                press(&ui, &s, Role::ComboBox, tr("Screen"), VK_DOWN);
                scroll.scroll_to((0.0, 0.0), false);
                settle(&ui);
                wait(&ui, 300);
                shot("-each");
                press(&ui, &s, Role::ComboBox, tr("Screens"), VK_UP);
                // The video, its sound on.
                to_video(&ui, &s, tr("Personalize your background"));
                click(&ui, &s, Role::Switch, tr("Play its sound"));
                // Built again: its scroll is a new one.
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                scroll.scroll_to((0.0, 0.0), false);
                settle(&ui);
                wait(&ui, 600);
                shot("-video");
                scroll.scroll_to((0.0, 100_000.0), false);
                settle(&ui);
                wait(&ui, 300);
                shot("-video-down");
                // The smart pause, under the adjustments.
                scroll.scroll_to((0.0, 0.0), false);
                settle(&ui);
                into_view(&ui, &s, node(&s, Role::Switch, tr("While the PC is busy")));
                wait(&ui, 300);
                shot("-pause");
                into_view(
                    &ui,
                    &s,
                    node(&s, Role::Switch, tr("While a maximised window covers it")),
                );
                wait(&ui, 300);
                shot("-pause-end");
                // How it is drawn, under the smart pause: the whole group
                // below the preview.
                into_view(&ui, &s, node(&s, Role::Switch, tr("Play in HDR")));
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                let offset = scroll.state().offset.1;
                scroll.scroll_to((0.0, (offset - 110.0).max(0.0)), false);
                settle(&ui);
                wait(&ui, 300);
                shot("-quality");
                click(&ui, &s, Role::Switch, tr("Play its sound"));
            }
            if !library.is_empty() {
                // Wallpaper Engine's library (the lab's sample), then one
                // chosen, words that find nothing, and none installed.
                let background = tr("Personalize your background");
                press(&ui, &s, Role::ComboBox, background, VK_END);
                // The library's name at the top of what scrolls, or
                // `more` further down.
                let library_at = |s: &SettingsWindow, more: f32| {
                    let search = node(s, Role::Edit, tr("Search wallpapers"));
                    let search = into_view(&ui, s, search);
                    let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                    let r = s
                        .view()
                        .snapshot()
                        .and_then(|snap| {
                            snap.elements.into_iter().find(|e| e.access.node == search)
                        })
                        .unwrap()
                        .rect;
                    let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
                    let offset = scroll.state().offset.1;
                    let to = offset + r.y - area.y - 44.0 + more;
                    scroll.scroll_to((0.0, to.max(0.0)), false);
                    settle(&ui);
                    wait(&ui, 600);
                };
                library_at(&s, 0.0);
                shot("-engine");
                library_at(&s, 260.0);
                shot("-engine-grid");
                click(&ui, &s, Role::Button, "Neon Rain");
                let scroll = s.frame(pages::desktop()).unwrap().scroll().clone();
                scroll.scroll_to((0.0, 0.0), false);
                settle(&ui);
                wait(&ui, 600);
                shot("-engine-chosen");
                into_view(&ui, &s, node(&s, Role::ComboBox, tr("In collection")));
                wait(&ui, 300);
                shot("-engine-rows");
                // A scene: its smart pause, and its frame rate and quality
                // Wallpaper Engine's own (`07` P3.3, P3.5).
                into_view(&ui, &s, node(&s, Role::Button, tr("Open Wallpaper Engine")));
                wait(&ui, 300);
                shot("-engine-own");
                // A video: VANTA plays it, with its sound and every pause.
                click(&ui, &s, Role::Button, "Ocean Dusk");
                into_view(&ui, &s, node(&s, Role::Switch, tr("Play its sound")));
                wait(&ui, 300);
                shot("-engine-video");
                click(&ui, &s, Role::Button, "Neon Rain");
                let search = node(&s, Role::Edit, tr("Search wallpapers"));
                let search = into_view(&ui, &s, search);
                click_node(&s, search);
                type_into(&s, "zzz");
                settle(&ui);
                library_at(&s, 0.0);
                shot("-engine-none");
                click(&ui, &s, Role::Button, tr("Show every wallpaper"));
                desktop_engine::use_library(Some((Vec::new(), false)));
                press(&ui, &s, Role::ComboBox, background, VK_UP);
                press(&ui, &s, Role::ComboBox, background, VK_END);
                let get = node(&s, Role::Button, tr("Get Wallpaper Engine"));
                into_view(&ui, &s, get);
                wait(&ui, 300);
                shot("-engine-missing");
                // Its wallpapers there, but not Wallpaper Engine: all but
                // the videos greyed.
                desktop_engine::use_library(Some((library.clone(), false)));
                press(&ui, &s, Role::ComboBox, background, VK_UP);
                press(&ui, &s, Role::ComboBox, background, VK_END);
                library_at(&s, 150.0);
                shot("-engine-needs");
                desktop_engine::use_library(Some((library.clone(), true)));
            }
            press(
                &ui,
                &s,
                Role::ComboBox,
                tr("Personalize your background"),
                VK_HOME,
            );
            s.window().close();
            wait(&ui, 100);
        }
    }
    vanta::i18n::set_language("en");
    let _ = lab.red.len();
}
