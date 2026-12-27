//! A page of the settings window in the app itself, for the pages' tests:
//! a data folder of the test's own, the window off the screen, the
//! overlay and the island off unless the test turns them on. Each test file
//! uses its part of it.
#![allow(unsafe_code, dead_code)]

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta::home::settings::{Content, SettingsWindow};
use vanta::home::App;
use vanta_core::settings::Settings;
use vanta_ui::layout::{NodeId, Rect};
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Access, Checked, Role};
use windows::System::DispatcherQueue;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, SendMessageW, MSG, PM_REMOVE, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
};

use super::common;

pub const VK_RETURN: u16 = 0x0D;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;

pub fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

pub fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// The app with a page open, in a data folder of its own
/// (`VANTA_DATA_DIR`), while it lives.
pub struct Lab {
    pub dir: PathBuf,
    before: Option<std::ffi::OsString>,
    pub app: Rc<App>,
    pub ui: Rc<Ui>,
    pub s: SettingsWindow,
    page: usize,
}

/// A thread has one queue: the last UI's goes once Windows' own threads have
/// let go of it, which some tell this one by messages.
fn last_ones_queue_gone() {
    let until = Instant::now() + Duration::from_secs(5);
    while DispatcherQueue::GetForCurrentThread().is_ok() && Instant::now() < until {
        let mut m = MSG::default();
        // SAFETY: this thread's own messages.
        unsafe {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Lab {
    /// The app with the pages of `content`, page `page` shown; `change`
    /// changes the settings it starts with.
    pub fn new(
        what: &str,
        page: usize,
        content: Content,
        change: impl FnOnce(&mut Settings),
    ) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-page-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let mut s = Settings::default();
        s.language = "en".into();
        s.appearance = "dark".into();
        s.overlay_enabled = false;
        s.island_enabled = false;
        change(&mut s);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        vanta::i18n::set_language(&s.language);
        last_ones_queue_gone();
        App::start(content, Duration::from_secs(30)).unwrap();
        let app = App::running().unwrap();
        app.set_settings_position(common::offscreen());
        app.open_settings().unwrap();
        let ui = app.ui().unwrap();
        ui.motion().force_reduced(Some(true));
        let s = app.settings().unwrap();
        s.choose(page).unwrap();
        settle(&ui);
        wait(&ui, 200);
        Lab {
            dir,
            before,
            app,
            ui,
            s,
            page,
        }
    }

    pub fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }

    pub fn elements(&self) -> Vec<(Access, Rect)> {
        self.s
            .view()
            .snapshot()
            .expect("the page is shown")
            .elements
            .into_iter()
            .map(|e| (e.access, e.rect))
            .collect()
    }

    pub fn all(&self, role: Role) -> Vec<Access> {
        self.elements()
            .into_iter()
            .map(|(a, _)| a)
            .filter(|a| a.role == role)
            .collect()
    }

    pub fn find(&self, role: Role, name: &str) -> Option<Access> {
        self.all(role).into_iter().find(|a| a.name == name)
    }

    pub fn get(&self, role: Role, name: &str) -> Access {
        self.find(role, name)
            .unwrap_or_else(|| panic!("no {role:?} named {name}"))
    }

    pub fn rect(&self, node: NodeId) -> Rect {
        self.elements()
            .into_iter()
            .find(|(a, _)| a.node == node)
            .expect("on the page")
            .1
    }

    pub fn is_on(&self, name: &str) -> bool {
        self.get(Role::Switch, name).checked == Some(Checked::On)
    }

    pub fn send(&self, msg: u32, w: usize, l: isize) {
        let hwnd = self.s.window().hwnd().unwrap();
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))) };
    }

    pub fn rest(&self) {
        wait(&self.ui, 100);
        settle(&self.ui);
    }

    pub fn key(&self, vk: u16) {
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        self.send(WM_KEYUP, usize::from(vk), 0xC000_0001_u32 as i32 as isize);
        self.rest();
    }

    pub fn type_in(&self, text: &str) {
        for c in text.encode_utf16() {
            self.send(WM_CHAR, usize::from(c), 1);
        }
        self.rest();
    }

    pub fn focus(&self, node: NodeId) {
        self.s.window().focus(Some(node), Some(true));
        settle(&self.ui);
    }

    pub fn press(&self, role: Role, name: &str, vk: u16) {
        self.focus(self.get(role, name).node);
        self.key(vk);
    }

    /// Keeps the key down until a button that is held to confirm has done
    /// what it says.
    pub fn hold(&self, role: Role, name: &str, vk: u16) {
        self.focus(self.get(role, name).node);
        self.send(WM_KEYDOWN, usize::from(vk), 1);
        wait(&self.ui, 1000);
        self.send(WM_KEYUP, usize::from(vk), 0xC000_0001_u32 as i32 as isize);
        self.rest();
    }

    pub fn mouse(&self, msg: u32, down: bool, (x, y): (f32, f32)) {
        let k = self.s.window().scale();
        let (x, y) = ((x * k).round() as i32, (y * k).round() as i32);
        self.send(
            msg,
            usize::from(down),
            ((y as u16 as isize) << 16) | (x as u16 as isize),
        );
    }

    pub fn scroll(&self) -> vanta_ui::widgets::scroll::ScrollView {
        self.s.frame(self.page).unwrap().scroll().clone()
    }

    /// Runs the app until `done`, `secs` seconds at most.
    pub fn until(&self, secs: u64, done: impl Fn() -> bool + 'static) -> bool {
        self.ui.run_until(done, Duration::from_secs(secs)).unwrap()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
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
