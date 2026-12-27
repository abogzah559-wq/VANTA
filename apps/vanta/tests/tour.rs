//! The first-run tour (`03` F5) in the app itself, with a data folder of
//! the test's own, stand-ins for what it changes in Windows, and its window
//! off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::rc::Rc;
use std::time::Duration;

use page_lab::{settle, wait, Lab, VK_RETURN, VK_RIGHT, VK_SPACE};
use vanta::home::{pages, parts, starts, tour};
use vanta::i18n::{set_language, tr};
use vanta_core::files::Part;
use vanta_core::kit;
use vanta_core::settings::Settings;
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::{Access, Checked, Role};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CLOSE, WM_KEYDOWN, WM_KEYUP};

/// Windows' start of VANTA, which nothing here changes.
struct Starts;

impl starts::Keeper for Starts {
    fn starts(&self) -> Result<bool, String> {
        Ok(true)
    }

    fn set(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

struct Tour {
    lab: Lab,
    _only: std::sync::MutexGuard<'static, ()>,
}

impl Tour {
    fn new(what: &str, change: impl FnOnce(&mut Settings)) -> Tour {
        let only = common::exclusive();
        starts::use_fake(Some(std::sync::Arc::new(Starts)));
        tour::place_at(Some(common::offscreen()));
        let lab = Lab::new(what, pages::overview(), Rc::new(|_, _, _| Ok(())), |s| {
            s.tour_due = true;
            change(s);
        });
        tour::open().unwrap();
        settle(&lab.ui);
        wait(&lab.ui, 200);
        Tour { lab, _only: only }
    }

    fn all(&self) -> Vec<Access> {
        let all = tour::snapshot().expect("the tour shows").elements;
        all.into_iter().map(|e| e.access).collect()
    }

    fn get(&self, role: Role, name: &str) -> Access {
        let all = self.all();
        let found = all.iter().find(|a| a.role == role && a.name == name);
        found.cloned().unwrap_or_else(|| {
            let all: Vec<String> = all
                .iter()
                .map(|a| format!("{:?} {}", a.role, a.name))
                .collect();
            panic!("no {role:?} named {name}: {all:?}")
        })
    }

    fn says(&self, words: &str) -> bool {
        self.all().iter().any(|a| a.name == words)
    }

    fn send(&self, msg: u32, w: usize, l: isize) {
        let hwnd = tour::window().unwrap().hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) };
        settle(&self.lab.ui);
        wait(&self.lab.ui, 120);
    }

    fn press(&self, role: Role, name: &str, vk: u16) {
        let node = self.get(role, name).node;
        tour::window().unwrap().focus(Some(node), Some(true));
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        if tour::is_open() {
            self.send(WM_KEYUP, usize::from(vk), 0xC000_0001_u32 as i32 as isize);
        }
    }
}

impl Drop for Tour {
    fn drop(&mut self) {
        tour::close();
        tour::place_at(None);
        tour::picture_in(None);
        starts::use_fake(None);
        parts::use_fake(None);
    }
}

#[test]
fn the_tour_goes_through_its_four_steps_to_the_settings() {
    let t = Tour::new("tour-steps", |_| {});
    assert!(tour::is_due());
    assert_eq!(tour::tiles().len(), kit::builtin().len());
    t.press(Role::Button, tr("Next"), VK_RETURN);
    assert_eq!(tour::wizard().unwrap().step(), 1);
    t.press(Role::Button, tr("Next"), VK_RETURN);
    assert!(t.says(tr("Open the capture panel")));
    t.press(Role::Button, tr("Back"), VK_RETURN);
    assert_eq!(tour::wizard().unwrap().step(), 1);
    t.press(Role::Button, tr("Next"), VK_RETURN);
    t.press(Role::Button, tr("Next"), VK_RETURN);
    assert!(t.says(tr("You are set")));
    t.press(Role::Button, tr("Open VANTA"), VK_RETURN);
    assert!(!tour::is_open());
    // Seen once is enough.
    assert!(!tour::is_due());
    assert!(!t.lab.stored().tour_due);
}

#[test]
fn a_choice_in_the_tour_is_on_at_once() {
    let t = Tour::new("tour-choices", |_| {});
    let all = kit::builtin();
    let dark = all.iter().position(|k| k.id == "obsidian").unwrap();
    t.press(Role::Button, tr(&all[dark].name), VK_SPACE);
    let s = t.lab.stored();
    assert!(all[dark].worn(&s));
    // Its card says so, in the window as it was made again.
    let chosen = t.get(Role::Button, tr(&all[dark].name));
    assert!(chosen.selected == Some(true) || chosen.checked == Some(Checked::On));
    t.press(Role::Button, tr("Next"), VK_RETURN);
    // The arrows choose as they go: from violet over blue to teal, and the
    // keyboard stays on the row while the window is made again in between.
    t.press(Role::RadioButton, tr("Violet"), VK_RIGHT);
    assert_eq!(t.get(Role::RadioButton, tr("Blue")).selected, Some(true));
    t.send(WM_KEYDOWN, usize::from(VK_RIGHT), 1);
    assert_eq!(t.get(Role::RadioButton, tr("Teal")).selected, Some(true));
    let accent = t.lab.stored().accent.expect("an accent");
    // The step stays where it was while the window takes the colour on.
    assert_eq!(tour::wizard().unwrap().step(), 1);
    assert_ne!(Some(accent), all[dark].accent);
}

/// Installed without capture, its shortcuts are not worth knowing.
#[test]
fn a_part_that_was_left_out_has_no_shortcuts_in_the_tour() {
    parts::use_fake(Some((Part::Capture, parts::Why::NotChosen)));
    let t = Tour::new("tour-parts", |_| {});
    for _ in 0..2 {
        t.press(Role::Button, tr("Next"), VK_RETURN);
    }
    assert!(!t.says(tr("Open the capture panel")));
    assert!(t.says(tr("VANTA's panic key")));
}

#[test]
fn closing_the_tour_ends_it_for_good() {
    let t = Tour::new("tour-closed", |_| {});
    t.send(WM_CLOSE, 0, 0);
    assert!(!tour::is_open());
    assert!(!t.lab.stored().tour_due);
}

#[test]
fn the_tour_is_only_for_a_first_install() {
    let _only = common::exclusive();
    let lab = Lab::new(
        "tour-not",
        pages::overview(),
        Rc::new(|_, _, _| Ok(())),
        |_| {},
    );
    assert!(!tour::is_due());
    drop(lab);
}

/// `VANTA_SHOTS=<folder> cargo test -p vanta --test tour tour_shots --
/// --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn tour_shots() {
    let to = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    for (code, theme, look) in [
        ("ar", Theme::Dark, "ar-dark"),
        ("ar", Theme::Light, "ar-light"),
        ("en", Theme::Dark, "en-dark"),
        ("en", Theme::Light, "en-light"),
    ] {
        tour::picture_in(Some(theme));
        let t = Tour::new("tour-shots", |s| {
            s.language = code.into();
            s.appearance = if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            }
            .into();
        });
        for step in 0..4 {
            tour::wizard().unwrap().go(step).unwrap();
            settle(&t.lab.ui);
            wait(&t.lab.ui, 400);
            let hwnd = tour::window().unwrap().hwnd().unwrap();
            let image = common::capture(hwnd, false).unwrap();
            std::fs::write(format!("{to}/tour-{}-{look}.bmp", step + 1), image.bmp()).unwrap();
        }
        drop(t);
        set_language("en");
        std::thread::sleep(Duration::from_millis(50));
    }
}
