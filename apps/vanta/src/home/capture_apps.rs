//! The apps to choose from on the Capture page: whose sound is left out of
//! recordings (`05` C3), those with sound now, as Windows' own mixer lists
//! them; whom the instant replay is for (`05` C5) and who is recorded
//! without being asked for (C6), those with a window now. In each list also
//! those met since the page was made, and those chosen already.
//!
//! An app is kept by its program's path, for its name and its icon; what
//! tells one from another is the file's name, which stays when an app
//! brings itself up to date in a new folder.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use vanta_ui::widgets::picture::Pixels;
use vanta_ui::Ui;

use vanta_shell::audio::{self, Watch};
use vanta_shell::tracker::WindowTracker;

use crate::lock_ext::LockSafe;

/// Which apps are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    /// Those with sound.
    Sound,
    /// Those with a window.
    Windows,
}

/// Follows a list until it is let go.
pub struct Follows {
    _sound: Option<Watch>,
    _windows: Option<Looks>,
}

/// While it is there, the windows are looked at when they change.
pub(super) struct Looks(Look);

pub(super) type Look = Arc<dyn Fn() + Send + Sync>;
static LOOKS: Mutex<Vec<Look>> = Mutex::new(Vec::new());

impl Looks {
    pub(super) fn new(look: Look) -> Self {
        LOOKS.lock_safe().push(Arc::clone(&look));
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            crate::hub::on_window_change(|| {
                let looks = LOOKS.lock_safe().clone();
                for look in looks {
                    look();
                }
            });
            crate::hub::start_saved();
        });
        Self(look)
    }
}

impl Drop for Looks {
    fn drop(&mut self) {
        LOOKS.lock_safe().retain(|l| !Arc::ptr_eq(l, &self.0));
    }
}

/// The programs with a window now, told as [`crate::hub::Front`] tells the
/// one in front. Windows' own desktop, folders and frames are no choice.
fn with_a_window() -> Vec<(String, String)> {
    const NONE: [&str; 2] = ["explorer.exe", "applicationframehost.exe"];
    let windows = WindowTracker::default().list();
    let path = |hwnd: isize| {
        let pid = vanta_capture::win::process_of(hwnd)?;
        vanta_shell::tracker::process_image(pid)
    };
    let paths = windows.iter().filter_map(|w| path(w.hwnd));
    let apps = paths.filter(|p| !NONE.contains(&file_of(p).as_str()));
    apps.map(|p| (p, String::new())).collect()
}

/// An app in the list.
#[derive(Debug, Clone)]
pub struct App {
    /// Its program.
    pub path: String,
    pub name: String,
    pub icon: Option<Rc<Pixels>>,
    /// It may be captured from inside (`05` C7): false until it was read.
    pub may_enter: bool,
}

impl App {
    /// What its row shows, to tell a list from another.
    pub(super) fn told(&self) -> String {
        let read = self.icon.is_some();
        format!("{}|{}|{read}|{}", self.path, self.name, self.may_enter)
    }
}

/// The name of the program's file, small: what an app is known by.
pub fn file_of(path: &str) -> String {
    let name = Path::new(path).file_name();
    name.map_or_else(String::new, |n| n.to_string_lossy().to_lowercase())
}

/// Whether these two are the same app.
pub fn same(a: &str, b: &str) -> bool {
    file_of(a) == file_of(b)
}

/// What the app at `path` is called, as far as is known.
pub(super) fn name_of(path: &str) -> String {
    let known = STATE.with(|s| {
        let s = s.borrow();
        let its = s.known.iter().find(|a| same(&a.path, path));
        its.map(|a| a.name.clone())
    });
    known.unwrap_or_else(|| plain_name(path))
}

/// The name in a program's file, where `known` is only the file's own.
pub(super) fn read_name(path: &str, known: String) -> String {
    if known != plain_name(path) {
        return known;
    }
    let told = crate::app_names::file_description(path);
    told.filter(|n| !n.trim().is_empty()).unwrap_or(known)
}

/// What a program's file is called while nothing better is known.
fn plain_name(path: &str) -> String {
    let stem = Path::new(path).file_stem();
    stem.map_or_else(|| path.to_owned(), |s| s.to_string_lossy().into_owned())
}

/// An app as it was read off the UI thread.
struct Read {
    path: String,
    name: String,
    icon: Option<Pixels>,
    may_enter: bool,
}

#[derive(Default)]
struct State {
    /// The apps read, by [`file_of`].
    known: Vec<App>,
    /// Those of each list now or since the page was made.
    met: [Vec<String>; 2],
    fake: Option<Vec<(String, String)>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Tests: these apps (program, name) have sound and a window, and Windows
/// is not asked.
pub fn use_fake(apps: Option<&[(&str, &str)]>) {
    let own = |(p, n): &(&str, &str)| ((*p).to_owned(), (*n).to_owned());
    STATE.with(|s| {
        *s.borrow_mut() = State {
            fake: apps.map(|a| a.iter().map(own).collect()),
            ..State::default()
        };
    });
}

/// The apps to list, by name: those met and those in `chosen`.
pub fn listed(of: Of, chosen: &[String]) -> Vec<App> {
    STATE.with(|s| {
        let s = s.borrow();
        let mut all: Vec<App> = Vec::new();
        for path in s.met[of as usize].iter().chain(chosen) {
            if path.is_empty() || all.iter().any(|a| same(&a.path, path)) {
                continue;
            }
            let known = s.known.iter().find(|a| same(&a.path, path));
            all.push(known.cloned().unwrap_or_else(|| App {
                path: path.clone(),
                name: plain_name(path),
                icon: None,
                may_enter: false,
            }));
        }
        all.sort_by_key(|a| a.name.to_lowercase());
        all
    })
}

/// Reads the apps `of` now and from then on, with their icons at `look`
/// (pixels, and whether Windows is light), and those `chosen`; `changed`
/// when the list is other than it was. Until it is let go.
pub fn watch(
    ui: &Rc<Ui>,
    of: Of,
    look: (u32, bool),
    chosen: Vec<String>,
    changed: impl Fn() + Clone + Send + Sync + 'static,
) -> Option<Follows> {
    let poster = ui.poster().ok()?;
    if let Some(fake) = STATE.with(|s| s.borrow().fake.clone()) {
        let read = |(path, name): &(String, String)| Read {
            path: path.clone(),
            name: name.clone(),
            icon: vanta_shell::icons::generic_app_icon(look.0).map(pixels),
            may_enter: super::capture_inside::may_enter(path),
        };
        let met = fake.iter().map(|(p, _)| p.clone()).collect();
        let read = fake.iter().map(read).collect();
        poster.post(move || took(of, met, read, &changed));
        return None;
    }
    let poster = Arc::new(poster);
    let own = std::env::current_exe().ok();
    let own = own.map(|p| file_of(&p.to_string_lossy()));
    // What this watch has read already: asked for once each.
    let asked = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let look_at = move |found: Vec<(String, String)>, met: bool| {
        let new: Vec<(String, String)> = {
            let mut asked = asked.lock().unwrap_or_else(|e| e.into_inner());
            let is_new = |(p, _): &(String, String)| {
                let file = file_of(p);
                let new = !file.is_empty() && Some(&file) != own.as_ref() && !asked.contains(&file);
                if new {
                    asked.push(file);
                }
                new
            };
            found.into_iter().filter(is_new).collect()
        };
        if new.is_empty() {
            return;
        }
        let (poster, changed) = (Arc::clone(&poster), changed.clone());
        // Icons come from the drive: not on the sound's own thread.
        let started = std::thread::Builder::new()
            .name("vanta-capture-apps".into())
            .spawn(move || {
                let _com = crate::desktop_icons::Com::new();
                let paths = new.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
                let read = new.into_iter().map(|(p, n)| read_app(p, n, look)).collect();
                let paths = if met { paths } else { Vec::new() };
                poster.post(move || took(of, paths, read, &changed));
            });
        if let Err(e) = started {
            crate::log::error("capture page", &e);
        }
    };
    look_at(
        chosen.into_iter().map(|p| (p, String::new())).collect(),
        false,
    );
    if of == Of::Windows {
        let look: Look = Arc::new(move || look_at(with_a_window(), true));
        look();
        return Some(Follows {
            _sound: None,
            _windows: Some(Looks::new(look)),
        });
    }
    let sound = audio::watch_apps(move |apps| {
        let with_sound = apps.iter().filter(|a| !a.is_system);
        look_at(
            with_sound
                .map(|a| (a.exe.clone(), a.name.clone()))
                .collect(),
            true,
        );
    });
    Some(Follows {
        _sound: Some(sound),
        _windows: None,
    })
}

/// Its name and its icon, from its file.
fn read_app(path: String, name: String, (px, light): (u32, bool)) -> Read {
    let named = |n: &String| !n.trim().is_empty();
    let name = Some(name)
        .filter(named)
        .or_else(|| crate::app_names::file_description(&path).filter(named))
        .unwrap_or_else(|| plain_name(&path));
    let icon = vanta_shell::icons::load_icon(&path, px, light)
        .ok()
        .or_else(|| vanta_shell::icons::generic_app_icon(px));
    let icon = icon.map(pixels);
    Read {
        may_enter: super::capture_inside::may_enter(&path),
        path,
        name,
        icon,
    }
}

fn pixels(i: vanta_shell::icons::IconImage) -> Pixels {
    Pixels {
        width: i.width,
        height: i.height,
        bgra: i.bgra,
    }
}

/// What was read is kept; the page follows.
fn took(of: Of, met: Vec<String>, read: Vec<Read>, changed: &impl Fn()) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        for r in read {
            let had = s.known.iter().position(|a| same(&a.path, &r.path));
            let had = had.map(|i| s.known.remove(i).name);
            // The two lists call some programs by other names: the first
            // one stays, or each would have the page made again in turn.
            let had = had.filter(|n| *n != plain_name(&r.path));
            s.known.push(App {
                path: r.path,
                name: had.unwrap_or(r.name),
                icon: r.icon.map(Rc::new),
                may_enter: r.may_enter,
            });
        }
        let all = &mut s.met[of as usize];
        for path in met {
            if !all.iter().any(|m| same(m, &path)) {
                all.push(path);
            }
        }
    });
    changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_listed_once_wherever_its_program_is() {
        use_fake(None);
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.met[0] = vec![r"C:\Chat\app-2\Chat.exe".into(), r"C:\Game\game.exe".into()];
            s.known = vec![App {
                path: r"C:\Chat\app-2\Chat.exe".into(),
                name: "Chat".into(),
                icon: None,
                may_enter: true,
            }];
        });
        let out = [
            r"C:\Chat\app-1\chat.exe".into(),
            r"D:\Music\Tunes.exe".into(),
        ];
        let names = |of| listed(of, &out).into_iter().map(|a| a.name);
        assert!(names(Of::Sound).eq(["Chat", "game", "Tunes"]));
        assert!(names(Of::Windows).eq(["Chat", "Tunes"]));
        use_fake(None);
    }

    /// An app in both lists, called otherwise in each: the page was made
    /// again without end.
    #[test]
    fn an_app_keeps_the_name_it_was_first_given() {
        use_fake(None);
        let path = r"C:\Tool\tool.exe";
        let named = |of, name: &str| {
            let read = Read {
                path: path.into(),
                name: name.into(),
                icon: None,
                may_enter: true,
            };
            took(of, vec![path.into()], vec![read], &|| {});
            name_of(path)
        };
        // Its file's own name is only for as long as there is no better.
        assert_eq!(named(Of::Windows, "tool"), "tool");
        assert_eq!(named(Of::Sound, "The Tool"), "The Tool");
        assert_eq!(named(Of::Windows, "The Tool.exe"), "The Tool");
        assert_eq!(named(Of::Windows, "tool"), "The Tool");
        use_fake(None);
    }
}
