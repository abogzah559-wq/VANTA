//! Choosing the part of a screen to capture (`05` C1), over stand-ins for
//! the screens ([`vanta::home::capture_part::use_fake`]): windows of their
//! own off the screen, never brought to the front.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::capture_part::{self as part, Screen};
use vanta::i18n::tr;
use vanta_core::settings::{ScreenPart, Settings};
use vanta_ui::region::Region;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::{Access, Drawing, Pin, Role, Widget};
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, SendMessageW, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_RIGHT: u16 = 0x27;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

/// Two screens side by side off the screen, the second at 150 %.
fn screens() -> Vec<Screen> {
    let (x, y) = common::offscreen();
    let at = |n: i32, w: i32, h: i32| RECT {
        left: x - n * 2600,
        top: y,
        right: x - n * 2600 + w,
        bottom: y + h,
    };
    vec![
        Screen {
            name: r"\\.\DISPLAY1".into(),
            rect: at(0, 1280, 720),
            scale: 1.0,
        },
        Screen {
            name: r"\\.\DISPLAY2".into(),
            rect: at(1, 1500, 900),
            scale: 1.5,
        },
    ]
}

/// A data folder of the test's own (`VANTA_DATA_DIR`), the stand-ins for
/// the screens and what was told, while it lives.
struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    ui: Rc<Ui>,
    told: Rc<RefCell<Vec<Option<ScreenPart>>>>,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-part-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let mut s = Settings::default();
        s.appearance = "dark".into();
        change(&mut s);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        vanta::i18n::set_language("en");
        part::use_fake(Some(screens()));
        let ui = Ui::new().unwrap();
        ui.motion().force_reduced(Some(true));
        Lab {
            dir,
            before,
            ui,
            told: Rc::default(),
        }
    }

    fn open(&self, app: &str) {
        let told = Rc::clone(&self.told);
        part::open(app, move |p| told.borrow_mut().push(p)).unwrap();
        self.settle();
    }

    fn open_for_a_picture(&self) {
        let told = Rc::clone(&self.told);
        part::open_for_a_picture(move |p| told.borrow_mut().push(p)).unwrap();
        self.settle();
    }

    fn settle(&self) {
        wait(&self.ui, 60);
        let motion = Rc::clone(self.ui.motion());
        self.ui
            .run_until(move || motion.running() == 0, Duration::from_secs(3))
            .unwrap();
        wait(&self.ui, 60);
    }

    fn send(&self, i: usize, msg: u32, w: usize, l: isize) {
        let hwnd = part::windows()[i].hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) };
    }

    fn mouse(&self, i: usize, msg: u32, down: bool, (x, y): (i32, i32)) {
        let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
        self.send(i, msg, usize::from(down), at);
    }

    /// A drag on screen `i`, in its pixels, let go when `drop`.
    fn drag(&self, i: usize, from: (i32, i32), to: (i32, i32), drop: bool) {
        self.mouse(i, WM_MOUSEMOVE, false, from);
        self.mouse(i, WM_LBUTTONDOWN, true, from);
        for k in 1..=4 {
            let at = |a: i32, b: i32| a + (b - a) * k / 4;
            let p = (at(from.0, to.0), at(from.1, to.1));
            self.mouse(i, WM_MOUSEMOVE, true, p);
        }
        if drop {
            self.mouse(i, WM_LBUTTONUP, false, to);
        }
        self.settle();
    }

    fn key(&self, i: usize, vk: u16) {
        self.send(i, WM_KEYDOWN, usize::from(vk), 1);
        self.send(i, WM_KEYUP, usize::from(vk), 0xC000_0001_u32 as isize);
        self.settle();
    }

    /// What screen `i` shows for assistive technology.
    fn shown(&self, i: usize) -> Vec<Access> {
        part::snapshot(i)
            .map(|s| s.elements.into_iter().map(|e| e.access).collect())
            .unwrap_or_default()
    }

    fn has(&self, i: usize, role: Role, name: &str) -> bool {
        self.shown(i)
            .iter()
            .any(|a| a.role == role && a.name == name)
    }

    /// Clicks the button named `name` on screen `i`.
    fn click(&self, i: usize, name: &str) {
        let scale = part::windows()[i].scale();
        let r = part::snapshot(i)
            .unwrap()
            .elements
            .into_iter()
            .find(|e| e.access.role == Role::Button && e.access.name == name)
            .unwrap_or_else(|| panic!("no button named {name}"))
            .rect;
        let at = (
            ((r.x + r.w / 2.0) * scale) as i32,
            ((r.y + r.h / 2.0) * scale) as i32,
        );
        self.mouse(i, WM_MOUSEMOVE, false, at);
        self.mouse(i, WM_LBUTTONDOWN, true, at);
        self.mouse(i, WM_LBUTTONUP, false, at);
        self.settle();
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        part::cancel();
        wait(&self.ui, 200);
        part::use_fake(None);
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn here(screen: &str, r: Region) -> ScreenPart {
    ScreenPart {
        screen: screen.into(),
        x: r.x,
        y: r.y,
        w: r.w as u32,
        h: r.h as u32,
    }
}

const DRAWN: Region = Region::new(200, 150, 640, 360);

#[test]
fn a_part_drawn_is_used_and_kept_for_its_app() {
    let _only = common::exclusive();
    let lab = Lab::new("use", |_| {});
    lab.open("Game.exe");
    assert_eq!(part::windows().len(), 2);
    // Only the screen the pointer is on says what to do.
    assert!(lab.has(0, Role::Text, "Drag over the part to record"));
    assert!(!lab.has(1, Role::Text, "Drag over the part to record"));

    lab.drag(0, (200, 150), (840, 510), false);
    assert_eq!(part::chosen(0), Some(DRAWN));
    // While it is drawn there is nothing in the way.
    assert!(!lab.has(0, Role::Text, "Drag over the part to record"));
    assert!(!lab.has(0, Role::Button, "Use this part"));
    lab.mouse(0, WM_LBUTTONUP, false, (840, 510));
    lab.settle();
    assert!(lab.has(0, Role::Button, "Use this part"));
    let of = lab.shown(0).into_iter().find(|a| a.role == Role::Slider);
    assert_eq!(
        of.and_then(|a| a.value).as_deref(),
        Some("640 by 360 pixels, 200 from the left and 150 from the top")
    );

    let hwnds: Vec<_> = part::windows().iter().map(|w| w.hwnd().unwrap()).collect();
    lab.click(0, "Use this part");
    assert!(!part::is_open());
    for h in hwnds {
        // SAFETY: a plain query.
        let there = unsafe { IsWindow(Some(h)) };
        assert!(!there.as_bool());
    }
    let chosen = here(r"\\.\DISPLAY1", DRAWN);
    assert_eq!(*lab.told.borrow(), [Some(chosen.clone())]);
    assert_eq!(lab.stored().capture_parts.get("game.exe"), Some(&chosen));

    // The next time it is there; for another app it is not.
    lab.open("game.exe");
    assert_eq!(part::chosen(0), Some(DRAWN));
    assert!(lab.has(0, Role::Button, "Use this part"));
    lab.open("other.exe");
    assert_eq!(lab.told.borrow().len(), 2, "the one before is cancelled");
    assert_eq!(part::chosen(0), None);
}

#[test]
fn a_part_may_begin_under_the_words_that_say_what_to_do() {
    let _only = common::exclusive();
    let lab = Lab::new("under", |_| {});
    lab.open("");
    let title = part::snapshot(0)
        .unwrap()
        .elements
        .into_iter()
        .find(|e| e.access.name == "Drag over the part to record")
        .unwrap()
        .rect;
    let scale = part::windows()[0].scale();
    let from = ((title.x * scale) as i32 + 4, (title.y * scale) as i32 + 4);
    lab.drag(0, from, (from.0 + 300, from.1 + 200), true);
    let drawn = Region::new(from.0, from.1, 300, 200);
    assert_eq!(part::chosen(0), Some(drawn));
}

#[test]
fn escape_and_cancel_leave_what_was_kept() {
    let _only = common::exclusive();
    let kept = here(r"\\.\DISPLAY1", DRAWN);
    let was = kept.clone();
    let lab = Lab::new("cancel", move |s| {
        s.capture_parts.insert("game.exe".into(), was);
    });
    lab.open("game.exe");
    // Moved by its middle, then given up.
    lab.drag(0, (500, 300), (560, 330), true);
    assert_eq!(part::chosen(0), Some(Region::new(260, 180, 640, 360)));
    lab.key(0, VK_ESCAPE);
    assert!(!part::is_open());
    lab.open("game.exe");
    // Escape during a drag takes back the drag alone.
    lab.drag(0, (500, 300), (560, 330), false);
    lab.key(0, VK_ESCAPE);
    assert!(part::is_open());
    assert_eq!(part::chosen(0), Some(DRAWN));
    lab.mouse(0, WM_LBUTTONUP, false, (560, 330));
    lab.click(0, "Cancel");
    assert_eq!(*lab.told.borrow(), [None, None]);
    assert_eq!(lab.stored().capture_parts.get("game.exe"), Some(&kept));
}

#[test]
fn the_keyboard_draws_moves_and_uses_it() {
    let _only = common::exclusive();
    let lab = Lab::new("keys", |_| {});
    lab.open("");
    // Nothing is drawn: nothing to use.
    lab.key(0, VK_RETURN);
    assert!(part::is_open());
    lab.key(0, VK_RIGHT);
    assert_eq!(part::chosen(0), Some(Region::new(320, 180, 640, 360)));
    assert!(lab.has(0, Role::Button, "Use this part"));
    assert!(!lab.has(0, Role::Text, "Drag over the part to record"));
    lab.key(0, VK_RIGHT);
    lab.key(0, VK_RETURN);
    let chosen = here(r"\\.\DISPLAY1", Region::new(321, 180, 640, 360));
    assert_eq!(*lab.told.borrow(), [Some(chosen.clone())]);
    assert_eq!(lab.stored().capture_parts.get(""), Some(&chosen));
}

/// For a screenshot the part is taken as soon as it is drawn, however small,
/// and nothing is kept.
#[test]
fn a_picture_is_of_the_first_part_drawn() {
    let _only = common::exclusive();
    let lab = Lab::new("picture", |_| {});
    lab.open_for_a_picture();
    let words = "Drag over the part you want a picture of";
    assert!(lab.has(0, Role::Text, words));
    lab.drag(0, (200, 150), (240, 170), true);
    assert!(!part::is_open());
    let drawn = here(r"\\.\DISPLAY1", Region::new(200, 150, 40, 20));
    assert_eq!(*lab.told.borrow(), [Some(drawn)]);
    assert!(lab.stored().capture_parts.is_empty());
    // A click draws nothing; Escape gives up.
    lab.open_for_a_picture();
    lab.drag(0, (300, 300), (300, 300), true);
    assert!(part::is_open());
    lab.key(0, VK_ESCAPE);
    assert!(!part::is_open());
    assert_eq!(lab.told.borrow().last(), Some(&None));
}

#[test]
fn there_is_one_part_on_one_screen() {
    let _only = common::exclusive();
    let lab = Lab::new("screens", |_| {});
    lab.open("");
    lab.drag(0, (200, 150), (840, 510), true);
    lab.drag(1, (300, 300), (900, 700), true);
    assert_eq!(part::chosen(0), None);
    assert!(!lab.has(0, Role::Button, "Use this part"));
    // In that screen's own pixels, whatever its scale.
    let there = Region::new(300, 300, 600, 400);
    assert_eq!(part::chosen(1), Some(there));
    // A double click inside uses it.
    let at = (600, 500);
    lab.mouse(1, WM_MOUSEMOVE, false, at);
    lab.mouse(1, WM_LBUTTONDOWN, true, at);
    lab.mouse(1, WM_LBUTTONUP, false, at);
    assert!(part::is_open());
    lab.mouse(1, WM_LBUTTONDOWN, true, at);
    lab.mouse(1, WM_LBUTTONUP, false, at);
    lab.settle();
    assert_eq!(*lab.told.borrow(), [Some(here(r"\\.\DISPLAY2", there))]);
}

#[test]
fn one_kept_for_a_screen_that_is_gone_or_smaller_is_not_shown() {
    let _only = common::exclusive();
    let lab = Lab::new("gone", |s| {
        let parts = &mut s.capture_parts;
        parts.insert("a.exe".into(), here(r"\\.\DISPLAY7", DRAWN));
        parts.insert(
            "b.exe".into(),
            here(r"\\.\DISPLAY1", Region::new(1200, 0, 640, 360)),
        );
    });
    for app in ["a.exe", "b.exe"] {
        lab.open(app);
        assert_eq!((part::chosen(0), part::chosen(1)), (None, None), "{app}");
        assert!(lab.has(0, Role::Text, "Drag over the part to record"));
    }
    // Pressed without a drag, nothing is drawn.
    lab.click(0, "Cancel");
    lab.open("");
    lab.mouse(0, WM_LBUTTONDOWN, true, (100, 100));
    lab.mouse(0, WM_LBUTTONUP, false, (100, 100));
    lab.settle();
    assert_eq!(part::chosen(0), None);
    assert!(lab.has(0, Role::Text, tr("Drag over the part to record")));
}

/// What is behind the windows in the pictures: a scene with a dark and a
/// bright half, or a white page of lines.
fn behind(w: u32, h: u32, page: bool) -> Pixels {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    let hills = |x: f32| 0.62 + 0.06 * (x * 7.0).sin() + 0.03 * (x * 19.0).cos();
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let c = if page {
                let line = y % 28 < 9 && (x / 9) % 11 != 3 && u > 0.12 && u < 0.88 && v > 0.08;
                if line {
                    [70.0, 70.0, 74.0]
                } else {
                    [252.0, 252.0, 252.0]
                }
            } else if v > hills(u) {
                let k = (v - hills(u)) * 1.6;
                [38.0 + 40.0 * k, 66.0 - 30.0 * k, 58.0 - 20.0 * k]
            } else {
                let d = ((u - 0.68).powi(2) * 3.0 + (v - 0.34).powi(2) * 1.2).sqrt();
                let sun = (1.0 - d * 2.2).clamp(0.0, 1.0);
                [
                    70.0 + 180.0 * sun + 50.0 * v,
                    92.0 + 130.0 * sun + 30.0 * v,
                    150.0 + 40.0 * sun,
                ]
            };
            bgra.extend([c[2] as u8, c[1] as u8, c[0] as u8, 255]);
        }
    }
    Pixels {
        width: w,
        height: h,
        bgra,
    }
}

/// `scene` under everything the window shows (PrintWindow gives a window
/// without what is behind it).
fn put_under(ui: &Rc<Ui>, scene: Pixels) -> Drawing {
    let window = &part::windows()[0];
    let k = window.scale();
    let size = (scene.width as f32 / k, scene.height as f32 / k);
    let paint: vanta_ui::surface::Paint =
        Box::new(move |dc, s| draw_pixels(dc, &scene, (0.0, 0.0, s.Width, s.Height)));
    let drawing = Drawing::on(ui, k, window.root(), size, paint).unwrap();
    let all = window.root().Children().unwrap();
    all.Remove(drawing.visual()).unwrap();
    all.InsertAtBottom(drawing.visual()).unwrap();
    drawing
}

/// Pictures for the design gate: `VANTA_SHOTS=<folder>`.
#[test]
#[ignore = "pictures for the design gate"]
fn part_shots() {
    let _only = common::exclusive();
    let Some(out) = std::env::var_os("VANTA_SHOTS").map(PathBuf::from) else {
        return;
    };
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    std::fs::create_dir_all(&out).unwrap();
    for (lang, look) in [
        ("en", "dark"),
        ("ar", "light"),
        ("en", "light"),
        ("ar", "dark"),
    ]
    .into_iter()
    .take(if few { 2 } else { 4 })
    {
        let lab = Lab::new("shots", |s| s.appearance = look.into());
        vanta::i18n::set_language(lang);
        let (w, h) = (1536, 864);
        let (x, y) = common::offscreen();
        part::use_fake(Some(vec![Screen {
            name: r"\\.\DISPLAY1".into(),
            rect: RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            scale: 1.25,
        }]));
        let shot = |name: &str, page: bool| {
            let under = put_under(&lab.ui, behind(w as u32, h as u32, page));
            lab.settle();
            let hwnd = part::windows()[0].hwnd().unwrap();
            let image = common::capture(hwnd, false).unwrap();
            let file = out.join(format!("part-{lang}-{look}-{name}.bmp"));
            std::fs::write(file, image.bmp()).unwrap();
            let all = part::windows()[0].root().Children().unwrap();
            all.Remove(under.visual()).unwrap();
        };
        lab.open("");
        shot("1-start", false);
        lab.drag(0, (420, 200), (1130, 600), false);
        shot("2-drawing", false);
        lab.mouse(0, WM_LBUTTONUP, false, (1130, 600));
        shot("3-drawn", false);
        shot("3-drawn-page", true);
        if few {
            continue;
        }
        // As it is while the keyboard has the window.
        let picker = part::picker(0).unwrap();
        picker.pin(Some(Pin::Focus)).unwrap();
        shot("4-keyboard", false);
        shot("4-keyboard-page", true);
        picker.pin(None).unwrap();
        // At the bottom of the screen, small; then the whole of it.
        lab.drag(0, (775, 400), (300, 5000), true);
        lab.drag(0, (200, 463), (420, 700), true);
        shot("5-small-at-the-bottom", false);
        lab.drag(0, (0, 0), (1535, 863), true);
        shot("6-whole", false);
        // As small as it can be.
        lab.drag(0, (1535, 863), (10, 10), true);
        lab.drag(0, (64, 64), (700, 400), true);
        shot("7-least", false);
        shot("7-least-page", true);
    }
}
