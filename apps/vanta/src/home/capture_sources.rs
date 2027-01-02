//! What is captured (`05` C1, C8): by itself the game in front, or else the
//! screen the pointer is on; or always one screen, one part of a screen, or
//! one window. The Capture page and the capture panel list the same.
//!
//! A screen and a part are kept in the settings
//! ([`Settings::capture_source`]). A window is gone with its program, so
//! one that is chosen counts until it closes or VANTA ends, and is written
//! nowhere.
//!
//! [`Settings::capture_source`]: vanta_core::settings::Settings::capture_source

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta_capture::source::{Area, Pin};
use vanta_core::settings::Settings;
use vanta_shell::tracker::{self, WindowTracker};
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::capture_apps::Looks;
use super::capture_page::{again, save, saved, Spots};
use super::weather_pop::isolated;
use super::{capture_part, capture_video};
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;

/// The windows listed at most, and the letters of a window's title.
const WINDOWS: usize = 12;
const LETTERS: usize = 36;
/// How long another list of windows waits while something on the page is
/// open or held.
const LATER: Duration = Duration::from_millis(500);

/// The window chosen, until it closes or VANTA ends.
static WINDOW: Mutex<Option<isize>> = Mutex::new(None);

/// A screen: its name on the graphics card, and its line in the list
/// ([`crate::screens`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub number: u32,
    pub line: String,
}

/// What there is to capture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct There {
    /// The main one first.
    pub screens: Vec<Screen>,
    /// Each with its title.
    pub windows: Vec<(isize, String)>,
}

thread_local! {
    static FAKE: RefCell<Option<There>> = const { RefCell::new(None) };
}

/// Tests: this is what there is, and Windows is not asked.
pub fn use_fake(there: Option<There>) {
    // What is chosen is written as it is called here.
    crate::screens::use_fake(there.as_ref().map(|_| Vec::new()));
    FAKE.with(|f| *f.borrow_mut() = there);
    *WINDOW.lock_safe() = None;
}

/// What there is to capture now.
pub fn there() -> There {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return fake;
    }
    There {
        screens: connected(),
        windows: windows(),
    }
}

/// The screens there are now, the main one first.
fn connected() -> Vec<Screen> {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return fake.screens;
    }
    let all = crate::screens::all().into_iter();
    let screens = all.map(|s| Screen {
        line: s.line(),
        number: s.number,
        name: s.device,
    });
    screens.collect()
}

/// The windows the taskbar shows, but VANTA's own and those that are
/// minimized: nothing of one is drawn.
fn windows() -> Vec<(isize, String)> {
    let own = std::process::id();
    let all = WindowTracker::default().list();
    let seen = all.into_iter().filter(|w| !w.minimized);
    seen.map(|w| w.hwnd)
        .filter(|&h| vanta_capture::win::process_of(h) != Some(own))
        .map(|h| (h, tracker::title(h)))
        .filter(|(_, title)| !title.trim().is_empty())
        .take(WINDOWS)
        .collect()
}

/// What the user chose.
pub fn pin() -> Pin {
    match *WINDOW.lock_safe() {
        Some(handle) => Pin::Window(handle),
        None => renamed(Pin::parse(&saved().capture_source), crate::screens::device),
    }
}

/// `pin` with its screen's name through `name`: the settings have its path,
/// what is captured goes by its name on the graphics card.
fn renamed(mut pin: Pin, name: impl Fn(&str) -> String) -> Pin {
    if let Pin::Screen(said) | Pin::Part { screen: said, .. } = &mut pin {
        *said = name(said);
    }
    pin
}

/// A line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub label: String,
    /// Nothing: a part is drawn first.
    pub pin: Option<Pin>,
}

/// The first letters of a title.
fn short(title: &str) -> String {
    let title = title.trim();
    if title.chars().count() <= LETTERS {
        return title.to_owned();
    }
    let cut: String = title.chars().take(LETTERS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A part's size and its screen.
fn part_words(there: &There, screen: &str, area: Area) -> String {
    let size = capture_part::size_text(area.w as i32, area.h as i32);
    match there.screens.iter().find(|s| s.name == screen) {
        Some(s) if there.screens.len() > 1 => trf("{} on screen {}", &[&size, &s.number]),
        _ => trf("{} of the screen", &[&size]),
    }
}

/// The lines to choose from: by itself, each screen, the part that is
/// chosen, another part, each window.
pub fn lines(there: &There, pin: &Pin) -> Vec<Line> {
    let line = |label: String, pin| Line { label, pin };
    let mut lines = vec![line(tr("Automatic").to_owned(), Some(Pin::Auto))];
    for s in &there.screens {
        lines.push(line(s.line.clone(), Some(Pin::Screen(s.name.clone()))));
    }
    if let Pin::Part { screen, area } = pin {
        lines.push(line(part_words(there, screen, *area), Some(pin.clone())));
    }
    lines.push(line(tr("A part of the screen…").to_owned(), None));
    for (handle, title) in &there.windows {
        lines.push(line(isolated(&short(title)), Some(Pin::Window(*handle))));
    }
    lines
}

/// The line that is chosen: what is there no longer is as if nothing were.
pub fn chosen(lines: &[Line], pin: &Pin) -> usize {
    let is_it = |l: &Line| l.pin.as_ref() == Some(pin);
    lines.iter().position(is_it).unwrap_or_default()
}

/// What the choice means.
pub fn about(there: &There, pin: &Pin) -> String {
    let connected = |name: &str| there.screens.iter().any(|s| s.name == name);
    match pin {
        Pin::Screen(name) if connected(name) => tr("All that is on it, games too.").to_owned(),
        Pin::Part { screen, .. } if connected(screen) => {
            tr("All that is on this part, whatever window it is.").to_owned()
        }
        Pin::Screen(_) | Pin::Part { .. } => {
            tr("Its screen isn't connected: until it is, the choice is automatic.").to_owned()
        }
        Pin::Window(handle) if there.windows.iter().any(|w| w.0 == *handle) => {
            tr("This window alone, until it closes. Then it is automatic again.").to_owned()
        }
        Pin::Auto | Pin::Window(_) => {
            tr("The game in front, when it fills the screen, or else the screen the pointer is on. For a game in a window, choose its window here, or “In chosen apps” in Instant replay.")
                .to_owned()
        }
    }
}

/// This is captured from now on.
pub fn set(pin: &Pin) {
    *WINDOW.lock_safe() = match pin {
        Pin::Window(handle) => Some(*handle),
        _ => None,
    };
    let kept = renamed(pin.clone(), crate::screens::path);
    save(|s| s.capture_source = kept.word());
    // Its screen may be another: its size, and what it shows a second.
    if let Some(ui) = Ui::current() {
        capture_video::read(&ui, || {
            again();
            super::capture_panel::settings_changed(&saved());
        });
    }
}

/// The row that says what is captured, and the pointer's.
pub struct Controls {
    row: SettingRow,
    select: Select,
    there: There,
    lines: Vec<Line>,
    cursor: Toggle,
    /// The window's lists and menus.
    layer: Layer,
    /// Another list waits already ([`LATER`]).
    waits: Cell<bool>,
    /// The windows are listed again when there are others.
    _looks: Option<Looks>,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let pin = pin();
        let drawn = matches!(pin, Pin::Part { .. })
            && !self.lines.iter().any(|l| l.pin.as_ref() == Some(&pin));
        // A part that was drawn just now is in the list once that is made
        // again, and so is a screen that came or went.
        if drawn || connected() != self.there.screens {
            again();
        }
        self.select.set_chosen(Some(chosen(&self.lines, &pin)))?;
        let says = about(&self.there, &pin);
        self.row.set_text(tr("What is captured"), Some(&says))?;
        self.cursor.set_on(s.capture_cursor)
    }

    /// Whether there is something else to choose from now. The page is made
    /// again for it: not under the user's hand.
    fn follow(&self) {
        let now = there();
        let handles = |t: &There| t.windows.iter().map(|w| w.0).collect::<Vec<_>>();
        let same = now.screens == self.there.screens && handles(&now) == handles(&self.there);
        if same || self.waits.get() {
            return;
        }
        let settings = super::App::running().and_then(|a| a.settings());
        let held = settings.is_some_and(|s| s.window().pressed().is_some());
        if !held && !self.layer.any_open() {
            return again();
        }
        self.waits.set(true);
        let later = Ui::current().map(|ui| {
            ui.after(LATER, || {
                if let Some(c) = super::capture_page::sources() {
                    c.waits.set(false);
                    c.follow();
                }
            })
        });
        if let Some(Err(e)) = later {
            crate::log::error("capture page", &e);
        }
    }
}

/// The windows there are now are others.
pub fn windows_changed() {
    if let Some(c) = super::capture_page::sources() {
        c.follow();
    }
}

/// The labels of `lines`, for a list of them.
pub(super) fn labels(lines: &[Line]) -> Vec<String> {
    lines.iter().map(|l| l.label.clone()).collect()
}

/// Line `i` was chosen; `app` is what a part is drawn for ([`draw`]), and
/// `done` runs once that is over.
pub(super) fn choose(lines: &[Line], i: usize, app: &str, done: impl FnOnce() + 'static) {
    match lines.get(i).map(|l| &l.pin) {
        Some(Some(pin)) => {
            set(pin);
            done();
        }
        Some(None) => draw(app, done),
        None => {}
    }
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let there = there();
    let lines = lines(&there, &pin());
    let title = tr("What is captured");
    let select = Select::new(&cx, &layer, b.tree(), title, &labels(&lines), None)?;
    select.on_change({
        let lines = lines.clone();
        move |i| choose(&lines, i, "", super::capture_page::shown_again)
    });
    let row = spots.row(b, "What is captured", select.node())?;
    let cursor = spots.switch(
        b,
        "Mouse pointer",
        tr("Shown in videos and in screenshots."),
    )?;
    cursor.1.on_change(|on| save(|s| s.capture_cursor = on));
    let rows = vec![row.clone(), cursor.0];
    let group = SettingGroup::new(&cx, b.tree(), tr("Sources"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    b.live(select.clone());
    let poster = cx.ui.poster()?;
    let is_fake = FAKE.with(|f| f.borrow().is_some());
    let looks = (!is_fake).then(|| {
        Looks::new(Arc::new(move || {
            poster.post_quiet(windows_changed);
        }))
    });
    Ok(Controls {
        row,
        select,
        there,
        lines,
        cursor: cursor.1,
        layer,
        waits: Cell::new(false),
        _looks: looks,
    })
}

/// Has the user draw the part, beginning from the one drawn last for `app`
/// (its file name; empty: none), and takes that; `done` once it is over,
/// whatever came of it.
pub fn draw(app: &str, done: impl FnOnce() + 'static) {
    let drawn = move |part: Option<vanta_core::settings::ScreenPart>| {
        if let Some(part) = part {
            let (screen, area) = super::capture_host::placed(&part);
            set(&Pin::Part { screen, area });
        }
        done();
    };
    if let Err(e) = capture_part::open(app, drawn) {
        crate::log::error("capture", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two() -> There {
        let screen = |number: u32| Screen {
            name: format!(r"\\.\DISPLAY{number}"),
            number,
            line: format!("{number}. Studio, 1920 × 1080"),
        };
        There {
            screens: vec![screen(1), screen(2)],
            windows: vec![(7, "Notes".into()), (8, "x".repeat(60))],
        }
    }

    #[test]
    fn what_there_is_is_listed_and_what_was_chosen_is_marked() {
        let there = two();
        let all = lines(&there, &Pin::Auto);
        assert_eq!(all.len(), 6);
        assert_eq!(all[3].pin, None, "a part is drawn");
        assert!(all[5].label.contains('…') && all[5].label.chars().count() <= LETTERS + 2);
        assert_eq!(chosen(&all, &Pin::Screen(r"\\.\DISPLAY2".into())), 2);
        assert_eq!(chosen(&all, &Pin::Window(8)), 5);
        // It closed: by itself again.
        assert_eq!(chosen(&all, &Pin::Window(9)), 0);
        let part = Pin::Part {
            screen: r"\\.\DISPLAY2".into(),
            area: Area::new(0, 0, 640, 480),
        };
        let all = lines(&there, &part);
        assert_eq!((all.len(), chosen(&all, &part)), (7, 3));
        assert!(all[3].label.contains("640") && all[3].label.contains('2'));
    }

    /// The settings have a screen's path, the recorder its name on the
    /// graphics card, which another screen may have the next time.
    #[test]
    fn a_choice_is_kept_by_its_screens_path() {
        let path = |said: &str| said.replace(r"\\.\DISPLAY2", r"\\?\DISPLAY#AOC#1");
        let screen = renamed(Pin::Screen(r"\\.\DISPLAY2".into()), path);
        assert_eq!(screen.word(), r"screen:\\?\DISPLAY#AOC#1");
        assert_eq!(Pin::parse(&screen.word()), screen);
        let area = Area::new(0, 0, 640, 480);
        let screen = r"\\.\DISPLAY2".to_owned();
        let part = renamed(Pin::Part { screen, area }, path);
        assert_eq!(part.word(), r"part:\\?\DISPLAY#AOC#1:0,0,640,480");
        assert_eq!(renamed(Pin::Window(7), path), Pin::Window(7));
    }

    #[test]
    fn what_a_choice_means_goes_by_what_is_there() {
        let there = two();
        let auto = about(&there, &Pin::Auto);
        assert_eq!(about(&there, &Pin::Window(9)), auto);
        assert_ne!(about(&there, &Pin::Window(7)), auto);
        let here = about(&there, &Pin::Screen(r"\\.\DISPLAY1".into()));
        let away = about(&there, &Pin::Screen(r"\\.\DISPLAY9".into()));
        assert_ne!(here, away);
    }
}
