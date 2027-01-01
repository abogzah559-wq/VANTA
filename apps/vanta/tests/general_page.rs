//! General's language and Appearance (`07` P8), changed as the user
//! changes them, in the app itself: a data folder of the test's own, the
//! settings window off the screen. The wallpaper is a stand-in's
//! ([`vanta::home::appearance::use_fake`]).

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::settings::SettingsWindow;
use vanta::home::{appearance, general, pages, App};
use vanta::i18n::tr;
use vanta_core::bar_look::Glass;
use vanta_core::settings::Settings;
use vanta_ui::layout::{Direction, NodeId};
use vanta_ui::text::Digits;
use vanta_ui::tokens::{Theme, ACCENT_DEFAULT, ACCENT_PRESETS};
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Access, Role};
use windows::Win32::Foundation::RECT;

const VK_SPACE: u16 = 0x20;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_END: u16 = 0x23;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_UP: u16 = 0x26;
const VK_DOWN: u16 = 0x28;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

fn until(ui: &Rc<Ui>, done: impl Fn() -> bool) -> bool {
    ui.run_until(done, Duration::from_secs(5)).unwrap()
}

/// The app with the General page open, in a data folder of its own
/// (`VANTA_DATA_DIR`), while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    app: Rc<App>,
    ui: Rc<Ui>,
    s: SettingsWindow,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-general-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let mut s = Settings::default();
        s.language = "en".into();
        s.appearance = "dark".into();
        change(&mut s);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        vanta::i18n::set_language(&s.language);
        App::start(general::content(), Duration::from_secs(30)).unwrap();
        let app = App::running().unwrap();
        app.set_settings_position(common::offscreen());
        app.open_settings().unwrap();
        let ui = app.ui().unwrap();
        ui.motion().force_reduced(Some(true));
        let s = app.settings().unwrap();
        s.choose(pages::general()).unwrap();
        settle(&ui);
        wait(&ui, 200);
        Lab {
            dir,
            before,
            app,
            ui,
            s,
        }
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }

    /// What the page tells assistive technology.
    fn access(&self) -> Vec<Access> {
        self.s
            .view()
            .snapshot()
            .expect("the page is shown")
            .elements
            .into_iter()
            .map(|e| e.access)
            .collect()
    }

    fn element(&self, role: Role, name: &str) -> Access {
        self.access()
            .into_iter()
            .find(|a| a.role == role && a.name == name)
            .unwrap_or_else(|| panic!("no {role:?} named {name}"))
    }

    fn node(&self, role: Role, name: &str) -> NodeId {
        self.element(role, name).node
    }

    fn focused(&self) -> Option<String> {
        let on = self.s.window().focused()?;
        self.access()
            .into_iter()
            .find(|a| a.node == on)
            .map(|a| a.name)
    }

    /// `vk` pressed on the window, as a keyboard does.
    fn key(&self, vk: u16) {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
        let hwnd = self.s.window().hwnd().unwrap();
        // SAFETY: messages to this thread's window.
        unsafe {
            for (msg, bits) in [(WM_KEYDOWN, 1_u32), (WM_KEYUP, 0xC000_0001)] {
                SendMessageW(
                    hwnd,
                    msg,
                    Some(WPARAM(usize::from(vk))),
                    Some(LPARAM(bits as i32 as isize)),
                );
            }
        }
        wait(&self.ui, 150);
        settle(&self.ui);
    }

    /// `downs` further down the list named `name`, taken.
    fn pick(&self, name: &str, downs: i32) {
        self.press(Role::ComboBox, name, VK_RETURN);
        for _ in 0..downs.abs() {
            self.key(if downs < 0 { VK_UP } else { VK_DOWN });
        }
        self.key(VK_RETURN);
    }

    /// The keyboard put on the element of `role` named `name`, then `vk`.
    fn press(&self, role: Role, name: &str, vk: u16) {
        self.s
            .window()
            .focus(Some(self.node(role, name)), Some(true));
        settle(&self.ui);
        self.key(vk);
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        appearance::use_fake(None);
        self.app.quit();
        self.app.end();
        vanta::i18n::set_language("en");
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn rgb(c: vanta_ui::tokens::Color) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
}

#[test]
fn the_language_the_theme_and_the_digits_change_at_once_and_keep_the_keyboard() {
    let _only = common::exclusive();
    let lab = Lab::new("look", |_| {});
    let view = lab.s.view().clone();
    assert_eq!(
        (view.theme(), view.direction()),
        (Theme::Dark, Direction::Ltr)
    );

    // The theme, from Dark to Light and back with the arrows.
    lab.press(Role::RadioButton, tr("Dark"), VK_LEFT);
    assert_eq!(lab.stored().appearance, "light");
    assert_eq!(view.theme(), Theme::Light);
    assert_eq!(lab.focused().as_deref(), Some("Light"));
    lab.key(VK_RIGHT);
    assert_eq!(lab.stored().appearance, "dark");
    assert_eq!(view.theme(), Theme::Dark);

    // The language, in its own words; the page turns round.
    lab.press(Role::RadioButton, "English", VK_LEFT);
    assert_eq!(lab.stored().language, "ar");
    assert_eq!(view.direction(), Direction::Rtl);
    assert_eq!(lab.focused().as_deref(), Some("العربية"));
    assert!(lab.access().iter().any(|a| a.name == "المظهر"));

    // Arabic's digits.
    let text = lab.ui.text().unwrap();
    assert_eq!(text.digits(), Digits::Latin);
    lab.press(Role::RadioButton, tr("Latin"), VK_LEFT);
    assert_eq!(lab.stored().digits, "arabic-indic");
    assert_eq!(text.digits(), Digits::ArabicIndic);
}

/// VANTA moves until it is told not to, whatever Windows' animation effects
/// are; and as Windows says when it is told so.
#[test]
fn motion_is_on_until_it_is_turned_off() {
    let _only = common::exclusive();
    let lab = Lab::new("motion", |_| {});
    let is = |stored: &str, forced: Option<bool>| {
        assert_eq!(lab.stored().motion, stored);
        assert_eq!(lab.ui.motion().forced(), forced, "{stored}");
    };
    assert_eq!(lab.stored().motion, "on");
    lab.press(Role::RadioButton, tr("On"), VK_LEFT);
    is("windows", None);
    lab.key(VK_RIGHT);
    is("on", Some(false));
    lab.key(VK_RIGHT);
    is("off", Some(true));
    // The next start has it as it was left.
    lab.app.quit();
}

#[test]
fn an_accent_is_worn_at_once_and_the_users_own_joins_the_swatches() {
    let _only = common::exclusive();
    let lab = Lab::new("accent", |_| {});
    assert_eq!(lab.ui.accent(), ACCENT_DEFAULT);
    lab.press(Role::RadioButton, tr("Violet"), VK_RIGHT);
    assert_eq!(lab.stored().accent, Some(rgb(ACCENT_PRESETS[1])));
    assert_eq!(rgb(lab.ui.accent()), rgb(ACCENT_PRESETS[1]));
    assert_eq!(lab.focused().as_deref(), Some("Blue"));
    // VANTA's violet is kept as none: it stays VANTA's.
    lab.key(VK_LEFT);
    assert_eq!(lab.stored().accent, None);
    assert_eq!(lab.ui.accent(), ACCENT_DEFAULT);

    // A colour of the user's own, by its hex: Cancel leaves it.
    let own = tr("Your colour");
    assert!(!lab.access().iter().any(|a| a.name == own));
    let ask = |lab: &Lab, answer: &str| {
        lab.press(Role::Button, tr("Custom…"), VK_RETURN);
        let field = lab.node(Role::Edit, tr("Hex value"));
        lab.s.window().focus(Some(field), Some(true));
        lab.key(VK_END);
        set_text(lab, "#D01050");
        lab.press(Role::Button, tr(answer), VK_RETURN);
    };
    ask(&lab, "Cancel");
    assert_eq!(lab.stored().accent, None);
    ask(&lab, "Use this colour");
    assert_eq!(lab.stored().accent, Some([0xD0, 0x10, 0x50]));
    assert_eq!(rgb(lab.ui.accent()), [0xD0, 0x10, 0x50]);
    assert_eq!(
        lab.element(Role::RadioButton, own).selected,
        Some(true),
        "a swatch of its own, chosen"
    );
}

/// `lab` ended: nothing keeps its UI.
fn released(lab: Lab) {
    let ui = Rc::downgrade(&lab.ui);
    drop(lab);
    assert_eq!(ui.strong_count(), 0, "the UI released");
}

/// A colour's code reads from the left in Arabic too, its `#` first.
#[test]
fn a_colours_code_reads_from_the_left_in_arabic() {
    let _only = common::exclusive();
    let lab = Lab::new("code", |s| s.language = "ar".into());
    lab.press(Role::Button, tr("Custom…"), VK_RETURN);
    let field = lab.element(Role::Edit, tr("Hex value"));
    let text = field.text.expect("the field's text");
    assert_eq!(text.text(), "#7C6CFF");
    let x = |i: usize| text.rects(i, i + 1)[0].x;
    assert!(x(0) < x(1) && x(1) < x(6), "{} {} {}", x(0), x(1), x(6));
}

/// Types `text` over what the focused field holds.
fn set_text(lab: &Lab, text: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHAR};
    let hwnd = lab.s.window().hwnd().unwrap();
    // Back over it from its end.
    for _ in 0..8 {
        lab.key(0x08);
    }
    for unit in text.encode_utf16() {
        // SAFETY: a message to this thread's window.
        unsafe {
            SendMessageW(
                hwnd,
                WM_CHAR,
                Some(WPARAM(usize::from(unit))),
                Some(LPARAM(1)),
            );
        }
    }
    settle(&lab.ui);
}

#[test]
fn the_wallpapers_colour_is_taken_and_follows_the_next_wallpaper() {
    let _only = common::exclusive();
    let chosen = rgb(ACCENT_PRESETS[3]);
    let lab = Lab::new("wallpaper", |s| s.accent = Some(chosen));
    appearance::use_fake(Some((PathBuf::from("one.jpg"), [0x20, 0x80, 0xC0])));
    let name = tr("Accent from the wallpaper");
    lab.press(Role::Switch, name, VK_SPACE);
    assert!(lab.stored().accent_from_wallpaper);
    let ui = Rc::clone(&lab.ui);
    assert!(until(&lab.ui, || rgb(ui.accent()) == [0x20, 0x80, 0xC0]));
    settle(&lab.ui);
    assert_eq!(lab.focused().as_deref(), Some(name), "the keyboard stays");
    // The swatches wait; the one chosen before is kept.
    assert!(!lab.element(Role::Button, tr("Custom…")).enabled);
    assert!(!lab.element(Role::RadioButton, tr("Violet")).enabled);
    assert_eq!(lab.stored().accent, Some(chosen));

    // Another wallpaper: Windows says a setting changed.
    appearance::use_fake(Some((PathBuf::from("two.jpg"), [0xC0, 0x60, 0x20])));
    lab.app.follow_wallpaper();
    assert!(until(&lab.ui, || rgb(ui.accent()) == [0xC0, 0x60, 0x20]));
    // The same one is not read again.
    lab.app.follow_wallpaper();

    // Off: the accent chosen comes back.
    lab.press(Role::Switch, name, VK_SPACE);
    assert_eq!(rgb(lab.ui.accent()), chosen);
    assert!(lab.element(Role::RadioButton, tr("Violet")).enabled);
}

#[test]
fn the_window_is_laid_on_the_glass_chosen_and_drawn_at_the_size_chosen() {
    let _only = common::exclusive();
    let lab = Lab::new("window", |_| {});
    let window = lab.s.window().clone();
    assert!(window.glass().is_none());
    lab.pick(tr("Window material"), 2);
    assert_eq!(lab.stored().window_glass, Glass::Frosted);
    assert_eq!(
        window.glass().map(|m| m.kind),
        Some(vanta_ui::glass::Kind::Frosted)
    );
    // Its own colour again.
    appearance::set_background(Glass::Solid);
    assert!(window.glass().is_none());

    // The size: larger, the window as wide in its own units as it was,
    // where the screen has the room.
    let (scale, size) = (window.scale(), window.size());
    lab.pick(tr("Interface size"), 1);
    assert_eq!(lab.stored().interface_scale, 1.1);
    settle(&lab.ui);
    assert!((window.scale() / scale - 1.1).abs() < 0.001);
    let now = window.size();
    assert!(now.0 <= size.0 + 1.0 && now.1 <= size.1 + 1.0);
    // Escape leaves the size as it is.
    lab.press(Role::ComboBox, tr("Interface size"), VK_RETURN);
    lab.key(VK_DOWN);
    lab.key(VK_ESCAPE);
    assert_eq!(lab.stored().interface_scale, 1.1);
}

#[test]
fn the_sidebar_shows_the_page_that_is_open() {
    let _only = common::exclusive();
    // Its first list, read, builds the window again right after.
    let lab = Lab::new("sidebar", |_| {});
    let shot = lab.s.view().snapshot().unwrap();
    let at = |name: &str| {
        let e = shot
            .elements
            .iter()
            .find(|e| e.access.name == name && e.access.role == Role::ListItem)
            .unwrap_or_else(|| panic!("no {name}"));
        (e.rect, e.clip)
    };
    let (r, clip) = at(tr("General"));
    assert!(
        r.y >= clip.y && r.y + r.h <= clip.y + clip.h,
        "{r:?} in {clip:?}"
    );
}

#[test]
fn a_glass_windows_does_not_show_is_said_under_its_row() {
    use vanta_ui::glass::State;
    let _only = common::exclusive();
    let lab = Lab::new("no-glass", |_| {});
    let said = |lab: &Lab| {
        let note = tr(
            "Windows shows no glass while its transparency effects are off, energy saver is on or no graphics card is in use.",
        );
        wait(&lab.ui, 100);
        settle(&lab.ui);
        lab.access().iter().any(|a| a.name.contains(note))
    };
    let glass = lab.ui.glass().unwrap();
    glass.force(&lab.ui, Some(State::Fallback));
    assert!(!said(&lab), "solid: there is nothing to say");
    lab.pick("Window material", 1);
    assert!(said(&lab));
    glass.force(&lab.ui, Some(State::Glass));
    assert!(!said(&lab), "Windows shows it again");
    glass.force(&lab.ui, Some(State::Fallback));
    assert!(said(&lab), "and no more");
    lab.pick("Window material", -1);
    assert!(!said(&lab));
    drop(glass);
    released(lab);
}

/// The settings window opened again is as it was left.
#[test]
fn a_window_made_later_wears_the_settings() {
    let _only = common::exclusive();
    let lab = Lab::new("later", |s| {
        s.appearance = "light".into();
        s.window_glass = Glass::Satin;
        s.interface_scale = 0.85;
        s.accent = Some([0xD0, 0x10, 0x50]);
    });
    let window = lab.s.window();
    assert_eq!(lab.s.view().theme(), Theme::Light);
    assert_eq!(
        window.glass().map(|m| m.kind),
        Some(vanta_ui::glass::Kind::Satin)
    );
    assert_eq!(rgb(lab.ui.accent()), [0xD0, 0x10, 0x50]);
    let hwnd = window.hwnd().unwrap();
    // SAFETY: a plain query of this thread's window.
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
    assert!((window.scale() - dpi as f32 / 96.0 * 0.85).abs() < 0.001);
}

/// What a row says is read whole in both languages, however long.
#[test]
fn no_caption_is_cut() {
    let _only = common::exclusive();
    for language in ["en", "ar"] {
        let lab = Lab::new(language, |s| s.language = language.into());
        let scroll = || lab.s.frame(pages::general()).unwrap().scroll().clone();
        let cut = common::cut_texts(&lab.ui, scroll);
        drop(lab);
        assert!(cut.is_empty(), "{language}: {cut:#?}");
    }
}

/// The page's pictures: its first screen in both languages and themes
/// (`general-<look>`), Appearance further down, the colour's dialog, and
/// the window at 85 and 150 %. `VANTA_SHOTS=<folder> cargo test -p vanta
/// --test general_page general_page_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn general_page_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let write = |lab: &Lab, name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
    };
    let look = format!("{language}-{theme}");
    let lab = Lab::new(&look, |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.accent = (language == "ar").then_some([0xD0, 0x10, 0x50]);
    });
    write(&lab, &format!("general-{look}"));
    // Its last row brought into sight by the keyboard.
    let digits = lab.node(Role::RadioButton, tr("Latin"));
    lab.s.window().focus(Some(digits), Some(true));
    write(&lab, &format!("general-2-{look}"));
    lab.press(Role::Button, tr("Custom…"), VK_RETURN);
    write(&lab, &format!("general-colour-{look}"));
    lab.key(VK_ESCAPE);
    // A glass Windows does not show now.
    let glass = lab.ui.glass().unwrap();
    glass.force(&lab.ui, Some(vanta_ui::glass::State::Fallback));
    lab.pick(tr("Window material"), 2);
    write(&lab, &format!("general-glass-{look}"));
    lab.pick(tr("Window material"), -2);
    for percent in [85, 150] {
        appearance::set_scale(f64::from(percent) / 100.0);
        write(&lab, &format!("general-{percent}-{look}"));
        // A list in its own window, as large.
        lab.press(Role::ComboBox, tr("Window material"), VK_RETURN);
        for (i, list) in common::owned(lab.s.window().hwnd().unwrap())
            .into_iter()
            .enumerate()
        {
            let image = common::capture(list, false).unwrap();
            let name = format!("{dir}/list-{percent}-{look}-{i}.bmp");
            std::fs::write(name, image.bmp()).unwrap();
        }
        lab.key(VK_ESCAPE);
    }
    appearance::set_scale(1.0);
    // The accent a wallpaper gives, a dark one.
    appearance::use_fake(Some((PathBuf::from("one.jpg"), [0x10, 0x30, 0x40])));
    lab.press(Role::Switch, tr("Accent from the wallpaper"), VK_SPACE);
    wait(&lab.ui, 500);
    write(&lab, &format!("general-wallpaper-{look}"));
}

/// The window on each glass, over four upright stripes of the test's own
/// (white, blue, orange, black) on the screen: `glass-<name>-<look>`.
#[test]
#[ignore = "writes pictures of the screen; run by hand"]
fn window_glass_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    for (language, theme) in [("en", "dark"), ("ar", "light")] {
        let lab = Lab::new(&format!("glass-{language}"), |s| {
            s.language = language.into();
            s.appearance = theme.into();
        });
        let window = lab.s.window().clone();
        let r = on_screen(&window);
        let _behind = stripes(&lab.ui, &window, r);
        // Drawn as glass whatever Windows allows here.
        lab.ui
            .glass()
            .unwrap()
            .force(&lab.ui, Some(vanta_ui::glass::State::Glass));
        for glass in Glass::ALL {
            appearance::set_background(glass);
            settle(&lab.ui);
            wait(&lab.ui, 500);
            let name = format!("{glass:?}").to_lowercase();
            std::fs::write(
                format!("{dir}/glass-{name}-{language}-{theme}.bmp"),
                screen(r).bmp(),
            )
            .unwrap();
        }
    }
}

/// `window` moved onto the screen, over every other: where it is.
fn on_screen(window: &vanta_ui::Window) -> RECT {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE,
    };
    let hwnd = window.hwnd().unwrap();
    let mut r = RECT::default();
    // SAFETY: this thread's live window; the rectangle is this frame's.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            40,
            20,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .unwrap();
        GetWindowRect(hwnd, &mut r).unwrap();
    }
    r
}

/// Four stripes over `r`, right under `window`.
fn stripes(ui: &Rc<Ui>, window: &vanta_ui::Window, r: RECT) -> vanta_ui::Window {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    use windows_numerics::{Vector2, Vector3};
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let behind = vanta_ui::Window::new(
        ui,
        &vanta_ui::WindowOptions {
            title: "vanta general backdrop",
            size: (w + 80.0, h + 80.0),
            position: Some((r.left - 40, r.top - 40)),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: Some(1.0),
            ..vanta_ui::WindowOptions::default()
        },
    )
    .unwrap();
    let c = ui.compositor();
    let colours = [(245, 245, 245), (48, 96, 192), (224, 160, 48), (10, 10, 10)];
    let wide = (w + 80.0) / colours.len() as f32;
    for (i, (red, green, blue)) in colours.into_iter().enumerate() {
        let fill = c.CreateSpriteVisual().unwrap();
        let brush = c
            .CreateColorBrushWithColor(windows::UI::Color {
                A: 255,
                R: red,
                G: green,
                B: blue,
            })
            .unwrap();
        fill.SetBrush(&brush).unwrap();
        fill.SetSize(Vector2 {
            X: wide,
            Y: h + 80.0,
        })
        .unwrap();
        fill.SetOffset(Vector3 {
            X: i as f32 * wide,
            Y: 0.0,
            Z: 0.0,
        })
        .unwrap();
        behind
            .root()
            .Children()
            .unwrap()
            .InsertAtTop(&fill)
            .unwrap();
    }
    // SAFETY: windows of this thread, put one under the other.
    unsafe {
        for (hwnd, after) in [
            (behind.hwnd().unwrap(), HWND_TOPMOST),
            (behind.hwnd().unwrap(), window.hwnd().unwrap()),
        ] {
            SetWindowPos(
                hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
            .unwrap();
        }
    }
    behind
}

/// The screen's pixels over `r`, as composed.
fn screen(r: RECT) -> common::Image {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    // SAFETY: GDI objects made, used and released here; the bits read
    // while the section lives.
    unsafe {
        let from = GetDC(None);
        let dc = CreateCompatibleDC(Some(from));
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
            Some(from),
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
        ReleaseDC(None, from);
        common::Image {
            width,
            height,
            bgra,
        }
    }
}
