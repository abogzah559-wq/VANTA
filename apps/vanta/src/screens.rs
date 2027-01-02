//! The screens connected, as every page names them: Windows' own number (the
//! one Settings > Display shows), the screen's name, its size and which is
//! the main one. The main one comes first, then the others by number.
//!
//! A setting remembers a screen by its device path ([`Screen::path`]), which
//! stays its own when screens come, go or change places; neither its place in
//! a list nor its name on the graphics card does. Settings written before
//! that are moved to the screen they mean ([`adopt`]).

use crate::home::weather_pop::isolated;
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use std::sync::Mutex;
use vanta_core::settings::Settings;

/// A screen that shows the desktop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    /// Windows' number for it.
    pub number: u32,
    /// Its device path (`\\?\DISPLAY#…`).
    pub path: String,
    /// Its name on the graphics card now (`\\.\DISPLAY1`).
    pub device: String,
    /// What the screen calls itself.
    pub name: String,
    pub main: bool,
    /// Left, top, right, bottom in desktop pixels.
    pub rect: [i32; 4],
    pub monitor: isize,
}

impl Screen {
    pub fn size(&self) -> (i32, i32) {
        (self.rect[2] - self.rect[0], self.rect[3] - self.rect[1])
    }

    /// Whether `said` names it: by its path, or by its name on the graphics
    /// card, as settings did before.
    pub fn is(&self, said: &str) -> bool {
        !said.is_empty()
            && (self.path.eq_ignore_ascii_case(said) || self.device.eq_ignore_ascii_case(said))
    }

    /// What a setting writes for it: its path; the name on the graphics card
    /// of one Windows gives no path for.
    pub fn id(&self) -> &str {
        if self.path.is_empty() {
            &self.device
        } else {
            &self.path
        }
    }

    /// Its line in a list.
    pub fn line(&self) -> String {
        line(self.number, &self.name, self.size(), self.main)
    }
}

/// What a screen is called on a page: its own name `name`, or what it is when
/// it gave itself none (Windows' name for its output then).
pub fn called(name: &str, built_in: bool) -> &str {
    let none = name.is_empty() || name.starts_with("DISPLAY");
    match (none, built_in) {
        (false, _) => name,
        (true, true) => tr("Built-in screen"),
        (true, false) => tr("Screen"),
    }
}

/// A screen's line: "1. VX2781, 2560 × 1440 (main)".
pub fn line(number: u32, name: &str, (w, h): (i32, i32), main: bool) -> String {
    let words = if main {
        "{}. {}, {} (main)"
    } else {
        "{}. {}, {}"
    };
    let size = crate::home::capture_part::size_text(w, h);
    // A name in Latin letters stays in one piece in an Arabic line.
    let name = if crate::i18n::is_arabic() && name.is_ascii() {
        isolated(name)
    } else {
        name.to_owned()
    };
    trf(words, &[&number, &name, &size])
}

static FAKE: Mutex<Option<Vec<Screen>>> = Mutex::new(None);

/// These are the screens, and Windows is not asked (tests); none: the real
/// ones again.
pub fn use_fake(screens: Option<Vec<Screen>>) {
    *FAKE.lock_safe() = screens;
}

/// The screens connected now, in the order the lists have them.
pub fn all() -> Vec<Screen> {
    let fake = FAKE.lock_safe().clone();
    let mut all = fake.unwrap_or_else(|| {
        crate::display_control::places()
            .into_iter()
            .map(|m| Screen {
                number: m.number,
                path: m.path,
                device: m.device,
                name: called(&m.name, m.built_in).to_owned(),
                main: m.primary,
                rect: m.rect,
                monitor: m.hmonitor,
            })
            .collect()
    });
    all.sort_by_key(|s| (!s.main, s.number));
    all
}

/// The screen of `all` that `said` names.
pub fn find<'a>(all: &'a [Screen], said: &str) -> Option<&'a Screen> {
    all.iter().find(|s| s.is(said))
}

/// The name on the graphics card now of the screen with this path; any other
/// name as it is.
pub fn device(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    find(&all(), path).map_or_else(|| path.to_owned(), |s| s.device.clone())
}

/// The path of the screen with this name on the graphics card, as the
/// settings keep it; of one that is not connected what was given.
pub fn path(device: &str) -> String {
    if device.is_empty() {
        return String::new();
    }
    find(&all(), device).map_or_else(|| device.to_owned(), |s| s.id().to_owned())
}

/// The `n`-th of `all` counted from the left (1 the leftmost; of those one
/// over another the upper first), as the overlay's setting counted them.
fn from_the_left(all: &[Screen], n: u8) -> Option<&Screen> {
    let mut all: Vec<&Screen> = all.iter().collect();
    all.sort_by_key(|s| (s.rect[0], s.rect[1]));
    all.get(usize::from(n).checked_sub(1)?).copied()
}

/// The screen the overlay is on: the chosen one, or the main one while that
/// is not connected.
pub fn overlay<'a>(all: &'a [Screen], o: &vanta_core::overlay::Overlay) -> Option<&'a Screen> {
    find(all, &o.screen)
        .or_else(|| from_the_left(all, o.monitor))
        .or_else(|| all.iter().find(|s| s.main))
        .or_else(|| all.first())
}

/// `s` with each screen it names by a place in a list, or by its name on the
/// graphics card, named by its path instead; `false`: nothing to change. One
/// that is not among `all` keeps its old name until it is connected.
pub fn adopt(s: &mut Settings, all: &[Screen]) -> bool {
    use vanta_capture::source::Pin;
    let mut changed = false;
    let o = &mut s.overlay;
    if o.monitor > 0 && o.screen.is_empty() {
        if let Some(screen) = from_the_left(all, o.monitor) {
            // The main one by its number is that screen, not whichever is
            // the main one.
            o.screen = screen.id().to_owned();
            o.monitor = 0;
            changed = true;
        }
    }
    let by_path = |name: &str| {
        let screen = find(all, name)?;
        (!screen.id().eq_ignore_ascii_case(name)).then(|| screen.id().to_owned())
    };
    let mut pin = Pin::parse(&s.capture_source);
    if let Pin::Screen(name) | Pin::Part { screen: name, .. } = &mut pin {
        if let Some(path) = by_path(name) {
            *name = path;
            s.capture_source = pin.word();
            changed = true;
        }
    }
    for part in s.capture_parts.values_mut() {
        if let Some(path) = by_path(&part.screen) {
            part.screen = path;
            changed = true;
        }
    }
    changed
}

/// The saved settings' screens, moved to their paths ([`adopt`]).
pub fn adopt_saved() {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    if adopt(&mut s, &all()) {
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            crate::log::error("screens", &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three as they stood when the lists counted them each its own way: the
    /// main one in the middle, a turned one at its left, one under it.
    fn three() -> Vec<Screen> {
        let screen = |number: u32, name: &str, rect: [i32; 4]| Screen {
            number,
            path: format!(r"\\?\DISPLAY#{name}#5&1&0&UID{number}#{{e6f07b5f}}"),
            device: format!(r"\\.\DISPLAY{number}"),
            name: name.to_owned(),
            main: rect[0] == 0 && rect[1] == 0,
            rect,
            monitor: number as isize,
        };
        use_fake(Some(vec![
            screen(3, "GF220C", [-1080, 0, 0, 1920]),
            screen(2, "P150FYX", [320, 1440, 2240, 2520]),
            screen(1, "VX2781-2K-PRO", [0, 0, 2560, 1440]),
        ]));
        let list = all();
        assert_eq!(device(&list[2].path), list[2].device);
        assert_eq!(path(&list[2].device), list[2].path);
        for other in ["", r"\.\DISPLAY9"] {
            assert_eq!(
                (device(other).as_str(), path(other).as_str()),
                (other, other)
            );
        }
        use_fake(None);
        list
    }

    #[test]
    fn the_list_has_windows_numbers_and_the_main_screen_first() {
        crate::i18n::set_language("en");
        let all = three();
        let lines: Vec<String> = all.iter().map(Screen::line).collect();
        assert_eq!(
            lines,
            [
                "1. VX2781-2K-PRO, 2560 × 1440 (main)",
                "2. P150FYX, 1920 × 1080",
                "3. GF220C, 1080 × 1920",
            ]
        );
        // One that gives itself no name.
        assert_eq!(called("Studio", true), "Studio");
        assert_eq!(called("DISPLAY1", true), "Built-in screen");
        assert_eq!(called("DISPLAY4", false), "Screen");
    }

    /// A screen chosen by its place from the left is the same screen after,
    /// wherever it stands then.
    #[test]
    fn a_setting_is_moved_to_the_screen_it_means() {
        let all = three();
        let turned = all.iter().find(|s| s.number == 3).unwrap();
        let mut s = Settings::default();
        // "Screen 1" was the leftmost.
        s.overlay.monitor = 1;
        s.capture_source = r"screen:\\.\DISPLAY2".into();
        s.capture_parts.insert(
            "a.exe".into(),
            vanta_core::settings::ScreenPart {
                screen: r"\\.\DISPLAY3".into(),
                w: 640,
                h: 360,
                ..Default::default()
            },
        );
        assert!(adopt(&mut s, &all));
        assert_eq!((s.overlay.monitor, &s.overlay.screen), (0, &turned.path));
        assert_eq!(s.capture_source, format!("screen:{}", all[1].path));
        assert_eq!(s.capture_parts["a.exe"].screen, turned.path);
        assert_eq!(overlay(&all, &s.overlay), Some(turned));
        // Once is enough.
        assert!(!adopt(&mut s.clone(), &all));
        // It is unplugged: the main one, and its choice is kept.
        let without: Vec<Screen> = all.iter().filter(|a| *a != turned).cloned().collect();
        assert!(overlay(&without, &s.overlay).unwrap().main);
        assert!(!adopt(&mut s, &without));
        assert_eq!(s.overlay.screen, turned.path);
    }

    /// With fewer screens than it counted, it waits for them.
    #[test]
    fn a_screen_that_is_not_connected_keeps_its_old_name() {
        let all: Vec<Screen> = three().into_iter().take(1).collect();
        let mut s = Settings::default();
        s.overlay.monitor = 3;
        s.capture_source = r"part:\\.\DISPLAY2:100,200,1280,720".into();
        let was = s.clone();
        assert!(!adopt(&mut s, &all));
        assert_eq!(s, was);
        assert!(overlay(&all, &s.overlay).unwrap().main);
        // No screen chosen: the main one, without a word.
        assert!(!adopt(&mut Settings::default(), &all));
    }
}
