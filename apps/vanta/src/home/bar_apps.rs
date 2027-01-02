//! The apps on the VANTA bar (`04` S1.3): one button an app, as Windows
//! 11's taskbar shows them (`_dev/research/taskbar-parity.md`). Pinned apps
//! come first in the order the user gave them, then the apps that are not
//! pinned in the order they opened ([`vanta_shell::order`]); every screen's
//! bar shows them all. The order is kept in `<data>\bar-pins.json`; the
//! first time, Windows' own pins are read ([`vanta_shell::pins`]).
//!
//! What a button does:
//! - a click opens an app that has no window, brings its window forward
//!   (restored if minimised), or minimises it when it is in front; of
//!   several windows, the one in front last (`04` S1.5 gives them
//!   thumbnails);
//! - a middle click or Shift+click opens a new instance; with "Middle
//!   click closes the app" on (`07` P2's handy extras) a middle click on a
//!   running app closes the window of it used last instead;
//! - Ctrl+click and each notch of the wheel bring its windows forward in
//!   turn;
//! - a drag moves it, the others sliding aside (`m.move`); let go off the
//!   bar, nothing changes;
//! - a shortcut to a program dropped on the bar is pinned where it fell,
//!   and a file held over a running app brings its window forward
//!   ([`super::bar_drop`]).
//!
//! When the bar's other elements leave no room for them all, the last apps
//! go behind a "More apps" button at the row's end, as on Windows 11: it
//! opens their list over itself, where a click brings an app forward and a
//! right-click opens the app's own menu.
//!
//! A button shows its app's icon, from the shell at the size it is drawn
//! (`04` S1.4 gives the bar its own), and Windows 11's marks: a short line
//! under a running app, a plate and a longer accent line under the app in
//! front, a second plate's edge when it has several windows.
//!
//! `#![allow(unsafe_code)]`: an app's name is asked of the shell, and a
//! bar's screen of Windows.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use super::bar_motion::{self, IconMotion};
use super::bar_parts::Metrics;
use crate::i18n::tr;
use vanta_core::bar_look::{Labels, Mark, MarkSide};
use vanta_shell::browser_profiles;
use vanta_shell::grouping::{self, Pin};
use vanta_shell::icon_cache::{self, AppVisual, IconCache};
use vanta_shell::icons::{self, IconImage};
use vanta_shell::jumplist::{self, Target};
use vanta_shell::order::{self, Click, Order};
use vanta_shell::tasks::{App, Model};
use vanta_shell::{ending, launcher, pins, properties, tracker};
use vanta_ui::glass::{Backdrop, Plate as GlassPlate};
use vanta_ui::icon::{self, Icon, LUCIDE_BOX};
use vanta_ui::input::{By, Event, Interactive};
use vanta_ui::layout::{Align, Axis, Justify, Kind, NodeId, Props, Rect, Size, Stack, Tree};
use vanta_ui::motion::{Animated, Prop};
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::text::Style;
use vanta_ui::tokens::icon::{BOX, STROKE};
use vanta_ui::tokens::motion::{LEAVE_SHARE, MOVE, POP, REDUCED_FADE};
use vanta_ui::tokens::{soft, space, status, Theme, DANGER, LINE_STRONG, TEXT_PRIMARY};
use vanta_ui::ui::Poster;
use vanta_ui::widgets::menu::Item;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::tip::Tips;
use vanta_ui::widgets::{Access, Base, Context, Drawing, Look, Plate, Role, Widget, CLEAR};
use vanta_ui::{WeakWindow, Window};
use windows::core::{h, Interface, Result};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEWHEEL,
};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

// Windows 11's taskbar, DIPs (`_dev/research/taskbar-parity.md`). An
// app's width along the bar, its plate and its icon are the look's
// (`super::bar_parts::Metrics`): Windows 11's 44, 40 and 24 by default.

/// The sizes the bars' look gives now.
fn metrics() -> Metrics {
    Metrics::of(&super::bar_parts::current())
}

/// Windows' taskbar icon, DIPs. At this size or smaller an app's icon is
/// what Windows' taskbar draws (its picture for that pixel size); larger,
/// its largest picture made smaller, as sharp as `04` S1.4 measures.
const WINDOWS_ICON: f32 = 24.0;
/// With several windows, a second plate's edge shows past the first.
const STACK: f32 = 4.0;
/// An app's name beside its icon, as the look's labels say (`04` S1.8):
/// as Windows 11's taskbar shows a window's title beside its icon when its
/// buttons are not combined (measured in the VM at 100 %): 8 DIPs after
/// the icon, 10 before the button's end, the button at most 180 wide at
/// Windows' sizes (the name 128), cut there without an ellipsis, in
/// Segoe UI 12 (the caption style).
pub const NAME_GAP: f32 = space::SCALE[2];
pub const NAME_END: f32 = 10.0;
const NAME_MAX: f32 = 128.0;

/// `wParam`'s keys with a mouse message.
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
/// One notch of the wheel.
const WHEEL_DELTA: i32 = 120;

/// The apps, their windows and what is known of them, for every screen's
/// bar.
#[derive(Default)]
struct Shared {
    order: Order,
    model: Model,
    /// What is known of the pins, to tell which windows are theirs.
    known: Vec<Pin>,
    /// The identity Windows gives the windows without a pin of their own.
    named: HashMap<isize, Named>,
    /// Where the pins are kept (none: nowhere to keep them).
    file: Option<PathBuf>,
    /// Each screen's buttons.
    live: Vec<Weak<Inner>>,
    /// The room each bar's window left its row last, and the app that had
    /// the row's last place then: a row made again starts with them.
    rooms: HashMap<isize, (f32, Option<String>)>,
    /// Icons by app, size in pixels and light bar (none: no source has
    /// one).
    icons: HashMap<IconKey, Option<Rc<Pixels>>>,
    /// Icons being loaded.
    asked: HashSet<IconKey>,
    /// Icons that may be another look's: drawn until they are read again.
    stale: HashSet<IconKey>,
    /// Counted up when the icons are to be read again: what was being read
    /// then no longer counts.
    turn: u32,
    names: HashMap<String, String>,
    poster: Option<Poster>,
}

/// The identity Windows gives a window.
struct Named {
    app: Option<String>,
    /// Asked again once the window was in front: an app may tell its own
    /// only then.
    settled: bool,
}

/// An app's icon: its id, the size in pixels and whether the bar is light
/// (a Store app may have a logo for light taskbars).
type IconKey = (String, u32, bool);

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
    /// The keys held with the last primary button release: a click's
    /// Shift or Ctrl.
    static KEYS: Cell<usize> = const { Cell::new(0) };
}

/// The bar comes on with these pins, of which `known` is known, kept in
/// `file`; saved there at once when they were Windows' own (`fresh`), read
/// this once.
pub fn start(
    file: Option<PathBuf>,
    pins: Vec<String>,
    known: Vec<Pin>,
    fresh: bool,
    poster: Option<Poster>,
) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.order = Order::new(pins);
        s.known = known;
        s.file = file;
        s.poster = poster;
        s.model = Model::default();
    });
    if fresh {
        save();
    }
}

/// The width of the plate in a button `w` wide: that of an icon's alone at
/// least, as before the button is laid out.
fn plate_width(w: f32) -> f32 {
    let m = metrics();
    (w - (m.slot - m.plate)).max(m.plate)
}

/// The bar went: nothing is kept but the icons and names.
pub fn stop() {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.live.clear();
        s.model = Model::default();
        s.known.clear();
        s.named.clear();
        s.order = Order::default();
        s.poster = None;
    });
}

/// The open apps changed: every bar shows them.
pub fn update(model: &Model) {
    name_windows(model);
    if SHARED.with(|s| s.borrow_mut().take(model)) {
        refresh_all();
    }
    profiles_changed();
}

/// Asks Windows for the identity of the windows whose app has no pin: they
/// may be a pin's by it.
fn name_windows(model: &Model) {
    let ask: Vec<isize> = SHARED.with(|s| {
        let s = &mut *s.borrow_mut();
        s.named
            .retain(|hwnd, _| model.windows().any(|w| w.hwnd == *hwnd));
        if s.known.is_empty() {
            return Vec::new();
        }
        let unpinned = model.apps.iter().filter(|a| !is_pinned(&s.order, &a.id));
        unpinned
            .flat_map(|a| a.windows.iter().map(|w| w.hwnd))
            .filter(|hwnd| match s.named.get(hwnd) {
                Some(named) => !named.settled && model.front == *hwnd,
                None => true,
            })
            .collect()
    });
    // Nothing is held while the shell is asked.
    for hwnd in ask {
        let app = jumplist::window_app_id(hwnd);
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let settled = s.named.contains_key(&hwnd);
            s.named.insert(hwnd, Named { app, settled });
        });
    }
}

/// Reads what is known of the pins again, off the UI thread: one was added.
fn learn() {
    let (pins, poster) = SHARED.with(|s| {
        let s = s.borrow();
        (s.order.pins(), s.poster.clone())
    });
    let Some(poster) = poster else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-bar-pins".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            let known = grouping::read(&pins);
            poster.post(move || learnt(known));
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
}

/// What is known of the pins came: windows open already may be theirs.
fn learnt(mut known: Vec<Pin>) {
    let model = SHARED.with(|s| {
        let s = &mut *s.borrow_mut();
        // One unpinned while its app runs keeps its windows.
        let kept = std::mem::take(&mut s.known).into_iter().filter(|pin| {
            s.order.find(&pin.id).is_some() && known.iter().all(|new| new.id != pin.id)
        });
        let kept: Vec<Pin> = kept.collect();
        known.extend(kept);
        s.known = known;
        s.model.clone()
    });
    update(&model);
}

impl Shared {
    /// Takes the open apps. Whether what the bars show changed.
    fn take(&mut self, model: &Model) -> bool {
        let app = |hwnd: isize| self.named.get(&hwnd)?.app.as_deref();
        let model = gathered(model, &self.order, |a| {
            let app = a.windows.iter().find_map(|w| app(w.hwnd));
            grouping::pin_of(&a.id, app, &self.known).map(str::to_owned)
        });
        let changed = self.order.sync(model.apps.iter().map(|a| a.id.as_str()));
        let changed = changed || self.model != model;
        self.model = model;
        changed
    }
}

/// The open apps as they stand on the bar: an app's windows gather under
/// the pin that is theirs (`pin_of`) though it is not pinned by its own id;
/// those of a browser's default profile gather under the browser's own
/// button when it has one (a shortcut that names no profile, as Start's), as
/// Windows gathers them, unless that profile is pinned by itself.
fn gathered(model: &Model, order: &Order, pin_of: impl Fn(&App) -> Option<String>) -> Model {
    let mut out = Model {
        apps: Vec::new(),
        front: model.front,
    };
    for app in &model.apps {
        let own = browser_profiles::default_of(&app.id)
            .or_else(|| pin_of(app))
            .filter(|other| order.find(other).is_some() && !is_pinned(order, &app.id));
        let id = own.unwrap_or_else(|| app.id.clone());
        match out.apps.iter_mut().find(|a| a.id == id) {
            Some(there) => there.windows.extend(app.windows.iter().cloned()),
            None => out.apps.push(App {
                id,
                windows: app.windows.clone(),
            }),
        }
    }
    out
}

fn is_pinned(order: &Order, id: &str) -> bool {
    order.entries().iter().any(|e| e.pinned && e.id == id)
}

/// The pin `id` is already: a browser's own shortcut is its default
/// profile's when that is pinned.
fn pinned_as(order: &Order, id: String) -> String {
    let same = |e: &&order::Entry| {
        e.pinned && browser_profiles::default_of(&e.id).is_some_and(|browser| browser == id)
    };
    match order.entries().iter().find(same) {
        Some(e) if !is_pinned(order, &id) => e.id.clone(),
        _ => id,
    }
}

/// A browser told more of its profiles (a name, an icon) with its windows:
/// what the bars show of those is read again.
fn profiles_changed() {
    let changed = browser_profiles::take_changed();
    if changed.is_empty() {
        return;
    }
    let live: Vec<Rc<Inner>> = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let of = |key: &&IconKey| changed.contains(&key.0);
        let known: Vec<IconKey> = s.icons.keys().filter(of).cloned().collect();
        s.stale.extend(known);
        // What is being read may be what was known before.
        s.asked.retain(|key| !of(&key));
        s.live.iter().filter_map(Weak::upgrade).collect()
    });
    for apps in live {
        apps.ask_icons();
    }
}

/// The apps on the bar, in order, and whether each is pinned (tests).
pub fn order() -> Vec<(String, bool)> {
    SHARED.with(|s| {
        s.borrow()
            .order
            .entries()
            .iter()
            .map(|e| (e.id.clone(), e.pinned))
            .collect()
    })
}

/// Icons or names are still being loaded (tests: idle is measured after).
pub fn loading() -> bool {
    SHARED.with(|s| !s.borrow().asked.is_empty())
}

/// A button as a bar shows it (tests).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: String,
    pub name: String,
    pub pinned: bool,
    /// Its windows on this virtual desktop.
    pub windows: usize,
    pub front: bool,
    /// Where it is in its bar's window, DIPs.
    pub frame: Rect,
    /// Its icon came.
    pub icon: bool,
    /// Its plate is lit for attention (`04` S1.9).
    pub asking: bool,
    /// The size its mark shows at, DIPs; none while it shows none.
    pub mark: Option<(f32, f32)>,
    /// Its app closed: it sinks out before the others close up.
    pub sinking: bool,
    /// Its icon and plate are there to be seen.
    pub drawn: bool,
}

/// The windows `window`'s bar shows over its buttons (tests).
pub fn previews(window: &Window) -> Option<super::bar_previews::Previews> {
    window
        .hwnd()
        .and_then(|h| find(h.0 as isize))
        .and_then(|apps| apps.previews())
}

/// The app whose name shows under the pointer in `window`'s bar, and that
/// name (tests).
pub fn named(window: &Window) -> Option<(String, String)> {
    let apps = window.hwnd().and_then(|h| find(h.0 as isize))?;
    let around = apps.around.borrow();
    let tips = &around.as_ref()?.tips;
    let on = tips.showing()?;
    let buttons = apps.buttons.borrow();
    let b = buttons.iter().find(|b| b.base.node == on)?;
    Some((b.id.clone(), tips.text(on)?))
}

/// What `window`'s bar shows, in order.
pub fn shown(window: &Window) -> Vec<Shown> {
    let Some(apps) = window.hwnd().and_then(|h| find(h.0 as isize)) else {
        return Vec::new();
    };
    let buttons = apps.buttons.borrow();
    buttons
        .iter()
        .map(|b| Shown {
            id: b.id.clone(),
            name: b.name.borrow().clone(),
            pinned: b.pinned.get(),
            windows: b.windows.borrow().len(),
            front: b.front.get(),
            frame: b.base.frame(),
            icon: b.icon.get(),
            asking: b.parts.borrow().as_ref().is_some_and(|p| p.alerting),
            mark: b.parts.borrow().as_ref().and_then(|p| p.marked),
            sinking: b.sinking.get(),
            drawn: b
                .parts
                .borrow()
                .as_ref()
                .is_some_and(|p| p.lifted.target(Prop::Opacity)[0] > 0.0),
        })
        .collect()
}

/// The apps `window`'s bar has no room for, in order, and where the button
/// they are behind is, DIPs in the window (tests).
pub fn behind(window: &Window) -> Option<(Vec<String>, Rect)> {
    let apps = window.hwnd().and_then(|h| find(h.0 as isize))?;
    let frame = apps.more.borrow().as_ref()?.base.frame();
    let ids = apps.hidden.borrow().iter().map(|w| w.id.clone()).collect();
    Some((ids, frame))
}

/// The app `window`'s bar shows in the row's last place though its own is
/// among those without one (tests).
pub fn last_used(window: &Window) -> Option<String> {
    let apps = window.hwnd().and_then(|h| find(h.0 as isize))?;
    let used = apps.used.borrow().clone();
    used
}

/// `id`'s icon as its button in `window`'s bar draws it (tests): its pixels,
/// and where they are in the window, DIPs.
pub fn icon_of(window: &Window, id: &str) -> Option<(Rc<Pixels>, Rect)> {
    let apps = window.hwnd().and_then(|h| find(h.0 as isize))?;
    let buttons = apps.buttons.borrow();
    let b = buttons.iter().find(|b| b.id == id)?;
    Some((b.picture.pixels()?, b.picture.frame()))
}

/// Apps' icons changed (a look put on or taken back, an icon chosen): every
/// bar reads its apps' again and draws those it has until they come.
pub fn read_again() {
    let live = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.turn = s.turn.wrapping_add(1);
        s.asked.clear();
        s.stale = s.icons.keys().cloned().collect();
        s.live
            .iter()
            .filter_map(Weak::upgrade)
            .collect::<Vec<Rc<Inner>>>()
    });
    for apps in live {
        apps.ask_icons();
    }
}

/// Saves the pins, if they have a place.
fn save() {
    let (file, pins) = SHARED.with(|s| {
        let s = s.borrow();
        (s.file.clone(), s.order.pins())
    });
    if let Some(file) = file {
        if let Err(e) = order::save(&file, &pins) {
            crate::log::error("bar", &e);
        }
    }
}

/// Every bar shows the apps as they are now.
fn refresh_all() {
    let live: Vec<Rc<Inner>> = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.live.retain(|w| w.strong_count() > 0);
        s.live.iter().filter_map(Weak::upgrade).collect()
    });
    for apps in live {
        if let Err(e) = apps.refresh() {
            crate::log::error("bar", &e);
        }
    }
}

/// The buttons of the bar in the window `hwnd`.
fn find(hwnd: isize) -> Option<Rc<Inner>> {
    SHARED.with(|s| {
        s.borrow()
            .live
            .iter()
            .filter_map(Weak::upgrade)
            .find(|a| a.hwnd == hwnd)
    })
}

/// A button wanted: its app, and its windows on this virtual desktop.
#[derive(Clone)]
struct Want {
    id: String,
    pinned: bool,
    /// In the order they opened: the window, minimised or not.
    windows: Vec<(isize, bool)>,
    front: bool,
    /// One of them asks for attention.
    asking: bool,
}

/// The buttons the bar shows now: the pinned apps, and the others with a
/// window on this virtual desktop (Windows' taskbar shows only its own
/// desktop's windows by default).
fn wanted() -> Vec<Want> {
    SHARED.with(|s| {
        let s = s.borrow();
        s.order
            .entries()
            .iter()
            .filter_map(|e| {
                let windows: Vec<(isize, bool)> = s
                    .model
                    .apps
                    .iter()
                    .find(|a| a.id == e.id)
                    .map(|a| {
                        a.windows
                            .iter()
                            .filter(|w| !w.elsewhere)
                            .map(|w| (w.hwnd, w.minimized))
                            .collect()
                    })
                    .unwrap_or_default();
                let asking = s
                    .model
                    .apps
                    .iter()
                    .find(|a| a.id == e.id)
                    .is_some_and(|a| a.windows.iter().any(|w| w.flashing && !w.elsewhere));
                (e.pinned || !windows.is_empty()).then(|| Want {
                    asking,
                    front: windows.iter().any(|w| w.0 == s.model.front),
                    id: e.id.clone(),
                    pinned: e.pinned,
                    windows,
                })
            })
            .collect()
    })
}

/// Listens to `window`'s mouse messages the toolkit does not turn into
/// events: the keys held with a click, the middle button, the wheel.
pub fn hook(window: &Window) {
    window.on_message(WM_LBUTTONUP, |keys, _| KEYS.with(|k| k.set(keys)));
    let hwnd = window.hwnd().map_or(0, |h| h.0 as isize);
    let weak = window.downgrade();
    window.on_message(WM_MBUTTONDOWN, {
        let weak = weak.clone();
        move |_, l| {
            if super::bar::editing() {
                return;
            }
            if let (Some(apps), Some(p)) = (find(hwnd), client(&weak, l)) {
                apps.middle.set(apps.button_at(p).map(|b| b.base.node));
            }
        }
    });
    window.on_message(WM_MBUTTONUP, {
        let weak = weak.clone();
        move |_, l| {
            let (Some(apps), Some(p)) = (find(hwnd), client(&weak, l)) else {
                return;
            };
            let down = apps.middle.take();
            if let Some(b) = apps.button_at(p).filter(|b| Some(b.base.node) == down) {
                let windows: Vec<isize> = b.windows.borrow().iter().map(|w| w.0).collect();
                let used = launcher::front_to_back(&windows).first().copied();
                match used.filter(|_| super::extras::doing().bar_close) {
                    Some(window) => {
                        tracker::request_close_window(window);
                    }
                    None => launch(&b.id),
                }
            }
        }
    });
    window.on_message(WM_MOUSEWHEEL, move |w, l| {
        let (Some(apps), Some(window)) = (find(hwnd), weak.upgrade()) else {
            return;
        };
        if super::bar::editing() {
            return;
        };
        let (x, y) = (i32::from(l as i16), i32::from((l >> 16) as i16));
        let Some(p) = window.from_screen(x, y) else {
            return;
        };
        let delta = i32::from((w >> 16) as u16 as i16);
        apps.wheel(p, delta);
    });
}

/// A mouse message's point in its window, DIPs.
fn client(window: &WeakWindow, l: isize) -> Option<(f32, f32)> {
    let window = window.upgrade()?;
    let scale = window.scale();
    Some((
        f32::from(l as i16) / scale,
        f32::from((l >> 16) as i16) / scale,
    ))
}

/// Opens `id`, or a new instance of it, off the UI thread.
fn launch(id: &str) {
    let id = id.to_owned();
    // The click was the bar's: the app it opens may come to the front.
    launcher::allow_foreground();
    let started = std::thread::Builder::new()
        .name("vanta-bar-open".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            let target = pins::launch_target(&id).unwrap_or(id);
            if let Err(e) = launcher::open(&target) {
                crate::log::error("bar", &e);
            }
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
}

/// Shows the properties of the app `id` with `windows`, as Windows does.
fn show_properties(id: &str, windows: &[isize]) {
    let (id, windows) = (id.to_owned(), windows.to_vec());
    // The click was the bar's: their window may come to the front.
    launcher::allow_foreground();
    let started = std::thread::Builder::new()
        .name("vanta-bar-properties".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            let running = windows.iter().find_map(|w| ending::program_of(*w));
            let shown = match properties::file_of(&id, running) {
                Some(file) => properties::show(&file),
                None => Err(windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.into()),
            };
            if let Err(e) = shown {
                crate::log::error("bar", &e);
                super::toasts::say(tr("It could not be opened"), &e.message());
            }
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
}

/// Ends the app with `windows` at once ([`ending`]). Windows asks for an
/// administrator when one started it.
fn end_app(windows: &[isize]) {
    let windows = windows.to_vec();
    let started = std::thread::Builder::new()
        .name("vanta-bar-end".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            let left = ending::end(&ending::of(&windows));
            if left.is_empty() {
                return;
            }
            match ending::end_as_administrator(&left) {
                // Ended, or the user said no.
                Ok(None) => return,
                Ok(Some(left)) if left.is_empty() => return,
                Ok(Some(_)) => {}
                Err(e) => crate::log::error("bar", &e),
            }
            super::toasts::say(
                tr("It could not be ended"),
                tr("Windows does not let this app be ended."),
            );
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
}

/// Opens a jump list item of the app `id`, off the UI thread.
fn open_jump(target: Target, id: String) {
    let started = std::thread::Builder::new()
        .name("vanta-bar-jump".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            if let Err(e) = jumplist::open(&target, Some(&id)) {
                crate::log::error("bar", &e);
            }
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
}

/// Pins `id` where it is, or unpins it (it stays while it is `running`),
/// on every bar, and keeps the pins.
fn pin_or_unpin(id: &str, running: bool) {
    let (changed, pinned) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        if is_pinned(&s.order, id) {
            (s.order.unpin(id, running), false)
        } else {
            (s.order.pin(id, None), true)
        }
    });
    if changed {
        save();
        refresh_all();
    }
    if changed && pinned {
        learn();
    }
}

/// Brings `hwnd` forward, restored if minimised.
pub(super) fn bring(hwnd: isize) {
    // A window minimised with the bar's effect comes out of its button
    // (`04` S1.9), and is restored when it is at full size.
    if !super::bar_flight::restore(hwnd) {
        launcher::activate(&[hwnd]);
    }
}

/// Where `hwnd`'s app is on a bar (see [`super::bar_flight::Slot`]): the
/// bar on the screen that holds most of `near` (screen pixels), or else
/// the first that shows the app.
pub fn slot_of(hwnd: isize, near: RECT) -> Option<super::bar_flight::Slot> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let live: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().live.iter().filter_map(Weak::upgrade).collect());
    let (x, y) = ((near.left + near.right) / 2, (near.top + near.bottom) / 2);
    let mut found = None;
    for apps in live {
        let Some(r) = apps.place_of(hwnd) else {
            continue;
        };
        let Some(window) = apps.window.upgrade() else {
            continue;
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Our own bar's window; `info` has its size set.
        let screen = unsafe {
            let monitor = MonitorFromWindow(HWND(apps.hwnd as *mut _), MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info)
                .as_bool()
                .then_some(info.rcMonitor)
        };
        let (Some(screen), Some((ox, oy))) = (screen, window.from_screen(0, 0)) else {
            continue;
        };
        // The icon in the slot at the button's start, in the window, then
        // on the screen.
        let (m, scale) = (metrics(), window.scale());
        let left = r.x + apps.cx.x((m.slot - m.icon) / 2.0, m.icon, r.w);
        let top = r.y + (r.h - m.icon) / 2.0;
        let px = |v: f32, o: f32| ((v - o) * scale).round() as i32;
        let slot = super::bar_flight::Slot {
            icon: RECT {
                left: px(left, ox),
                top: px(top, oy),
                right: px(left + m.icon, ox),
                bottom: px(top + m.icon, oy),
            },
            bar: apps.hwnd,
            screen,
            top: super::bar::at_top(),
        };
        let holds =
            (screen.left..screen.right).contains(&x) && (screen.top..screen.bottom).contains(&y);
        if holds {
            return Some(slot);
        }
        found = found.or(Some(slot));
    }
    found
}

/// The buttons of one screen's bar. Cloning gives another handle to the
/// same.
#[derive(Clone)]
pub struct Apps(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    /// The row of buttons.
    node: NodeId,
    visual: ContainerVisual,
    hwnd: isize,
    window: WeakWindow,
    /// In the row's order.
    buttons: RefCell<Vec<Rc<Button>>>,
    /// The apps there is no room for, in order, and the button they are
    /// behind, at the row's end.
    hidden: RefCell<Vec<Want>>,
    more: RefCell<Option<Rc<More>>>,
    /// The app last used of those without a place: it has the row's last
    /// one, out of its order, as on Windows' taskbar.
    used: RefCell<Option<String>>,
    /// The bar's parts, and the room the others leave the row, DIPs.
    around: RefCell<Option<Around>>,
    room: Cell<f32>,
    /// The apps were once shown in the room there is: from then on one
    /// that finds no place any more goes as a closed one does.
    settled: Cell<bool>,
    /// Not shown until the room is known: it would lie over the parts
    /// beside it for a moment.
    unseen: Cell<bool>,
    /// Where the primary button went down, on which button.
    down: Cell<Option<(NodeId, (f32, f32))>>,
    /// The button the middle button went down on.
    middle: Cell<Option<NodeId>>,
    /// The wheel's turn not yet a whole notch.
    wheel: Cell<i32>,
    drag: RefCell<Option<Drag>>,
    /// The apps changed during a drag: shown when it ends.
    stale: Cell<bool>,
    /// Shown in the scene.
    shown: Cell<bool>,
    /// Its apps' windows over their buttons (`04` S1.5).
    previews: RefCell<Option<super::bar_previews::Previews>>,
    /// Magnifying on hover, while the look has it (`04` S1.8).
    magnify: Option<super::bar_magnify::Live>,
    me: Weak<Inner>,
}

/// What shares a bar's length with its apps: the node its three parts are
/// in, theirs, and the tooltips of the bar's elements.
struct Around {
    sides: NodeId,
    zones: Vec<NodeId>,
    tips: Tips,
}

/// The button behind which the apps are that found no place.
struct More {
    base: Base,
    parts: RefCell<Option<MoreParts>>,
}

struct MoreParts {
    hover: Plate,
    /// Its sign, in a square as large as an app's picture.
    sign: Drawing,
    band: Option<super::bar_magnify::Bound>,
    /// One of the apps behind it asks for attention.
    mark: SpriteVisual,
    /// The lines that set the row's end apart, as Windows' taskbar has
    /// them: past this button, and before the app that is there out of its
    /// order.
    lines: [SpriteVisual; 2],
}

/// A button being dragged.
struct Drag {
    button: Rc<Button>,
    /// Where the pointer went down, in the window.
    start: (f32, f32),
    /// The button's frame then.
    from_x: f32,
    /// Its place in the row then, and now.
    from: usize,
    at: usize,
    /// How far the pointer has gone.
    moved: (f32, f32),
}

struct Button {
    id: String,
    base: Base,
    picture: Picture,
    name: Rc<RefCell<String>>,
    /// Its width along the bar as laid out: the slot, and its name's room
    /// when the look shows it.
    width: Cell<f32>,
    pinned: Cell<bool>,
    windows: RefCell<Vec<(isize, bool)>>,
    front: Cell<bool>,
    asking: Cell<bool>,
    /// Opened from the bar with this many windows, the opening's number:
    /// it hops until one more shows.
    opening: Cell<Option<(usize, u64)>>,
    openings: Cell<u64>,
    icon: Cell<bool>,
    /// A new app's button made before its icon was read: hidden until it
    /// comes, to rise with it.
    waiting: Cell<bool>,
    /// Its app closed: it sank out of the bar, or sinks, and waits to be
    /// taken out.
    sunk: Cell<bool>,
    /// It is sinking: the row waits for it.
    sinking: Cell<bool>,
    parts: RefCell<Option<Parts>>,
}

/// How long a new app's button waits, hidden, for its icon before it
/// rises without it.
const ICON_WAIT: Duration = Duration::from_millis(300);
/// A closed app's button is gone once its sinking is this close to its
/// end (as the window previews' plates).
const STILL: f32 = 0.02;

/// What a button shows, once shown.
struct Parts {
    /// Everything but the press, which shrinks the whole: moved under the
    /// pointer while dragged.
    lifted: Animated,
    plates: ContainerVisual,
    /// The plate of the app in front, and the second one's edge.
    front: SpriteVisual,
    back: SpriteVisual,
    hover: Plate,
    mark: SpriteVisual,
    /// The mark's size and opacity, moving (`04` S1.9).
    marking: Animated,
    /// The mark's size as last shown; none while it shows none.
    marked: Option<(f32, f32)>,
    /// The plate lit while it asks for attention, and whether it is.
    alert: SpriteVisual,
    alerting: bool,
    /// Its icon's press and hops.
    icon_motion: Option<IconMotion>,
    /// Styled once: a change from now on moves.
    styled: bool,
    /// The look's glow behind the icon (`Mark::Glow`).
    glow: SpriteVisual,
    /// What lies behind it as the look says, made again when its width
    /// changes (a name shown or hidden), and that width.
    dress: ContainerVisual,
    dressed_width: f32,
    /// Its glass plate, kept while it shows (the toolkit keeps it only
    /// weakly, to follow Windows' glass state).
    _dressed: Option<GlassPlate>,
    /// Its name beside the icon, cut at its room.
    name: Drawing,
    /// Its resting centre for the magnifying band, while there is one.
    band: Option<super::bar_magnify::Bound>,
}

impl Apps {
    /// What shows its buttons (moved in the edit mode, `04` S1.7).
    pub fn visual(&self) -> &ContainerVisual {
        &self.0.visual
    }

    /// Its buttons at `opacity` (carried in the edit mode, `04` S1.7).
    pub fn dim(&self, opacity: f32) -> Result<()> {
        self.0.visual.SetOpacity(opacity)
    }

    /// Its apps' windows show over their buttons in `previews`.
    pub fn set_previews(&self, previews: super::bar_previews::Previews) {
        let weak = Weak::clone(&self.0.me);
        previews.set_lookup(Rc::new(move |id| {
            let me = weak.upgrade()?;
            let buttons = me.buttons.borrow();
            let b = buttons.iter().find(|b| b.id == id)?;
            let windows = b.windows.borrow().iter().map(|w| w.0).collect();
            let name = b.name.borrow().clone();
            Some(super::bar_previews::App {
                name,
                windows,
                button: b.base.frame(),
            })
        }));
        *self.0.previews.borrow_mut() = Some(previews);
    }

    /// The buttons of the bar in `window`, in a row centred along it (as
    /// Windows 11's are unless "Taskbar alignment" is Left: `04` S1.7 gives
    /// the bar its own layouts).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, window: &Window) -> Result<Self> {
        let justify = if start_aligned() {
            Align::Start
        } else {
            Align::Center
        };
        let node = tree.add(
            Kind::Stack(Stack {
                axis: Axis::Horizontal,
                gap: 0.0,
                justify: Justify::Start,
                align: Align::Stretch,
                wrap: false,
                line_gap: 0.0,
            }),
            Props::aligned(justify, Align::Stretch),
        );
        let hwnd = window.hwnd().map_or(0, |h| h.0 as isize);
        let visual = cx.ui.compositor().CreateContainerVisual()?;
        let kept = SHARED.with(|s| s.borrow().rooms.get(&hwnd).cloned());
        let unseen = kept.is_none();
        visual.SetIsVisible(!unseen)?;
        let (room, used) = kept.unwrap_or((f32::INFINITY, None));
        let inner = Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            node,
            visual,
            hwnd,
            window: window.downgrade(),
            buttons: RefCell::default(),
            hidden: RefCell::default(),
            more: RefCell::default(),
            used: RefCell::new(used),
            around: RefCell::default(),
            room: Cell::new(room),
            settled: Cell::new(false),
            unseen: Cell::new(unseen),
            down: Cell::new(None),
            middle: Cell::new(None),
            wheel: Cell::new(0),
            drag: RefCell::new(None),
            stale: Cell::new(false),
            shown: Cell::new(false),
            previews: RefCell::default(),
            magnify: super::bar_magnify::Band::of(&super::bar_parts::current())
                .and_then(|band| super::bar_magnify::Live::new(cx, band).ok()),
            me: Weak::clone(me),
        });
        let (shown, hidden) = inner.split();
        for want in shown {
            let b = inner.make(tree, &want)?;
            tree.append(node, b.base.node);
            inner.buttons.borrow_mut().push(b);
        }
        if !hidden.is_empty() {
            inner.make_more(tree)?;
        }
        *inner.hidden.borrow_mut() = hidden;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.live
                .retain(|w| w.upgrade().is_some_and(|a| a.hwnd != hwnd));
            s.live.push(Rc::downgrade(&inner));
        });
        inner.ask_icons();
        Ok(Self(inner))
    }

    /// The row shares `sides`, the bar's length, with what else is in the
    /// bar's three parts, `zones`: the apps the others leave no room for go
    /// behind one button, named in `tips`.
    pub fn share(&self, sides: NodeId, zones: Vec<NodeId>, tips: Tips) {
        if let Some(more) = self.0.more.borrow().as_ref() {
            tips.add(more.base.node, tr("More apps"));
        }
        *self.0.around.borrow_mut() = Some(Around { sides, zones, tips });
        if let Err(e) = self.0.name_buttons() {
            crate::log::error("bar", &e);
        }
    }
}

/// Whether Windows' "Taskbar alignment" is Left (its apps from the start
/// edge); centred otherwise, its default.
pub(super) fn start_aligned() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced")
        .and_then(|k| k.get_value::<u32, _>("TaskbarAl"))
        .is_ok_and(|v| v == 0)
}

impl Inner {
    /// A button for `want`'s app.
    fn make(&self, tree: &mut Tree, want: &Want) -> Result<Rc<Button>> {
        let node = tree.add(
            Kind::Overlay,
            Props {
                min: Size::new(metrics().slot, 0.0),
                max: Size::new(metrics().slot, f32::INFINITY),
                ..Props::default()
            },
        );
        // The icon in the middle of the slot at the start; its name, when
        // shown, after it.
        let slot = metrics().slot;
        let icon_box = tree.add(
            Kind::Overlay,
            Props {
                min: Size::new(slot, 0.0),
                max: Size::new(slot, f32::INFINITY),
                align: Some((Align::Start, Align::Stretch)),
                ..Props::default()
            },
        );
        tree.append(node, icon_box);
        let picture = Picture::new(&self.cx, tree, self.picture_size());
        tree.set_props(picture.node(), Props::aligned(Align::Center, Align::Center));
        tree.append(icon_box, picture.node());
        let name = name_of(&want.id);
        let b = Rc::new(Button {
            id: want.id.clone(),
            base: Base::new(
                &self.cx,
                node,
                super::bar_parts::plate_radius(&super::bar_parts::current(), metrics().plate),
            )?,
            picture,
            name: Rc::new(RefCell::new(name)),
            width: Cell::new(slot),
            pinned: Cell::new(want.pinned),
            windows: RefCell::new(want.windows.clone()),
            front: Cell::new(want.front),
            asking: Cell::new(want.asking),
            opening: Cell::new(None),
            openings: Cell::new(0),
            icon: Cell::new(false),
            waiting: Cell::new(false),
            sunk: Cell::new(false),
            sinking: Cell::new(false),
            parts: RefCell::default(),
        });
        // Its icon shrinks when pressed, not its plate, as on Windows 11.
        b.base.without_shrink();
        self.give_icon(&b)?;
        fit(tree, &b);
        Ok(b)
    }

    /// Lays the buttons out again if a name shown or hidden changes a
    /// width (another app in front, a name read).
    fn refit(&self) {
        let changed = self
            .buttons
            .borrow()
            .iter()
            .any(|b| b.width.get() != b.wanted_width());
        if !changed {
            return;
        }
        let me = Weak::clone(&self.me);
        self.cx.change_tree(move |tree| {
            if let Some(me) = me.upgrade() {
                for b in me.buttons.borrow().iter() {
                    fit(tree, b);
                }
            }
        });
    }

    /// The icon's size, pixels: the bar's icon size at the screen's scale,
    /// read at that size and drawn pixel for pixel.
    fn icon_pixels(&self) -> u32 {
        (self.picture_size() * self.cx.scale).round().max(1.0) as u32
    }

    /// The icon's picture, DIPs: the icon size, or while the apps magnify
    /// its largest size, shown smaller at rest (sharp when magnified).
    fn picture_size(&self) -> f32 {
        let scale = self.magnify.as_ref().map_or(1.0, |m| m.band().max_scale);
        metrics().icon * scale
    }

    /// `id`'s icon as this bar draws it.
    fn icon_key(&self, id: &str) -> IconKey {
        (
            id.to_owned(),
            self.icon_pixels(),
            self.cx.theme == Theme::Light,
        )
    }

    /// Shows `b`'s icon if it came.
    fn give_icon(&self, b: &Button) -> Result<()> {
        let key = self.icon_key(&b.id);
        let pixels = SHARED.with(|s| s.borrow().icons.get(&key).cloned());
        if let Some(pixels) = pixels {
            b.icon.set(pixels.is_some());
            b.picture.set_pixels(pixels)?;
            if b.waiting.replace(false) {
                b.rise()?;
            }
        }
        Ok(())
    }

    /// Loads the icons and names not yet asked for, off the UI thread.
    fn ask_icons(&self) {
        let (px, light) = (self.icon_pixels(), self.cx.theme == Theme::Light);
        let scaled = metrics().icon > WINDOWS_ICON;
        let (want, poster, turn) = SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let ids: Vec<String> = self
                .buttons
                .borrow()
                .iter()
                .map(|b| b.id.clone())
                .chain(self.hidden.borrow().iter().map(|w| w.id.clone()))
                .filter(|id| {
                    let key = self.icon_key(id);
                    (!s.icons.contains_key(&key) || s.stale.contains(&key))
                        && !s.asked.contains(&key)
                })
                .collect();
            for id in &ids {
                s.asked.insert(self.icon_key(id));
            }
            (ids, s.poster.clone(), s.turn)
        });
        let Some(poster) = poster.filter(|_| !want.is_empty()) else {
            return;
        };
        let started = std::thread::Builder::new()
            .name("vanta-bar-icons".into())
            .spawn(move || {
                let _com = super::overview::icons::Com::new();
                let looks = super::bar_looks::made_looks();
                let cache = IconCache::in_local_dir();
                let profiles =
                    vanta_core::paths::local_dir().map(|dir| dir.join("cache").join("profiles"));
                let read = |id: String| {
                    let kept = (cache.as_ref(), profiles.as_deref());
                    let (name, icon) = visual(&id, px, light, scaled, &looks, kept);
                    let pixels = icon.map(|i| Pixels {
                        width: i.width,
                        height: i.height,
                        bgra: i.bgra,
                    });
                    (id, name, pixels)
                };
                // A program on a drive that does not answer keeps the
                // others' icons waiting for nothing: those come first.
                let (far, near): (Vec<_>, Vec<_>) =
                    want.into_iter().partition(|id| crate::there::is_far(id));
                if !near.is_empty() {
                    let got = near.into_iter().map(read).collect();
                    poster.post(move || delivered(turn, px, light, got));
                }
                for id in far {
                    let got = vec![read(id)];
                    poster.post(move || delivered(turn, px, light, got));
                }
            });
        if let Err(e) = started {
            crate::log::error("bar", &e);
        }
    }

    /// Where `b` is in the row.
    fn index_of(&self, b: &Button) -> Option<usize> {
        self.buttons
            .borrow()
            .iter()
            .position(|o| o.base.node == b.base.node)
    }

    /// The button at `p` (DIPs, in the window).
    fn button_at(&self, p: (f32, f32)) -> Option<Rc<Button>> {
        self.buttons
            .borrow()
            .iter()
            .find(|b| {
                let r = b.base.frame();
                p.0 >= r.x && p.0 < r.x + r.w && p.1 >= r.y && p.1 < r.y + r.h
            })
            .cloned()
    }

    /// Where an app let go at `x` (DIPs, in the window) goes among the
    /// buttons: before the first whose middle is past it.
    fn slot_at(&self, x: f32) -> usize {
        let rtl = self.cx.rtl();
        self.buttons
            .borrow()
            .iter()
            .filter(|b| {
                let r = b.base.frame();
                let middle = r.x + r.w / 2.0;
                if rtl {
                    middle > x
                } else {
                    middle < x
                }
            })
            .count()
    }

    /// The app of the button at `p`, and its windows, for a file held over
    /// it.
    fn app_at(&self, p: (f32, f32)) -> Option<(String, Vec<isize>)> {
        let b = self.button_at(p)?;
        let windows = b.windows.borrow().iter().map(|w| w.0).collect();
        Some((b.id.clone(), windows))
    }

    /// The pin that goes before an app let go at `x`.
    fn before_at(&self, x: f32) -> Option<String> {
        let at = self.slot_at(x);
        self.id_at(at)
    }

    /// The app at place `at`; after the buttons that are in their order, the
    /// first of those that found none.
    fn id_at(&self, at: usize) -> Option<String> {
        let shown = self.buttons.borrow().get(at).map(|b| b.id.clone());
        let used = self.used.borrow();
        let shown = shown.filter(|id| used.as_ref() != Some(id));
        shown.or_else(|| self.hidden.borrow().first().map(|w| w.id.clone()))
    }

    /// Where the window `hwnd`'s app is, DIPs in the bar's window: its
    /// button, or the one it is behind.
    fn place_of(&self, hwnd: isize) -> Option<Rect> {
        let holds = |windows: &[(isize, bool)]| windows.iter().any(|w| w.0 == hwnd);
        let buttons = self.buttons.borrow();
        if let Some(b) = buttons.iter().find(|b| holds(&b.windows.borrow())) {
            return Some(b.base.frame());
        }
        let behind = self.hidden.borrow().iter().any(|w| holds(&w.windows));
        let more = self.more.borrow();
        more.as_ref().filter(|_| behind).map(|m| m.base.frame())
    }

    /// The apps wanted that have a place on the bar, and the others.
    fn split(&self) -> (Vec<Want>, Vec<Want>) {
        let mut shown = wanted();
        let place = |id: &String| shown.iter().position(|w| w.id == *id);
        let last = self.used.borrow().as_ref().and_then(place);
        let front = shown.iter().position(|w| w.front);
        let widths: Vec<f32> = shown
            .iter()
            .map(|w| app_width(&self.cx, &name_of(&w.id), w.front, !w.windows.is_empty()))
            .collect();
        let (room, more) = (self.room.get(), metrics().slot);
        let kept = [front, last]
            .into_iter()
            .flatten()
            .find_map(|used| with_used(&widths, room, more, used).map(|kept| (kept, used)));
        let used = kept.map(|(_, used)| shown[used].id.clone());
        if room.is_finite() {
            let now = (room, used.clone());
            SHARED.with(|s| s.borrow_mut().rooms.insert(self.hwnd, now));
        }
        *self.used.borrow_mut() = used;
        let Some((kept, used)) = kept else {
            let hidden = shown.split_off(fitting(&widths, room, more));
            return (shown, hidden);
        };
        let used = shown.remove(used);
        let hidden = shown.split_off(kept);
        shown.push(used);
        (shown, hidden)
    }

    /// Takes the room the bar's other elements leave the row, after a
    /// layout; when another number of apps has a place in it, they are
    /// shown.
    fn take_room(&self, tree: &Tree) -> Result<()> {
        let known = self.room.get().is_finite();
        let room = {
            let around = self.around.borrow();
            let Some(a) = around.as_ref() else {
                return self.come_out();
            };
            let wide: Vec<f32> = a
                .zones
                .iter()
                .map(|&z| tree.frame(z).w)
                .filter(|&w| w > 0.0)
                .collect();
            let others = wide.iter().sum::<f32>() - tree.frame(self.node).w;
            let gaps = super::bar_layout::AREA_GAP * wide.len().saturating_sub(1) as f32;
            tree.frame(a.sides).w - others - gaps
        };
        // Edges on whole pixels move by one or two with the row itself:
        // that is no other room.
        if (room - self.room.get()).abs() > 2.0 / self.cx.scale + 0.01 {
            self.room.set(room);
        }
        self.recount()?;
        // Counted for it now, or as well as it goes.
        if known || self.settled.get() {
            self.come_out()?;
        }
        Ok(())
    }

    /// The row shows from here on.
    fn come_out(&self) -> Result<()> {
        if self.unseen.replace(false) {
            self.visual.SetIsVisible(true)?;
        }
        Ok(())
    }

    /// Shows the apps again when another number of them has a place now.
    fn recount(&self) -> Result<()> {
        let (shown, hidden) = self.split();
        let same = shown.len() == self.buttons.borrow().len()
            && hidden.is_empty() == self.more.borrow().is_none();
        if same {
            self.settled.set(true);
            return Ok(());
        }
        self.refresh()
    }

    fn previews(&self) -> Option<super::bar_previews::Previews> {
        self.previews.borrow().clone()
    }

    /// Shows the apps as they are now: a button made for each new one, the
    /// gone ones taken away, the others moved to their places with
    /// `m.move`.
    fn refresh(&self) -> Result<()> {
        if self.drag.borrow().is_some() {
            self.stale.set(true);
            return Ok(());
        }
        let (wanted, hidden) = self.split();
        let more = !hidden.is_empty();
        *self.hidden.borrow_mut() = hidden;
        // While a closed app sinks the row waits; the others take what
        // changed, and one opened again comes back.
        if self.buttons.borrow().iter().any(|b| b.sinking.get()) {
            let buttons = self.buttons.borrow().clone();
            for b in &buttons {
                if let Some(w) = wanted.iter().find(|w| w.id == b.id) {
                    b.take(w);
                    if b.sunk.replace(false) {
                        b.sinking.set(false);
                        b.rise()?;
                    }
                    b.restyle()?;
                }
            }
            return self.name_buttons();
        }
        let same = {
            let buttons = self.buttons.borrow();
            buttons.len() == wanted.len()
                && buttons.iter().zip(&wanted).all(|(b, w)| b.id == w.id)
                && self.more.borrow().is_some() == more
        };
        if same {
            let buttons = self.buttons.borrow().clone();
            for (b, w) in buttons.iter().zip(&wanted) {
                b.take(w);
                b.restyle()?;
            }
            self.name_buttons()?;
            self.refit();
            self.refresh_previews();
            if more {
                self.ask_icons();
                self.mark_more()?;
            }
            return Ok(());
        }
        let me = Weak::clone(&self.me);
        self.cx.change_scene(move |tree, scene| match me.upgrade() {
            Some(me) => me.rearrange(tree, scene, &wanted),
            None => Ok(()),
        });
        self.refresh_previews();
        Ok(())
    }

    /// An app with no window here says its name under the pointer, as on
    /// Windows' taskbar; one with windows shows those, named.
    fn name_buttons(&self) -> Result<()> {
        let around = self.around.borrow();
        let Some(a) = around.as_ref() else {
            return Ok(());
        };
        for b in self.buttons.borrow().iter() {
            let node = b.base.node;
            if b.windows.borrow().is_empty() {
                a.tips.add(node, &b.name.borrow());
            } else if a.tips.text(node).is_some() {
                a.tips.remove(node)?;
            }
        }
        Ok(())
    }

    /// What shows over a button follows its app, once the buttons took
    /// the change and were laid out.
    fn refresh_previews(&self) {
        if let Some(p) = self.previews() {
            p.refresh();
        }
    }

    /// The row made as `wanted` says (see [`Inner::refresh`]).
    fn rearrange(&self, tree: &mut Tree, scene: &mut Scene, wanted: &[Want]) -> Result<()> {
        // A button was taken up since this was asked: its place is counted
        // in the row as it is, which changes once it is let go.
        if self.drag.borrow().is_some() {
            self.stale.set(true);
            return Ok(());
        }
        let old = self.buttons.borrow().clone();
        let mut next = Vec::with_capacity(wanted.len());
        let mut made: Vec<Rc<Button>> = Vec::new();
        for w in wanted {
            match old.iter().find(|b| b.id == w.id) {
                Some(b) => {
                    b.take(w);
                    fit(tree, b);
                    // Opened again after it sank: it comes back.
                    if b.sunk.replace(false) {
                        b.sinking.set(false);
                        b.rise()?;
                    }
                    next.push(Rc::clone(b));
                }
                None => match self.make(tree, w) {
                    Ok(b) => {
                        made.push(Rc::clone(&b));
                        next.push(b);
                    }
                    // The row stays as it is.
                    Err(e) => {
                        for b in &made {
                            tree.remove(b.base.node);
                        }
                        return Err(e);
                    }
                },
            }
        }
        let stays = |b: &Rc<Button>| next.iter().any(|n| n.base.node == b.base.node);
        // A closed app sinks out of the bar first, in its place; the others
        // close up once it has gone, as on Windows 11.
        let sinking: Vec<Rc<Button>> = old
            .iter()
            .filter(|b| !stays(b) && !b.sunk.get())
            .cloned()
            .collect();
        let kept: Vec<NodeId> = old
            .iter()
            .filter(|b| stays(b))
            .map(|b| b.base.node)
            .collect();
        let only_going = made.is_empty()
            && kept.iter().eq(next.iter().map(|b| &b.base.node))
            && !sinking.is_empty()
            && self.hidden.borrow().is_empty()
            && self.more.borrow().is_none();
        if self.shown.get() && only_going {
            for b in &sinking {
                b.sunk.set(true);
                b.sinking.set(true);
                sink(b, &self.cx, Weak::clone(&self.me))?;
            }
            *self.buttons.borrow_mut() = old;
            for b in &next {
                b.restyle()?;
            }
            return Ok(());
        }
        for b in &old {
            if !stays(b) {
                let parent = b.base.root.Parent().ok();
                if let Some(a) = self.around.borrow().as_ref() {
                    a.tips.remove(b.base.node)?;
                }
                scene.hide(tree, b.base.node)?;
                tree.remove(b.base.node);
                // One that sank has gone already.
                let seen = self.shown.get() && self.settled.get() && !b.sunk.get();
                if let Some(parent) = parent.filter(|_| seen) {
                    leave(b, &parent)?;
                }
            }
        }
        for b in &next {
            tree.detach(b.base.node);
            tree.append(self.node, b.base.node);
        }
        *self.buttons.borrow_mut() = next;
        self.arrange_more(tree, scene)?;
        if self.shown.get() {
            for b in &made {
                self.show_button(tree, scene, b, true)?;
            }
        }
        for b in self.buttons.borrow().iter() {
            b.restyle()?;
        }
        self.name_buttons()?;
        self.ask_icons();
        Ok(())
    }

    /// The button for the apps without a place at the row's end, while
    /// there are any.
    fn arrange_more(&self, tree: &mut Tree, scene: &mut Scene) -> Result<()> {
        let wanted = !self.hidden.borrow().is_empty();
        let now = self.more.borrow().clone();
        match now {
            Some(more) if wanted => {
                tree.detach(more.base.node);
                tree.append(self.node, more.base.node);
            }
            Some(more) => {
                scene.hide(tree, more.base.node)?;
                if let Some(a) = self.around.borrow().as_ref() {
                    a.tips.remove(more.base.node)?;
                }
                tree.remove(more.base.node);
                *self.more.borrow_mut() = None;
            }
            None if wanted => {
                let more = self.make_more(tree)?;
                if let Some(a) = self.around.borrow().as_ref() {
                    a.tips.add(more.base.node, tr("More apps"));
                }
                if self.shown.get() {
                    self.show_more(tree, scene, &more)?;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// The button for the apps without a place, at the row's end.
    fn make_more(&self, tree: &mut Tree) -> Result<Rc<More>> {
        let m = metrics();
        let node = tree.add(
            Kind::Overlay,
            Props {
                min: Size::new(m.slot, 0.0),
                max: Size::new(m.slot, f32::INFINITY),
                ..Props::default()
            },
        );
        tree.append(self.node, node);
        let corners = super::bar_parts::plate_radius(&super::bar_parts::current(), m.plate);
        let more = Rc::new(More {
            base: Base::new(&self.cx, node, corners)?,
            parts: RefCell::default(),
        });
        // As an app's button: its sign gives way, not its plate.
        more.base.without_shrink();
        *self.more.borrow_mut() = Some(Rc::clone(&more));
        Ok(more)
    }

    fn show_more(&self, tree: &Tree, scene: &mut Scene, more: &More) -> Result<()> {
        let cx = &self.cx;
        more.base.show(tree, scene)?;
        let root = &more.base.root;
        let look = super::bar_parts::current();
        let corners = super::bar_parts::plate_radius(&look, metrics().plate);
        let plates = cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtBottom(&plates)?;
        let hover = Plate::new(cx, &plates, Look::new(corners, CLEAR, None))?;
        let holder = cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&holder)?;
        // Drawn at the largest size it grows to, as an app's picture.
        let side = self.picture_size();
        let grows = side / metrics().icon;
        let paint_cx = Rc::clone(cx);
        let sign = Drawing::new(
            cx,
            &holder,
            (side, side),
            Box::new(move |dc, size| {
                let box_ = BOX * grows;
                let at = ((size.Width - box_) / 2.0, (size.Height - box_) / 2.0);
                icon::paint(
                    dc,
                    Icon::Ellipsis.outline(),
                    LUCIDE_BOX,
                    at,
                    box_,
                    None,
                    Some((paint_cx.colour(TEXT_PRIMARY), STROKE * grows)),
                )
            }),
        )?;
        let band = match self.magnify.as_ref() {
            Some(live) => Some(live.bind(&root.cast()?, &sign.visual().cast()?, side)?),
            None => None,
        };
        let sprite = || -> Result<SpriteVisual> {
            let v = cx.ui.compositor().CreateSpriteVisual()?;
            root.Children()?.InsertAtTop(&v)?;
            Ok(v)
        };
        let (mark, lines) = (sprite()?, [sprite()?, sprite()?]);
        let colour = ui_color(cx.colour(LINE_STRONG));
        for line in &lines {
            line.SetBrush(&cx.ui.compositor().CreateColorBrushWithColor(colour)?)?;
        }
        *more.parts.borrow_mut() = Some(MoreParts {
            hover,
            sign,
            band,
            mark,
            lines,
        });
        self.mark_more()?;
        // It slides as the apps beside it come and go.
        scene.animate(more.base.node, cx.motion(), Some(MOVE))?;
        self.place_more(tree)
    }

    /// The button's plate and sign in its frame.
    fn place_more(&self, tree: &Tree) -> Result<()> {
        let more = self.more.borrow().clone();
        let Some(more) = more else {
            return Ok(());
        };
        let r = more.base.place(tree)?;
        let parts = more.parts.borrow();
        let Some(p) = parts.as_ref() else {
            return Ok(());
        };
        let (cx, plate) = (&self.cx, metrics().plate);
        let v = p.hover.visual();
        v.SetSize(Vector2 { X: plate, Y: plate })?;
        v.SetOffset(Vector3 {
            X: cx.snap((r.w - plate) / 2.0),
            Y: cx.snap(((r.h - plate) / 2.0).max(0.0)),
            Z: 0.0,
        })?;
        let side = self.picture_size();
        p.sign.visual().SetOffset(Vector3 {
            X: cx.snap((r.w - side) / 2.0),
            Y: cx.snap((r.h - side) / 2.0),
            Z: 0.0,
        })?;
        let mark = p.mark.Size()?;
        p.mark.SetOffset(Vector3 {
            X: cx.snap((r.w - mark.X) / 2.0),
            Y: mark_top(cx, r.h, plate, mark.Y),
            Z: 0.0,
        })?;
        // The app in the last place, one place before.
        let before = {
            let buttons = self.buttons.borrow();
            let last = buttons.last().filter(|_| self.used.borrow().is_some());
            last.map(|b| b.width.get())
        };
        let (pixel, high) = (space::BORDER_PX / cx.scale, plate - space::SCALE[2]);
        let from = [Some(r.w - pixel), before.map(|w| -w)];
        for (line, from) in p.lines.iter().zip(from) {
            line.SetIsVisible(from.is_some())?;
            line.SetSize(Vector2 { X: pixel, Y: high })?;
            line.SetOffset(Vector3 {
                X: cx.snap(cx.x(from.unwrap_or(0.0), pixel, r.w)),
                Y: cx.snap((r.h - high) / 2.0),
                Z: 0.0,
            })?;
        }
        Ok(())
    }

    /// The button says that an app behind it asks for attention: with the
    /// mark such an app has itself (Windows' taskbar says nothing of it).
    fn mark_more(&self) -> Result<()> {
        let more = self.more.borrow().clone();
        let Some(more) = more else {
            return Ok(());
        };
        let parts = more.parts.borrow();
        let Some(p) = parts.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let asking = self.hidden.borrow().iter().any(|w| w.asking);
        p.mark.SetIsVisible(asking)?;
        if !asking {
            return Ok(());
        }
        let (look, plate) = (super::bar_parts::current(), metrics().plate);
        let (w, h) = bar_motion::asking_mark(super::bar_parts::mark_size(&look, true), plate);
        let size = Vector2 {
            X: cx.snap(w),
            Y: cx.snap(h),
        };
        let pill = Look::new(h / 2.0, cx.seen(status(DANGER, cx.theme)), None).flat();
        p.mark.SetBrush(&cx.plate(pill, false)?)?;
        p.mark.SetSize(size)?;
        let r = more.base.frame();
        p.mark.SetOffset(Vector3 {
            X: cx.snap((r.w - size.X) / 2.0),
            Y: mark_top(cx, r.h, plate, size.Y),
            Z: 0.0,
        })
    }

    /// Takes the pointer's events for the button of the apps without a
    /// place.
    fn on_more(&self, more: &Rc<More>, event: &Event) -> Result<bool> {
        if let Some(live) = self.magnify.as_ref() {
            match *event {
                Event::Pointer(_, (x, _)) => live.point(x)?,
                Event::Hover(_, false) => live.hover(false)?,
                _ => {}
            }
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(p) = more.parts.borrow().as_ref() {
                p.hover.hover(on, true)?;
            }
            Ok(())
        };
        if more.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(..) => {
                if let Some(p) = self.previews() {
                    p.close();
                }
                self.list_hidden(more.base.frame())?;
                Ok(true)
            }
            Event::Down(..) | Event::ContextMenu(..) => Ok(true),
            _ => Ok(false),
        }
    }

    /// The column over `frame` (DIPs, in the window) that a menu opens
    /// over, on the screen: from `ABOVE_BAR` past the bar's inner side to
    /// its edge (`04` S1.7: under a bar at the screen's top).
    fn column(&self, frame: Rect) -> Option<RECT> {
        let window = self.window.upgrade()?;
        let (x, y) = window.position()?;
        let s = window.scale();
        let height = window.size().1;
        let px = |dips: f32| (dips * s).round() as i32;
        let past = px(super::bar_menu::ABOVE_BAR);
        let top = super::bar::at_top();
        Some(RECT {
            left: x + px(frame.x),
            top: if top { y } else { y - past },
            right: x + px(frame.x + frame.w),
            bottom: y + px(height) + if top { past } else { 0 },
        })
    }

    /// The list of the apps without a place, over their button at `frame`;
    /// closed when it is open.
    fn list_hidden(&self, frame: Rect) -> Result<()> {
        let theme = super::bar::system_theme();
        let direction = super::direction();
        let menu = super::bar_menu::shared(&self.cx.ui, theme, direction);
        let (Some(menu), Some(over)) = (menu, self.column(frame)) else {
            return Ok(());
        };
        if menu.is_over(over) {
            return menu.close();
        }
        let apps: Vec<Listed> = self
            .hidden
            .borrow()
            .iter()
            .map(|w| Listed {
                name: name_of(&w.id),
                icon: self.known_icon(&w.id),
                windows: w
                    .windows
                    .iter()
                    .map(|&(hwnd, _)| (hwnd, tracker::title(hwnd)))
                    .collect(),
                id: w.id.clone(),
            })
            .collect();
        let (items, opens) = listed(&apps);
        menu.open(tr("More apps"), items, over, theme, direction, {
            let opens = opens.clone();
            move |picked| {
                let Some((id, windows)) = opens.get(picked as usize) else {
                    return;
                };
                match launcher::front_to_back(windows).first() {
                    Some(&hwnd) => bring(hwnd),
                    None => launch(id),
                }
            }
        })?;
        // An app's own menu, in the place of the list.
        let me = Weak::clone(&self.me);
        menu.on_context(move |item| {
            let (Some(me), Some((id, _))) = (me.upgrade(), opens.get(item as usize)) else {
                return;
            };
            let (again, id) = (Weak::clone(&me.me), id.clone());
            let later = me.cx.ui.after(Duration::ZERO, move || {
                if let Some(Err(e)) = again.upgrade().map(|me| me.hidden_menu(&id, frame)) {
                    crate::log::error("bar", &e);
                }
            });
            if let Err(e) = later {
                crate::log::error("bar", &e);
            }
        });
        Ok(())
    }

    /// The icon of `id` this bar would draw, if it came.
    fn known_icon(&self, id: &str) -> Option<Rc<Pixels>> {
        let key = self.icon_key(id);
        SHARED.with(|s| s.borrow().icons.get(&key).cloned().flatten())
    }

    /// The menu of `id`, an app without a place, over the button at
    /// `frame`.
    fn hidden_menu(&self, id: &str, frame: Rect) -> Result<()> {
        let want = self.hidden.borrow().iter().find(|w| w.id == id).cloned();
        let Some(want) = want else {
            return Ok(());
        };
        let hwnds: Vec<isize> = want.windows.iter().map(|w| w.0).collect();
        let (name, icon) = (name_of(id), self.known_icon(id));
        self.app_menu(id, &name, icon, want.pinned, hwnds, frame)
    }

    /// Shows `b`; `entering`: a new app, which comes into the bar.
    fn show_button(
        &self,
        tree: &Tree,
        scene: &mut Scene,
        b: &Rc<Button>,
        entering: bool,
    ) -> Result<()> {
        let cx = &self.cx;
        let root = &b.base.root;
        let lift = cx.container(root)?;
        // Its icon goes in the lift, with the rest of it.
        scene.show_holding(tree, b.base.node, root, &lift)?;
        b.base.place(tree)?;
        let c = cx.ui.compositor();
        let look = super::bar_parts::current();
        let plate = metrics().plate;
        let corners = super::bar_parts::plate_radius(&look, plate);
        // A new app's button is laid out only after this.
        let wide = plate_width(b.base.size().0);
        let plates = c.CreateContainerVisual()?;
        plates.SetSize(Vector2 { X: wide, Y: plate })?;
        lift.Children()?.InsertAtBottom(&plates)?;
        // What lies behind every app as the look says, under the rest.
        let dress = c.CreateContainerVisual()?;
        dress.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        plates.Children()?.InsertAtTop(&dress)?;
        let dressed =
            super::bar_parts::dress_plate(cx, &dress, &look, (wide, plate), Backdrop::Host)?;
        let solid = cx.plate(super::bar_parts::raised(cx, corners), false)?;
        let back = cx.sprite(&plates, &solid, (plate, plate))?;
        let front = cx.sprite(&plates, &solid, (plate, plate))?;
        // Lit while it asks for attention, as on Windows 11.
        let alert = cx.sprite(&plates, &solid, (plate, plate))?;
        alert.SetIsVisible(false)?;
        let hover = Plate::new(cx, &plates, Look::new(corners, CLEAR, None))?;
        // A glow lies behind the icon; the other marks over it.
        let glow = c.CreateSpriteVisual()?;
        plates.Children()?.InsertAtTop(&glow)?;
        b.picture.show(tree, scene)?;
        let mark = c.CreateSpriteVisual()?;
        lift.Children()?.InsertAtTop(&mark)?;
        // It grows and shrinks about its middle.
        mark.SetAnchorPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        let marking = Animated::new(cx.motion(), &mark.cast()?)?;
        let holder = c.CreateContainerVisual()?;
        lift.Children()?.InsertAtTop(&holder)?;
        let (paint_cx, text) = (Rc::clone(cx), Rc::clone(&b.name));
        let name = Drawing::scrolling(
            cx,
            &holder,
            (0.0, 0.0),
            Box::new(move |dc, size| {
                let cx = &paint_cx;
                let para = cx.para().single_line();
                let layout = cx
                    .text
                    .layout(&text.borrow(), Style::CAPTION, para, f32::INFINITY)?;
                let measured = layout.size();
                // From the start; what passes the room is cut.
                let x = if cx.rtl() {
                    size.Width - measured.w
                } else {
                    0.0
                };
                layout.draw(
                    dc,
                    x,
                    (size.Height - measured.h) / 2.0,
                    cx.colour(TEXT_PRIMARY),
                )
            }),
        )?;
        let lifted = Animated::new(cx.motion(), &lift.cast()?)?;
        // The band moves the whole button and grows its icon.
        let band = match (self.magnify.as_ref(), b.picture.visual()) {
            (Some(live), Some(icon)) => {
                let bound = live.bind(&root.cast()?, &icon.cast()?, self.picture_size())?;
                let r = b.base.frame();
                bound.set_centre(r.x + r.w / 2.0)?;
                Some(bound)
            }
            _ => None,
        };
        let icon_motion = match b.picture.visual() {
            Some(icon) => Some(IconMotion::bind(
                cx.motion(),
                &icon.cast()?,
                !super::bar::at_top(),
            )?),
            None => None,
        };
        *b.parts.borrow_mut() = Some(Parts {
            lifted,
            plates,
            front,
            back,
            hover,
            mark,
            marking,
            marked: None,
            alert,
            alerting: false,
            icon_motion,
            styled: entering,
            glow,
            dress,
            dressed_width: wide,
            _dressed: dressed,
            name,
            band,
        });
        // From now on it slides to a new place. A new app's first place is
        // laid out after this and taken at once: it rises where it stays.
        if entering {
            let (node, motion) = (b.base.node, Rc::clone(cx.motion()));
            cx.change_scene(move |_, scene| scene.animate(node, &motion, Some(MOVE)));
        } else {
            scene.animate(b.base.node, cx.motion(), Some(MOVE))?;
        }
        b.arrange()?;
        b.restyle()?;
        // A new app rises into the bar from the screen's edge, with its
        // icon: one not read yet is waited for a moment, hidden.
        if entering {
            let known = SHARED.with(|s| s.borrow().icons.contains_key(&self.icon_key(&b.id)));
            if known {
                b.rise()?;
            } else {
                if let Some(p) = b.parts.borrow().as_ref() {
                    p.lifted.opacity(0.0, None)?;
                }
                b.waiting.set(true);
                let late = Rc::downgrade(b);
                cx.ui.after(ICON_WAIT, move || {
                    if let Some(b) = late.upgrade() {
                        if b.waiting.replace(false) {
                            if let Err(e) = b.rise() {
                                crate::log::error("bar", &e);
                            }
                        }
                    }
                })?;
            }
        }
        Ok(())
    }

    /// Takes the pointer's events for a button.
    fn on(&self, b: &Rc<Button>, event: &Event) -> Result<bool> {
        if let Some(live) = self.magnify.as_ref() {
            match *event {
                Event::Pointer(_, (x, _)) if self.drag.borrow().is_none() => live.point(x)?,
                Event::Hover(_, false) | Event::DragStart(_) => live.hover(false)?,
                _ => {}
            }
        }
        if let Event::Hover(n, on) = *event {
            if n == b.base.node {
                if let Some(p) = self.previews() {
                    p.hover(&b.id, on);
                }
            }
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(p) = b.parts.borrow().as_ref() {
                p.hover.hover(on, true)?;
            }
            Ok(())
        };
        if let Event::Press(n, on) = *event {
            if n == b.base.node {
                let parts = b.parts.borrow();
                if let Some(m) = parts.as_ref().and_then(|p| p.icon_motion.as_ref()) {
                    m.press(on && b.base.enabled())?;
                }
            }
        }
        if b.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Down(_, p, _) => {
                self.down.set(Some((b.base.node, p)));
                b.pressed();
                Ok(true)
            }
            Event::Invoke(_, by) => {
                let keys = if by == By::Pointer {
                    KEYS.with(Cell::get)
                } else {
                    0
                };
                // Several windows show over it, and none changes (row
                // 21).
                let several = b.windows.borrow().len() > 1;
                match self.previews() {
                    Some(p) if several && keys & (MK_SHIFT | MK_CONTROL) == 0 => {
                        p.show_now(&b.id);
                    }
                    p => {
                        if let Some(p) = p {
                            p.close();
                        }
                        b.click(keys);
                    }
                }
                Ok(true)
            }
            Event::DragStart(_) => {
                if let Some(p) = self.previews() {
                    p.close();
                }
                self.drag_start(b)?;
                Ok(true)
            }
            Event::Drag(_, moved) => {
                self.drag_to(moved)?;
                Ok(true)
            }
            Event::DragEnd(_, cancelled) => {
                self.drag_end(cancelled)?;
                Ok(true)
            }
            Event::ContextMenu(_, _) => {
                if let Some(p) = self.previews() {
                    p.close();
                }
                self.context_menu(b)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// The app's menu, over its button (`04` S1.5, [`super::bar_menu`]);
    /// with Shift held, its window's own menu at the pointer.
    fn context_menu(&self, b: &Rc<Button>) -> Result<()> {
        let hwnds: Vec<isize> = b.windows.borrow().iter().map(|w| w.0).collect();
        // SAFETY: plain queries of the keyboard and the pointer.
        let (shift, at) = unsafe {
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            (GetKeyState(i32::from(VK_SHIFT.0)) < 0, at)
        };
        if shift {
            // As Windows: the window in front last, also of several.
            if let Some(&target) = launcher::front_to_back(&hwnds).first() {
                let theme = super::bar::system_theme();
                let menu = super::bar_menu::shared(&self.cx.ui, theme, super::direction());
                if let Some(menu) = menu {
                    // Windows' own menu, in its own language.
                    let rtl = crate::i18n::windows_reads_right_to_left();
                    menu.window_menu(target, (at.x, at.y), rtl);
                }
                return Ok(());
            }
        }
        let (name, icon) = (b.name.borrow().clone(), b.picture.pixels());
        self.app_menu(&b.id, &name, icon, b.pinned.get(), hwnds, b.base.frame())
    }

    /// The menu of the app `id` with the windows `hwnds`, over `frame`
    /// (DIPs, in the window).
    fn app_menu(
        &self,
        id: &str,
        name: &str,
        icon: Option<Rc<Pixels>>,
        pinned: bool,
        hwnds: Vec<isize>,
        frame: Rect,
    ) -> Result<()> {
        let theme = super::bar::system_theme();
        let direction = super::direction();
        let menu = super::bar_menu::shared(&self.cx.ui, theme, direction);
        let (Some(menu), Some(button)) = (menu, self.column(frame)) else {
            return Ok(());
        };
        let app = super::bar_menu::App {
            name,
            icon,
            pinned,
            windows: hwnds.len(),
            ends: ending::can_end(&hwnds),
        };
        let groups = super::bar_menu::jump_list(id, &hwnds);
        let (items, jump) = super::bar_menu::items(&app, groups);
        let (id, running) = (id.to_owned(), !hwnds.is_empty());
        menu.open(
            name,
            items,
            button,
            theme,
            direction,
            move |picked| match picked {
                super::bar_menu::OPEN => launch(&id),
                super::bar_menu::PIN => pin_or_unpin(&id, running),
                super::bar_menu::CLOSE => {
                    for &hwnd in &hwnds {
                        tracker::request_close_window(hwnd);
                    }
                }
                super::bar_menu::PROPERTIES => show_properties(&id, &hwnds),
                super::bar_menu::END => end_app(&hwnds),
                n if n >= super::bar_menu::JUMP => {
                    if let Some(target) = jump.get((n - super::bar_menu::JUMP) as usize) {
                        open_jump(target.clone(), id.clone());
                    }
                }
                _ => {}
            },
        )
    }

    fn drag_start(&self, b: &Rc<Button>) -> Result<()> {
        let Some(from) = self.index_of(b) else {
            return Ok(());
        };
        let start = match self.down.get() {
            Some((node, p)) if node == b.base.node => p,
            _ => {
                let r = b.base.frame();
                (r.x + r.w / 2.0, r.y + r.h / 2.0)
            }
        };
        *self.drag.borrow_mut() = Some(Drag {
            button: Rc::clone(b),
            start,
            from_x: b.base.frame().x,
            from,
            at: from,
            moved: (0.0, 0.0),
        });
        // Over the others; it takes each new place at once, under the
        // pointer.
        let root = &b.base.root;
        if let Ok(parent) = root.Parent() {
            parent.Children()?.Remove(root)?;
            parent.Children()?.InsertAtTop(root)?;
        }
        let (node, motion) = (b.base.node, Rc::clone(self.cx.motion()));
        self.cx
            .change_scene(move |_, scene| scene.animate(node, &motion, None));
        Ok(())
    }

    fn drag_to(&self, moved: (f32, f32)) -> Result<()> {
        let (node, at, middle) = {
            let mut drag = self.drag.borrow_mut();
            let Some(d) = drag.as_mut() else {
                return Ok(());
            };
            d.moved = moved;
            let middle = d.from_x + d.button.base.size().0 / 2.0 + moved.0;
            (d.button.base.node, d.at, middle)
        };
        let to = self.index_for(middle, node);
        if to != at {
            {
                let mut buttons = self.buttons.borrow_mut();
                let b = buttons.remove(at);
                buttons.insert(to, b);
            }
            if let Some(d) = self.drag.borrow_mut().as_mut() {
                d.at = to;
            }
            let row = self.node;
            self.cx.change_tree(move |tree| {
                tree.detach(node);
                tree.insert(row, to, node);
            });
        }
        self.follow()
    }

    /// Where a dragged button whose middle is at `x` goes among the others.
    fn index_for(&self, x: f32, dragged: NodeId) -> usize {
        let rtl = self.cx.rtl();
        self.buttons
            .borrow()
            .iter()
            .filter(|b| b.base.node != dragged)
            .filter(|b| {
                let r = b.base.frame();
                let middle = r.x + r.w / 2.0;
                if rtl {
                    middle > x
                } else {
                    middle < x
                }
            })
            .count()
    }

    /// The band learns where each app rests.
    fn place_band(&self) -> Result<()> {
        for b in self.buttons.borrow().iter() {
            let r = b.base.frame();
            if let Some(own) = b.parts.borrow().as_ref().and_then(|p| p.band.as_ref()) {
                own.set_centre(r.x + r.w / 2.0)?;
            }
        }
        if let Some(more) = self.more.borrow().as_ref() {
            let r = more.base.frame();
            if let Some(own) = more.parts.borrow().as_ref().and_then(|p| p.band.as_ref()) {
                own.set_centre(r.x + r.w / 2.0)?;
            }
        }
        Ok(())
    }

    /// The dragged button's content under the pointer, wherever its place
    /// is now.
    fn follow(&self) -> Result<()> {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else {
            return Ok(());
        };
        let parts = d.button.parts.borrow();
        let Some(p) = parts.as_ref() else {
            return Ok(());
        };
        let x = d.from_x + d.moved.0 - d.button.base.frame().x;
        p.lifted.offset(
            Vector3 {
                X: x,
                Y: 0.0,
                Z: 0.0,
            },
            None,
        )
    }

    fn drag_end(&self, cancelled: bool) -> Result<()> {
        let Some(d) = self.drag.borrow_mut().take() else {
            return Ok(());
        };
        let (x, y) = (d.start.0 + d.moved.0, d.start.1 + d.moved.1);
        let (w, h) = self.window.upgrade().map_or((0.0, 0.0), |w| w.size());
        let off = !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y);
        let node = d.button.base.node;
        if cancelled || off {
            // Back where it was: nothing changes.
            {
                let mut buttons = self.buttons.borrow_mut();
                let b = buttons.remove(d.at);
                buttons.insert(d.from, b);
            }
            let (row, from) = (self.node, d.from);
            self.cx.change_tree(move |tree| {
                tree.detach(node);
                tree.insert(row, from, node);
            });
        } else if d.at != d.from {
            let before = self.id_at(d.at + 1);
            let moved = SHARED.with(|s| {
                s.borrow_mut()
                    .order
                    .move_before(&d.button.id, before.as_deref())
            });
            if moved {
                save();
            }
        }
        // It settles into its place; from now on it slides again.
        if let Some(p) = d.button.parts.borrow().as_ref() {
            p.lifted.offset(Vector3::default(), Some(MOVE))?;
        }
        let motion = Rc::clone(self.cx.motion());
        self.cx
            .change_scene(move |_, scene| scene.animate(node, &motion, Some(MOVE)));
        let stale = self.stale.replace(false);
        if stale || !cancelled {
            refresh_all();
        }
        Ok(())
    }

    /// The wheel turned by `delta` over `p`: each notch brings the app's
    /// next window (down) or the one before (up) forward.
    fn wheel(&self, p: (f32, f32), delta: i32) {
        let Some(b) = self.button_at(p) else {
            self.wheel.set(0);
            // Anywhere else on the bar: the volume, when that is chosen
            // (`07` P2's handy extras).
            if super::extras::doing().bar_volume {
                super::mouse::turn_volume(delta);
            }
            return;
        };
        let total = self.wheel.get() + delta;
        let notches = total / WHEEL_DELTA;
        self.wheel.set(total % WHEEL_DELTA);
        if notches == 0 {
            return;
        }
        let windows: Vec<isize> = b.windows.borrow().iter().map(|w| w.0).collect();
        let step = if notches < 0 { 1 } else { -1 };
        if let Some(next) = order::next(&windows, launcher::foreground(), step) {
            bring(next);
        }
    }
}

impl Button {
    /// A new app rises into the bar from the screen's edge and its mark
    /// grows from a dot, as on Windows 11.
    fn rise(&self) -> Result<()> {
        let parts = self.parts.borrow();
        let Some(p) = parts.as_ref() else {
            return Ok(());
        };
        p.lifted.enter(edge(), 0)?;
        let cx = &self.base.cx;
        if let (Some((w, h)), false) = (p.marked, cx.motion().reduced()) {
            let pixels = |(w, h): (f32, f32)| Vector2 {
                X: cx.snap(w),
                Y: cx.snap(h),
            };
            p.marking.size(pixels((h, h)), None)?;
            p.marking.size(pixels((w, h)), Some(MOVE))?;
        }
        Ok(())
    }

    /// Takes what `want` says of its app.
    fn take(&self, want: &Want) {
        self.pinned.set(want.pinned);
        *self.windows.borrow_mut() = want.windows.clone();
        self.front.set(want.front);
        self.asking.set(want.asking);
    }

    /// The mouse is down on it: a click that will minimise its window has
    /// its effect ready by the time the button comes up.
    fn pressed(&self) {
        let windows = self.windows.borrow();
        let foreground = launcher::foreground();
        if let [(hwnd, ..)] = windows[..] {
            if hwnd == foreground {
                super::bar_flight::get_ready(hwnd);
            }
        }
    }

    /// What a click does, with `keys` held (`wParam`'s).
    fn click(self: &Rc<Self>, keys: usize) {
        let windows = self.windows.borrow().clone();
        if keys & MK_SHIFT != 0 || windows.is_empty() {
            self.open();
            return;
        }
        let foreground = launcher::foreground();
        if keys & MK_CONTROL != 0 {
            let open: Vec<isize> = windows.iter().map(|w| w.0).collect();
            if let Some(next) = order::next(&open, foreground, 1) {
                bring(next);
            }
            return;
        }
        let hwnds: Vec<isize> = windows.iter().map(|w| w.0).collect();
        // Minimised or not as Windows says now: the model hears of a window
        // minimised a moment ago only after the click.
        let front_to_back: Vec<(isize, bool)> = launcher::front_to_back(&hwnds)
            .into_iter()
            .map(|h| (h, launcher::minimized(h)))
            .collect();
        match order::click(&front_to_back, foreground) {
            Click::Open => self.open(),
            Click::Front(hwnd) => bring(hwnd),
            Click::Minimize(hwnd) => super::bar_flight::minimize(hwnd),
        }
    }

    /// Opens its app. With the look's bounce on its icon hops until a
    /// window more shows, [`bar_motion::OPENING_LIMIT`] at most (Muelle's
    /// dock).
    fn open(self: &Rc<Self>) {
        launch(&self.id);
        if !super::bar_parts::current().bounce {
            return;
        }
        {
            let parts = self.parts.borrow();
            let Some(m) = parts.as_ref().and_then(|p| p.icon_motion.as_ref()) else {
                return;
            };
            let at = metrics();
            if let Err(e) = m.hop(None, bar_motion::hop_height(at.icon, at.depth)) {
                crate::log::error("bar", &e);
                return;
            }
        }
        let number = self.openings.get() + 1;
        self.openings.set(number);
        self.opening
            .set(Some((self.windows.borrow().len(), number)));
        let me = Rc::downgrade(self);
        let limit = Duration::from_secs_f32(bar_motion::OPENING_LIMIT);
        let landing = self.base.cx.ui.after(limit, move || {
            if let Some(me) = me.upgrade() {
                if me.opening.get().is_some_and(|(_, n)| n == number) {
                    me.opening.set(None);
                    let parts = me.parts.borrow();
                    if let Some(m) = parts.as_ref().and_then(|p| p.icon_motion.as_ref()) {
                        if let Err(e) = m.land() {
                            crate::log::error("bar", &e);
                        }
                    }
                }
            }
        });
        if let Err(e) = landing {
            crate::log::error("bar", &e);
        }
    }

    /// Its width along the bar as the look shows names now: the slot,
    /// and with its name the name's room after the icon (see
    /// [`NAME_GAP`]).
    fn wanted_width(&self) -> f32 {
        let running = !self.windows.borrow().is_empty();
        app_width(
            &self.base.cx,
            &self.name.borrow(),
            self.front.get(),
            running,
        )
    }

    /// Its parts where they go in its frame: the plates across it (the
    /// slot's edge in from each end), the icon's glow and mark under the
    /// icon at the start, the name after it.
    fn arrange(&self) -> Result<()> {
        let mut parts = self.parts.borrow_mut();
        let Some(p) = parts.as_mut() else {
            return Ok(());
        };
        // On whole pixels, as the icon is: sharp edges at any scale.
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        let m = metrics();
        let plate = m.plate;
        let inset = (m.slot - plate) / 2.0;
        let wide = plate_width(w);
        let top = cx.snap(((h - plate) / 2.0).max(0.0));
        p.plates.SetOffset(Vector3 {
            X: cx.snap(cx.x(inset, wide, w)),
            Y: top,
            Z: 0.0,
        })?;
        p.plates.SetSize(Vector2 { X: wide, Y: plate })?;
        if (p.dressed_width - wide).abs() > 0.01 {
            let look = super::bar_parts::current();
            p._dressed =
                super::bar_parts::dress_plate(cx, &p.dress, &look, (wide, plate), Backdrop::Host)?;
            p.dressed_width = wide;
        }
        self.size_plates(p, wide)?;
        // The glow behind the icon, in the slot at the start.
        p.glow.SetOffset(Vector3 {
            X: cx.x(0.0, plate, wide),
            Y: 0.0,
            Z: 0.0,
        })?;
        let mark = p.marking.target(Prop::Size);
        let mark = Vector2 {
            X: mark[0],
            Y: mark[1],
        };
        let y = mark_top(cx, h, plate, mark.Y);
        // Its middle there; its edges on whole pixels at rest.
        let start = cx.snap(cx.x((m.slot - mark.X) / 2.0, mark.X, w));
        p.marking.offset(
            Vector3 {
                X: start + mark.X / 2.0,
                Y: y,
                Z: 0.0,
            },
            None,
        )?;
        // The name after the icon, in its room, on the line's middle.
        let from = (m.slot + m.icon) / 2.0 + NAME_GAP;
        let room = (w - from - NAME_END).max(0.0);
        let line = vanta_ui::widgets::line_height(cx, Style::CAPTION);
        p.name.resize(cx, (room, line))?;
        p.name.visual().SetOffset(Vector3 {
            X: cx.snap(cx.x(from, room, w)),
            Y: cx.snap((h - line) / 2.0),
            Z: 0.0,
        })?;
        Ok(())
    }

    /// The plate of the app in front, and the second one's edge with
    /// several windows, across `wide`.
    fn size_plates(&self, p: &Parts, wide: f32) -> Result<()> {
        let cx = &self.base.cx;
        let plate = metrics().plate;
        let several = self.windows.borrow().len() > 1;
        // With several windows the plate behind shows its edge on the
        // start side, as on Windows 11.
        let width = if several { wide - STACK } else { wide };
        p.front.SetSize(Vector2 { X: width, Y: plate })?;
        p.front.SetOffset(Vector3 {
            X: cx.x(wide - width, width, wide),
            Y: 0.0,
            Z: 0.0,
        })?;
        p.back.SetSize(Vector2 { X: wide, Y: plate })?;
        p.alert.SetSize(Vector2 { X: wide, Y: plate })?;
        Ok(())
    }

    /// Shows its marks for its windows now.
    fn restyle(&self) -> Result<()> {
        let mut parts = self.parts.borrow_mut();
        let Some(p) = parts.as_mut() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let look = super::bar_parts::current();
        let plate = metrics().plate;
        let count = self.windows.borrow().len();
        let front = self.front.get() && count > 0;
        let several = count > 1;
        // The look may leave the app in front as the others are.
        let raised = front && look.highlight;
        p.front.SetIsVisible(raised)?;
        p.back.SetIsVisible(raised && several)?;
        let shown = count > 0;
        let asking = self.asking.get() && shown;
        // A change moves once it was styled; with reduced motion the
        // springs are 90-ms fades (`02` §5).
        let live = p.styled;
        p.styled = true;
        let still = cx.motion().reduced();
        let spring = live.then_some(MOVE);
        let appeared = shown && p.marked.is_none();
        let started_asking = asking && !p.alerting;
        p.mark
            .SetIsVisible(!matches!(look.mark, Mark::Glow | Mark::Hidden))?;
        p.glow.SetIsVisible(shown && look.mark == Mark::Glow)?;
        let pixels = |(w, h): (f32, f32)| Vector2 {
            X: cx.snap(w),
            Y: cx.snap(h),
        };
        if shown {
            // Asking for attention: red, and twice the front's length.
            let (w, h) = if asking {
                bar_motion::asking_mark(super::bar_parts::mark_size(&look, true), plate)
            } else {
                super::bar_parts::mark_size(&look, front)
            };
            let colour = if asking {
                cx.seen(status(DANGER, cx.theme))
            } else {
                super::bar_parts::mark_colour(cx, &look, front)
            };
            let pill = Look::new(h / 2.0, colour, None).flat();
            p.mark.SetBrush(&cx.plate(pill, false)?)?;
            if appeared {
                // It grows from a dot, as on Windows 11.
                p.marking.size(pixels((h, h)), None)?;
                p.marking.opacity(1.0, None)?;
            }
            p.marking.size(pixels((w, h)), spring)?;
            p.marked = Some((w, h));
            if look.mark == Mark::Glow {
                p.glow
                    .SetBrush(&super::bar_parts::glow(cx, &look, front)?)?;
                p.glow.SetSize(Vector2 { X: plate, Y: plate })?;
            }
        } else if let Some((_, h)) = p.marked.take() {
            // Its last window closed: the mark shrinks to a dot and goes.
            p.marking.size(pixels((h, h)), spring)?;
            p.marking.opacity(0.0, spring)?;
        } else {
            p.marking.opacity(0.0, None)?;
        }
        // Asking for attention its plate lights, pulsing as on Windows 11
        // and then steady, until it comes forward.
        let corners = super::bar_parts::plate_radius(&look, plate);
        let lit = Look::new(corners, soft(status(DANGER, cx.theme), cx.theme), None).flat();
        p.alert.SetBrush(&cx.plate(lit, false)?)?;
        p.alert.SetIsVisible(asking)?;
        if started_asking {
            if live && !still {
                let pulse = cx
                    .motion()
                    .keyframes(bar_motion::pulse_seconds(), &bar_motion::pulse_frames())?;
                p.alert.StartAnimation(h!("Opacity"), &pulse)?;
            } else if live {
                // Reduced motion: no pulse; it fades in and stays.
                let fade = cx
                    .motion()
                    .keyframes(REDUCED_FADE, &[(0.0, 0.0), (1.0, 1.0)])?;
                p.alert.StartAnimation(h!("Opacity"), &fade)?;
            } else {
                p.alert.SetOpacity(1.0)?;
            }
        } else if !asking && p.alerting {
            p.alert.StopAnimation(h!("Opacity"))?;
            p.alert.SetOpacity(1.0)?;
        }
        p.alerting = asking;
        // With the look's bounce on: an app opened from the bar lands when
        // its window shows; one opened elsewhere hops once; one asking for
        // attention hops three times (Muelle's dock).
        if let Some(m) = p.icon_motion.as_ref() {
            let at = metrics();
            let height = bar_motion::hop_height(at.icon, at.depth);
            if let Some((before, _)) = self.opening.get() {
                if count > before {
                    self.opening.set(None);
                    m.land()?;
                }
            } else if look.bounce && live {
                if started_asking {
                    m.hop(Some(bar_motion::ATTENTION_HOPS), height)?;
                } else if appeared {
                    m.hop(Some(bar_motion::ELSEWHERE_HOPS), height)?;
                }
            }
        }
        drop(parts);
        self.arrange()
    }
}

/// The way to the screen's edge the bar is on: where an app comes into
/// the bar from and goes to.
fn edge() -> Vector2 {
    Vector2 {
        X: 0.0,
        Y: if super::bar::at_top() { -1.0 } else { 1.0 },
    }
}

/// `b`, its app closed, sinks to the screen's edge and fades where it is;
/// then `apps` takes it out of the row, and the others close up.
fn sink(b: &Rc<Button>, cx: &Context, apps: Weak<Inner>) -> Result<()> {
    let parts = b.parts.borrow();
    let Some(p) = parts.as_ref() else {
        return Ok(());
    };
    p.lifted.leave(edge(), 0, || {})?;
    // Gone once its spring is: Composition says so only long after.
    let sunk = if cx.motion().reduced() {
        REDUCED_FADE
    } else {
        POP.scaled(LEAVE_SHARE).settles(STILL)
    };
    let gone = Rc::downgrade(b);
    cx.ui.after(Duration::from_secs_f32(sunk), move || {
        let Some(b) = gone.upgrade() else {
            return;
        };
        if !b.sinking.replace(false) {
            // It came back meanwhile.
            return;
        }
        if let Some(apps) = apps.upgrade() {
            if let Err(e) = apps.refresh() {
                crate::log::error("bar", &e);
            }
        }
    })
}

/// `b`, taken out of the row, sinks to the screen's edge and fades in
/// `parent` while the others close up, as a closed app does on Windows 11;
/// then it goes.
fn leave(b: &Rc<Button>, parent: &ContainerVisual) -> Result<()> {
    let parts = b.parts.borrow();
    let Some(p) = parts.as_ref() else {
        return Ok(());
    };
    parent.Children()?.InsertAtTop(&b.base.root)?;
    let (keep, from) = (Rc::clone(b), parent.clone());
    p.lifted.leave(edge(), 0, move || {
        if let Err(e) = from.Children().and_then(|c| c.Remove(&keep.base.root)) {
            crate::log::error("bar", &e);
        }
    })
}

/// An app's width along the bar with `m`'s sizes and a name `name` DIPs
/// wide beside its icon (none: 0): the slot, and the name's room after it,
/// cut at [`NAME_MAX`].
pub fn named_width(m: &Metrics, name: f32) -> f32 {
    let room = name.ceil().min(NAME_MAX);
    if room > 0.0 {
        (m.slot + m.icon) / 2.0 + NAME_GAP + room + NAME_END
    } else {
        m.slot
    }
}

/// How wide the app `name` is along the bar as the look shows names now, in
/// `front` or not, with windows (`running`) or none.
fn app_width(cx: &Context, name: &str, front: bool, running: bool) -> f32 {
    let shown = match super::bar_parts::current().labels {
        Labels::Never => false,
        Labels::Active => front && running,
        Labels::Always => true,
    };
    let name = if shown {
        cx.measure(name, Style::CAPTION)
    } else {
        0.0
    };
    named_width(&metrics(), name)
}

/// Where a mark `high` starts in a button `h` high: just inside its
/// plate's edge, a pixel from it, on the screen's edge's side (under the
/// icon at the bottom, as Windows 11's) or the other, as the look says.
fn mark_top(cx: &Context, h: f32, plate: f32, high: f32) -> f32 {
    let top = cx.snap(((h - plate) / 2.0).max(0.0));
    let pixel = space::BORDER_PX / cx.scale;
    let edge_side =
        super::bar::at_top() == (super::bar_parts::current().mark_side == MarkSide::Inner);
    if edge_side {
        cx.snap(top + plate) - pixel - high
    } else {
        top + pixel
    }
}

/// How many of the apps come before the one `used` when that one, out of
/// its order, has the row's last place, with a button `more` wide after it
/// for the others: none where it has a place in its order.
fn with_used(widths: &[f32], room: f32, more: f32, used: usize) -> Option<usize> {
    if widths.iter().sum::<f32>() <= room {
        return None;
    }
    let mut left = room - more - widths.get(used)?;
    if left < 0.0 {
        return None;
    }
    let kept = widths
        .iter()
        .take_while(|&&w| {
            left -= w;
            left >= 0.0
        })
        .count();
    // The next one anyway: it is where it belongs.
    (used > kept).then_some(kept)
}

/// How many of the apps, `widths` wide in their order, have a place in
/// `room`: all of them, or as many as leave the place of a button `more`
/// wide for the others.
fn fitting(widths: &[f32], room: f32, more: f32) -> usize {
    if widths.iter().sum::<f32>() <= room {
        return widths.len();
    }
    let mut left = room - more;
    widths
        .iter()
        .take_while(|&&w| {
            left -= w;
            left >= 0.0
        })
        .count()
}

/// An app without a place, as the list of them names it.
struct Listed {
    id: String,
    name: String,
    icon: Option<Rc<Pixels>>,
    /// Its windows and their titles.
    windows: Vec<(isize, String)>,
}

/// The list of `apps`: one item an app, with its windows under it when it
/// has several; and what each item stands for, by its id: an app, and the
/// windows that come forward (none: it opens).
fn listed(apps: &[Listed]) -> (Vec<Item>, Vec<(String, Vec<isize>)>) {
    let mut opens: Vec<(String, Vec<isize>)> = Vec::new();
    let mut stands = |id: &str, windows: Vec<isize>| {
        opens.push((id.to_owned(), windows));
        opens.len() as u32 - 1
    };
    let items = apps
        .iter()
        .map(|app| {
            let all = app.windows.iter().map(|w| w.0).collect();
            let id = stands(&app.id, all);
            let mut item = Item::action(id, app.name.as_str());
            if app.windows.len() > 1 {
                let windows = app.windows.iter().map(|(hwnd, title)| {
                    let title = if title.is_empty() { &app.name } else { title };
                    Item::action(stands(&app.id, vec![*hwnd]), title.as_str())
                });
                item = Item {
                    id,
                    ..Item::sub(app.name.as_str(), windows.collect())
                };
            }
            match &app.icon {
                Some(icon) => item.image(Rc::clone(icon)),
                None => item,
            }
        })
        .collect();
    (items, opens)
}

/// `b` as wide as the look shows it now (see [`Button::wanted_width`]).
fn fit(tree: &mut Tree, b: &Button) {
    let w = b.wanted_width();
    b.width.set(w);
    tree.set_props(
        b.base.node,
        Props {
            min: Size::new(w, 0.0),
            max: Size::new(w, f32::INFINITY),
            ..Props::default()
        },
    );
}

/// Icons and names loaded at `px` pixels reach the bars, unless they were
/// asked for before the icons changed ([`read_again`], `turn`).
fn delivered(turn: u32, px: u32, light: bool, got: Vec<(String, String, Option<Pixels>)>) {
    if SHARED.with(|s| s.borrow().turn != turn) {
        return;
    }
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        for (id, name, pixels) in got {
            let key = (id.clone(), px, light);
            s.asked.remove(&key);
            s.stale.remove(&key);
            s.icons.insert(key, pixels.map(Rc::new));
            s.names.insert(id, plain(&name));
        }
    });
    let live: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().live.iter().filter_map(Weak::upgrade).collect());
    for apps in live {
        let buttons = apps.buttons.borrow().clone();
        for b in buttons {
            if let Some(name) = SHARED.with(|s| s.borrow().names.get(&b.id).cloned()) {
                if *b.name.borrow() != name {
                    *b.name.borrow_mut() = name;
                    if let Some(p) = b.parts.borrow().as_ref() {
                        if let Err(e) = p.name.repaint() {
                            crate::log::error("bar", &e);
                        }
                    }
                }
            }
            if let Err(e) = apps.give_icon(&b) {
                crate::log::error("bar", &e);
            }
        }
        if let Err(e) = apps.name_buttons() {
            crate::log::error("bar", &e);
        }
        // Each button is as wide as the name it has now.
        apps.refit();
        if let Err(e) = apps.recount() {
            crate::log::error("bar", &e);
        }
    }
}

/// `id`'s name and its icon at `px` pixels for a light or dark bar: the
/// look Apps gave it (`looks`, see [`super::bar_looks`]) drawn as it is,
/// else the first of its sources with an icon, else Windows' program icon,
/// never a blank page; `scaled` above Windows' taskbar size (see
/// [`WINDOWS_ICON`]). Kept in `cache` until a source changes. A browser's
/// profile has the icon and the name the browser gave it, as on Windows'
/// taskbar, else its browser's; they are kept in `profiles`. Off the UI
/// thread, with COM.
fn visual(
    id: &str,
    px: u32,
    light: bool,
    scaled: bool,
    looks: &HashMap<String, (String, i32)>,
    (cache, profiles): (Option<&IconCache>, Option<&Path>),
) -> (String, Option<IconImage>) {
    let profile = browser_profiles::looks(id, profiles);
    let (sources, name) = match &profile {
        Some(p) => (vec![PathBuf::from(&p.program)], p.name.clone()),
        None => describe(id),
    };
    let look = looks.get(&id.to_lowercase()).or_else(|| {
        let p = profile.as_ref()?;
        looks.get(&p.program.to_lowercase()).or(p.icon.as_ref())
    });
    let stamp = icon_cache::stamps(
        look.iter()
            .map(|(file, index)| icon_cache::location_stamp(file, *index))
            .chain(sources.iter().map(|s| source_stamp(s))),
    );
    let read = || {
        let icon = look
            .and_then(|(file, index)| icons::load_icon_at(file, *index, px).ok())
            .or_else(|| {
                sources.iter().find_map(|s| {
                    let s = s.to_string_lossy();
                    if scaled {
                        icons::load_icon_scaled(&s, px, light).ok()
                    } else {
                        icons::load_icon(&s, px, light).ok()
                    }
                })
            })
            .or_else(|| icons::generic_app_icon(px))?;
        Some(AppVisual {
            name: name.clone(),
            icon,
        })
    };
    // A Store app may have a logo for light taskbars: each keeps its own.
    let theme = if light && id.starts_with(tracker::APPS_FOLDER) {
        "|light"
    } else {
        ""
    };
    let how = if scaled { "|scaled" } else { "" };
    let got = match cache {
        Some(cache) => cache.get(&format!("{id}{theme}{how}"), px, stamp, read),
        None => read(),
    };
    (name, got.map(|v| v.icon))
}

/// Validity of what `source` gives: the file's time, and for a shortcut
/// that names its icon the time of that icon's file too.
fn source_stamp(source: &Path) -> u64 {
    let text = source.to_string_lossy();
    let own = icon_cache::stamp_of(&text);
    match tracker::is_shortcut(&text)
        .then(|| icons::link_icon_location(source))
        .flatten()
    {
        Some((file, index)) => icon_cache::stamps([own, icon_cache::location_stamp(&file, index)]),
        None => own,
    }
}

/// What gives `id` its icon, the first that has one, and its name: the
/// shortcut that pins it (on Windows' taskbar or kept by VANTA) names it;
/// a desktop program takes the shortcut's icon, and an app Windows
/// registers (`shell:AppsFolder\...`) its own, as the Start menu draws it
/// (its shortcut on the taskbar may hold none). Off the UI thread, with
/// COM.
fn describe(id: &str) -> (Vec<PathBuf>, String) {
    if is_file_explorer(id) {
        // As Windows shows its pin: the Start menu's File Explorer.
        let name = display_name(FILE_EXPLORER).unwrap_or_else(|| stem(id));
        return (vec![PathBuf::from(FILE_EXPLORER), PathBuf::from(id)], name);
    }
    let link = pins::kept_shortcut_for(id).or_else(|| pins::shortcut_for_program(id));
    let registered = id.starts_with(tracker::APPS_FOLDER);
    let name = match &link {
        Some(link) => stem(link),
        None if registered => display_name(id).unwrap_or_else(|| fallback_name(id)),
        None if tracker::is_program(id) => {
            crate::app_names::file_description(id).unwrap_or_else(|| stem(id))
        }
        None => stem(id),
    };
    let mut sources = vec![PathBuf::from(id)];
    if let Some(link) = link {
        let link = PathBuf::from(link);
        if registered {
            sources.push(link);
        } else {
            sources.insert(0, link);
        }
    }
    (sources, name)
}

/// File Explorer as Windows registers it, apart from Explorer's program.
const FILE_EXPLORER: &str = r"shell:AppsFolder\Microsoft.Windows.Explorer";

/// Whether `id` is File Explorer's own program, as its pin is (Muelle's
/// `launcher::is_file_explorer`).
fn is_file_explorer(id: &str) -> bool {
    std::env::var("WINDIR")
        .is_ok_and(|windir| format!(r"{windir}\explorer.exe").eq_ignore_ascii_case(id))
}

/// `name` without the direction marks Windows puts around some programs'
/// descriptions: the bar's own direction lays it out.
fn plain(name: &str) -> String {
    name.trim_matches(|c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'))
        .trim()
        .to_owned()
}

/// A file's name without its extension.
fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map_or_else(|| path.to_owned(), |s| s.to_string_lossy().into_owned())
}

/// `id`'s name as far as it is known.
fn name_of(id: &str) -> String {
    SHARED
        .with(|s| s.borrow().names.get(id).cloned())
        .unwrap_or_else(|| fallback_name(id))
}

/// An app's name until the shell's comes.
fn fallback_name(id: &str) -> String {
    if let Some(profile) = browser_profiles::Profile::parse(id) {
        return profile.fallback_name();
    }
    match id.strip_prefix(tracker::APPS_FOLDER) {
        Some(aumid) => aumid.split('!').next_back().unwrap_or(aumid).to_owned(),
        None => stem(id),
    }
}

/// The shell's name for `parsing` (`shell:AppsFolder\...`): as the Start
/// menu shows it.
fn display_name(parsing: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    let parsing = HSTRING::from(parsing);
    // SAFETY: `parsing` outlives the call; COM is on this thread.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&parsing, None) }.ok()?;
    // SAFETY: A live item; the name it gives is freed below, once.
    unsafe {
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text
    }
}

impl Widget for Apps {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.visual)?;
        // The row slides to a new place, as the others round it make room
        // (Windows 11's taskbar centres its icons so).
        scene.animate(me.node, me.cx.motion(), Some(MOVE))?;
        me.shown.set(true);
        let buttons = me.buttons.borrow().clone();
        for b in &buttons {
            me.show_button(tree, scene, b, false)?;
        }
        let more = me.more.borrow().clone();
        match more {
            Some(more) => me.show_more(tree, scene, &more),
            None => Ok(()),
        }
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let buttons = me.buttons.borrow().clone();
        for b in &buttons {
            b.base.place(tree)?;
            b.picture.place(tree)?;
            b.arrange()?;
        }
        me.place_more(tree)?;
        me.place_band()?;
        me.follow()?;
        me.take_room(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        // In the edit mode the bar's editor takes the pointer.
        if super::bar::editing() {
            return;
        }
        for b in self.0.buttons.borrow().iter() {
            map.insert(
                b.base.node,
                Interactive {
                    // Windows' own: reached with Win+T, which stays Windows'.
                    focusable: false,
                    draggable: true,
                    // The band follows it while the apps magnify.
                    follows_pointer: self.0.magnify.is_some(),
                    ..b.base.interactive()
                },
            );
        }
        if let Some(more) = self.0.more.borrow().as_ref() {
            map.insert(
                more.base.node,
                Interactive {
                    focusable: false,
                    follows_pointer: self.0.magnify.is_some(),
                    ..more.base.interactive()
                },
            );
        }
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let node = match *event {
            Event::Hover(n, _)
            | Event::Pointer(n, _)
            | Event::Press(n, _)
            | Event::Down(n, _, _)
            | Event::Invoke(n, _)
            | Event::DragStart(n)
            | Event::Drag(n, _)
            | Event::DragEnd(n, _)
            | Event::ContextMenu(Some(n), _) => n,
            _ => return Ok(false),
        };
        let b = self
            .0
            .buttons
            .borrow()
            .iter()
            .find(|b| b.base.node == node)
            .cloned();
        if let Some(b) = b {
            return self.0.on(&b, event);
        }
        let more = self.0.more.borrow().clone();
        match more.filter(|m| m.base.node == node) {
            Some(more) => self.0.on_more(&more, event),
            None => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        for b in self.0.buttons.borrow().iter() {
            out.push(Access::new(
                b.base.node,
                Role::Button,
                b.name.borrow().clone(),
            ));
        }
        if let Some(more) = self.0.more.borrow().as_ref() {
            out.push(Access::new(more.base.node, Role::Button, tr("More apps")));
        }
    }
}

// ------------------------------------------------------------ dropped files

/// What is being dragged over a bar from another program.
#[derive(Default)]
struct Held {
    /// Shortcuts to programs: pinned where they are let go.
    links: Vec<PathBuf>,
    /// The app whose button it rests on, and since when (a count, so a
    /// timer that fires late knows it is stale).
    over: Option<String>,
    rest: u64,
}

thread_local! {
    static HELD: RefCell<Held> = RefCell::default();
}

/// What a drop over the bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// Nothing.
    Nothing,
    /// Pinned there.
    Pin,
}

/// Files came over the bar in `hwnd`: shortcuts to programs are pinned
/// when let go; anything else only brings a running app's window forward
/// when held over its button. What the pointer may do.
pub fn drag_enter(hwnd: isize, files: &[PathBuf], screen: (i32, i32)) -> Dropped {
    let links = files
        .iter()
        .filter(|f| pinnable(f))
        .cloned()
        .collect::<Vec<_>>();
    let all = !links.is_empty() && links.len() == files.len();
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        let rest = h.rest + 1;
        *h = Held {
            links: if all { links } else { Vec::new() },
            over: None,
            rest,
        };
    });
    drag_over(hwnd, screen)
}

/// Whether `file` is a shortcut to a program (a browser's profile too) or a
/// Store app: what the taskbar pins when it is dropped on it.
fn pinnable(file: &Path) -> bool {
    let name = file.to_string_lossy();
    if !tracker::is_shortcut(&name) {
        return false;
    }
    pins::shortcut_id(file).is_some_and(|id| {
        tracker::is_program(&id)
            || browser_profiles::is_profile(&id)
            || id.starts_with(tracker::APPS_FOLDER)
    })
}

/// The drag moved to `screen` (physical pixels).
pub fn drag_over(hwnd: isize, screen: (i32, i32)) -> Dropped {
    let pins = HELD.with(|h| !h.borrow().links.is_empty());
    if pins {
        return Dropped::Pin;
    }
    let over = find(hwnd)
        .and_then(|apps| {
            let p = apps.window.upgrade()?.from_screen(screen.0, screen.1)?;
            apps.app_at(p)
        })
        .filter(|(_, windows)| !windows.is_empty());
    let id = over.map(|(id, _)| id);
    let rest = HELD.with(|h| {
        let mut h = h.borrow_mut();
        if h.over == id {
            return None;
        }
        h.over.clone_from(&id);
        h.rest += 1;
        id.is_some().then_some(h.rest)
    });
    if let Some(rest) = rest {
        hold(hwnd, rest);
    }
    Dropped::Nothing
}

/// After a moment's rest on a running app, its window comes forward so the
/// file can be dropped into it (Muelle's dock's 600 ms; Windows 11 took 0.4
/// to 0.7 s).
fn hold(hwnd: isize, rest: u64) {
    let Some(apps) = find(hwnd) else {
        return;
    };
    let waited = apps.cx.ui.after(Duration::from_millis(600), move || {
        let id = HELD.with(|h| {
            let h = h.borrow();
            (h.rest == rest).then(|| h.over.clone()).flatten()
        });
        let windows = id.and_then(|id| {
            let apps = find(hwnd)?;
            let b = apps.buttons.borrow().iter().find(|b| b.id == id).cloned()?;
            let w: Vec<isize> = b.windows.borrow().iter().map(|w| w.0).collect();
            Some(w)
        });
        if let Some(windows) = windows.filter(|w| !w.is_empty()) {
            launcher::activate(&launcher::front_to_back(&windows));
        }
    });
    if let Err(e) = waited {
        crate::log::error("bar", &e);
    }
}

/// The drag left the bar.
pub fn drag_leave() {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        h.links.clear();
        h.over = None;
        h.rest += 1;
    });
}

/// The files were let go at `screen`: shortcuts to programs are pinned
/// there, once each; nothing else happens.
pub fn drop_files(hwnd: isize, screen: (i32, i32)) -> Dropped {
    let links = HELD.with(|h| std::mem::take(&mut h.borrow_mut().links));
    drag_leave();
    if links.is_empty() {
        return Dropped::Nothing;
    }
    let before = find(hwnd).and_then(|apps| {
        let p = apps.window.upgrade()?.from_screen(screen.0, screen.1)?;
        apps.before_at(p.0)
    });
    let mut pinned = false;
    for link in links {
        let Some(id) = pins::keep_shortcut(&link) else {
            continue;
        };
        pinned |= SHARED.with(|s| {
            let mut s = s.borrow_mut();
            let at = before.as_deref().and_then(|b| s.order.find(b));
            let id = pinned_as(&s.order, id);
            let pinned = s.order.pin(&id, at);
            // A browser's windows go into its new pin.
            let model = s.model.clone();
            s.take(&model);
            pinned
        });
    }
    if pinned {
        save();
        refresh_all();
        learn();
    }
    Dropped::Pin
}

#[cfg(test)]
mod tests {
    use super::{fitting, icons, listed, named_width, plain, stem, visual, with_used, Listed};
    use super::{gathered, pinned_as, Named, Shared};
    use std::collections::HashMap;
    use vanta_core::bar_look::BarLook;
    use vanta_shell::grouping::Pin;
    use vanta_shell::order::Order;
    use vanta_shell::tasks::{App, Model, Window};
    use vanta_ui::widgets::menu::What;

    #[test]
    fn apps_that_find_no_place_leave_one_for_the_button_they_are_behind() {
        let apps = [44.0; 6];
        assert_eq!(fitting(&apps, f32::INFINITY, 44.0), 6);
        assert_eq!(fitting(&apps, 264.0, 44.0), 6, "just enough");
        // Not the sixth: and the fifth makes way for the button.
        assert_eq!(fitting(&apps, 263.0, 44.0), 4);
        assert_eq!(fitting(&apps, 132.0, 44.0), 2);
        assert_eq!(fitting(&apps, 60.0, 44.0), 0);
        assert_eq!(fitting(&apps, -20.0, 44.0), 0);
        assert_eq!(fitting(&[], 0.0, 44.0), 0);
        // The first that is too wide ends the row: the order stays.
        assert_eq!(fitting(&[44.0, 180.0, 44.0], 200.0, 44.0), 1);
    }

    #[test]
    fn the_app_last_used_has_the_row_s_last_place() {
        let apps = [44.0; 8];
        // Five places: the button's, the app's, and three before it.
        assert_eq!(with_used(&apps, 220.0, 44.0, 7), Some(3));
        assert_eq!(with_used(&apps, 220.0, 44.0, 4), Some(3));
        // One that has a place, or is the next anyway, stays in its order.
        assert_eq!(with_used(&apps, 220.0, 44.0, 3), None);
        assert_eq!(with_used(&apps, 220.0, 44.0, 0), None);
        // Room for all of them, for none, or for an app that is gone.
        assert_eq!(with_used(&apps, 352.0, 44.0, 7), None);
        assert_eq!(with_used(&apps, 80.0, 44.0, 7), None);
        assert_eq!(with_used(&apps, 220.0, 44.0, 8), None);
        // A wide one takes the room of several.
        let wide = [44.0, 44.0, 44.0, 44.0, 44.0, 120.0];
        assert_eq!(with_used(&wide, 264.0, 44.0, 5), Some(2));
    }

    #[test]
    fn the_list_has_an_app_s_windows_under_it_when_there_are_several() {
        let app = |id: &str, windows: &[(isize, &str)]| Listed {
            id: id.to_owned(),
            name: id.to_uppercase(),
            icon: None,
            windows: windows.iter().map(|w| (w.0, w.1.to_owned())).collect(),
        };
        let (items, opens) = listed(&[
            app("pinned", &[]),
            app("one", &[(7, "A title")]),
            app("two", &[(8, "Letter"), (9, "")]),
        ]);
        let names: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(names, ["PINNED", "ONE", "TWO"]);
        let opened = |id: u32| {
            let (id, windows) = &opens[id as usize];
            (id.as_str(), windows.as_slice())
        };
        assert_eq!(opened(items[0].id), ("pinned", &[][..]));
        assert_eq!(opened(items[1].id), ("one", &[7][..]));
        assert_eq!(items[1].what, What::Action);
        // Its own menu is asked for by its item too.
        assert_eq!(opened(items[2].id), ("two", &[8, 9][..]));
        let What::Sub(windows) = &items[2].what else {
            panic!("no list of its windows: {:?}", items[2].what);
        };
        let of: Vec<_> = windows
            .iter()
            .map(|w| (w.label.as_str(), opened(w.id)))
            .collect();
        assert_eq!(
            of,
            [("Letter", ("two", &[8][..])), ("TWO", ("two", &[9][..]))]
        );
    }

    /// Windows 11's buttons with their titles, measured in the VM at
    /// 100 %: "a.txt - Notepad" 123 DIP wide (its title 71), a long title
    /// 180 at most.
    #[test]
    fn a_named_app_is_as_wide_as_windows_titled_button() {
        let m = super::Metrics::of(&BarLook::default());
        assert_eq!(named_width(&m, 0.0), 44.0);
        assert_eq!(named_width(&m, 70.4), 123.0);
        assert_eq!(named_width(&m, 400.0), 180.0);
    }

    #[test]
    fn names_lose_windows_direction_marks() {
        assert_eq!(plain("\u{200e}\u{200e}معلومات النظام"), "معلومات النظام");
        assert_eq!(plain("\u{202a}Notepad\u{202c}"), "Notepad");
        assert_eq!(plain("Google Chrome"), "Google Chrome");
    }

    /// Edge's and Chrome's windows and pins are known by their profile, which
    /// is no file: Windows' shell took it for an address and gave its globe
    /// (0.2.0). The browser's own icon and name are shown.
    #[test]
    fn a_browser_s_profile_shows_its_browser_not_a_globe() {
        let _com = super::super::overview::icons::Com::new();
        let dir = std::env::temp_dir().join(format!("vanta-bar-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Any program with an icon of its own, under a browser's name.
        let windows = std::env::var("WINDIR").unwrap();
        let browser = dir.join("msedge.exe");
        std::fs::copy(format!(r"{windows}\System32\charmap.exe"), &browser).unwrap();
        let browser = browser.to_string_lossy().to_lowercase();
        let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        let id = format!(
            "vanta:browser-profile:{}/{}/{}/",
            hex(&browser),
            hex("MSEdge"),
            hex("Default")
        );
        for scaled in [false, true] {
            let none = HashMap::new();
            let (name, icon) = visual(&id, 32, false, scaled, &none, (None, None));
            assert_eq!(name, "Microsoft Edge");
            let own = if scaled {
                icons::load_icon_scaled(&browser, 32, false)
            } else {
                icons::load_icon(&browser, 32, false)
            };
            assert_eq!(icon.unwrap().bgra, own.unwrap().bgra);
        }
        // A look Apps gave the browser is its profile's too.
        let look = (format!(r"{windows}\System32\imageres.dll"), 2);
        let looks = HashMap::from([(browser.clone(), look.clone())]);
        let (_, icon) = visual(&id, 32, false, false, &looks, (None, None));
        let given = icons::load_icon_at(&look.0, look.1, 32).unwrap();
        assert_eq!(icon.unwrap().bgra, given.bgra);
        // Until it was read.
        assert_eq!(super::fallback_name(&id), "Microsoft Edge");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn open_app(id: &str, windows: &[isize]) -> App {
        App {
            id: id.to_owned(),
            windows: windows
                .iter()
                .map(|&hwnd| Window {
                    hwnd,
                    minimized: false,
                    elsewhere: false,
                    flashing: false,
                    progress: None,
                    overlay: None,
                })
                .collect(),
        }
    }

    /// A program pinned by the updater that opens it had a second button
    /// for its window (0.2.4), and so had one Windows knows by its identity.
    #[test]
    fn an_open_app_s_windows_go_into_the_pin_that_opens_it() {
        let folder = r"c:\users\x\appdata\local\discordcanary";
        let updater = format!(r"{folder}\update.exe");
        let program = format!(r"{folder}\app-1.0.812\discordcanary.exe");
        let other = r"c:\apps\start.exe".to_owned();
        let pin = |id: &str, app: Option<&str>, starts: Option<&str>| Pin {
            id: id.to_owned(),
            app: app.map(str::to_owned),
            starts: starts.map(str::to_owned),
        };
        let mut shared = Shared {
            order: Order::new([updater.clone(), "files".to_owned(), other.clone()]),
            known: vec![
                pin(&updater, None, Some("discordcanary.exe")),
                pin("files", None, None),
                pin(&other, Some("Vendor.App"), None),
            ],
            ..Shared::default()
        };
        let named = |app: &str| Named {
            app: Some(app.to_owned()),
            settled: true,
        };
        shared.named.insert(3, named("Vendor.App"));
        shared.named.insert(4, named("Vendor.Third"));
        let open = Model {
            apps: vec![
                open_app(&program, &[1, 2]),
                open_app(r"d:\vendor\app.exe", &[3]),
                open_app(r"d:\vendor\third.exe", &[4]),
            ],
            front: 2,
        };
        assert!(shared.take(&open));
        let row = |s: &Shared| -> Vec<(String, bool, Vec<isize>)> {
            let windows = |id: &str| {
                let app = s.model.apps.iter().find(|a| a.id == id);
                app.map_or(Vec::new(), |a| a.windows.iter().map(|w| w.hwnd).collect())
            };
            let entries = s.order.entries().iter();
            entries
                .map(|e| (e.id.clone(), e.pinned, windows(&e.id)))
                .collect()
        };
        let third = (r"d:\vendor\third.exe".to_owned(), false, vec![4]);
        assert_eq!(
            row(&shared),
            [
                (updater.clone(), true, vec![1, 2]),
                ("files".to_owned(), true, vec![]),
                (other.clone(), true, vec![3]),
                third.clone(),
            ]
        );
        // Told again, nothing changes; unpinned while it runs, it stays.
        assert!(!shared.take(&open));
        assert!(shared.order.unpin(&updater, true));
        assert!(!shared.take(&open));
        assert_eq!(row(&shared)[0], (updater.clone(), false, vec![1, 2]));
        // Its program pinned by itself keeps its windows.
        shared.order.pin(&program, None);
        shared.take(&open);
        assert_eq!(row(&shared).last().unwrap().2, [1, 2]);
    }

    /// Edge pinned by dropping its Start shortcut opened its window in a
    /// button of its own beside the pin: the shortcut names no profile, the
    /// window its default one.
    #[test]
    fn a_browser_s_windows_go_into_its_own_pin() {
        let edge = r"c:\program files (x86)\microsoft\edge\application\msedge.exe".to_owned();
        let hex = |s: &str| s.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        let profile = |directory: &str| {
            format!(
                "vanta:browser-profile:{}/{}/{}/",
                hex(&edge),
                hex("MSEdge"),
                hex(directory)
            )
        };
        let (default, work) = (profile("Default"), profile("Profile 1"));
        let open = Model {
            apps: vec![
                open_app(&default, &[1, 2]),
                open_app("files", &[3]),
                open_app(&work, &[4]),
                // Its profile not read yet.
                open_app(&edge, &[5]),
            ],
            front: 2,
        };
        let shown = |pins: &[&String]| {
            let order = Order::new(pins.iter().map(|p| (*p).clone()));
            let model = gathered(&open, &order, |_| None);
            assert_eq!(model.front, 2);
            let row = |a: &App| (a.id.clone(), a.windows.iter().map(|w| w.hwnd).collect());
            model
                .apps
                .iter()
                .map(row)
                .collect::<Vec<(String, Vec<isize>)>>()
        };
        let files = ("files".to_owned(), vec![3]);
        // The browser's own pin takes them; another profile stands by itself.
        assert_eq!(
            shown(&[&edge]),
            [
                (edge.clone(), vec![1, 2, 5]),
                files.clone(),
                (work.clone(), vec![4])
            ]
        );
        // The profile's own pin keeps its windows, with the browser's too.
        for pins in [vec![], vec![&default], vec![&edge, &default]] {
            assert_eq!(
                shown(&pins),
                [
                    (default.clone(), vec![1, 2]),
                    files.clone(),
                    (work.clone(), vec![4]),
                    (edge.clone(), vec![5])
                ]
            );
        }
        // Dropped again, the browser's shortcut is the pin it has already.
        let order = Order::new([default.clone(), work.clone()]);
        assert_eq!(pinned_as(&order, edge.clone()), default);
        assert_eq!(pinned_as(&order, "files".into()), "files");
        let order = Order::new([work.clone()]);
        assert_eq!(pinned_as(&order, edge.clone()), edge);
        let order = Order::new([edge.clone(), default.clone()]);
        assert_eq!(pinned_as(&order, edge.clone()), edge);
    }

    #[test]
    fn a_program_is_named_by_its_file() {
        assert_eq!(stem(r"c:\windows\system32\charmap.exe"), "charmap");
        assert_eq!(stem(r"C:\Users\x\Desktop\Notes.lnk"), "Notes");
    }
}
