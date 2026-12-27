//! The bar's system area (`04` S1.6), as Windows 11's taskbar has it
//! (`_dev/research/S1.6-system-area.md`):
//!
//! - before the apps, from the start side: Start, Search and Task View, the
//!   last two only while Windows' taskbar settings show them and the bar's
//!   own switches (Aesthetics → Taskbar) let them; Widgets likewise, at the
//!   start edge, or before the notification area when the apps are aligned
//!   to the start;
//! - at the end, on the main screen's bar only: the hidden icons' arrow,
//!   the icons Windows promotes to the taskbar, the input indicator, the
//!   network, volume and battery, the notification bell with how many
//!   notifications there are, and the show-desktop sliver.
//!
//! Each opens what the taskbar's own button opens ([`vanta_shell::flyouts`]):
//! Start, Search, Task View, Widgets, the quick settings (network, volume,
//! battery), the notification center, the desktop; the arrow and the input
//! indicator press the hidden taskbar's own buttons
//! ([`vanta_shell::tray`]), whose flyouts are then kept over the bar's.
//! An app's icon is clicked or right-clicked as on the taskbar. The
//! tooltips of the notification area's buttons are Windows' own, each line
//! in its own direction, but the arrow's (Windows' name for it says it
//! twice).
//!
//! Everything is read when Windows says it changed: the notification area
//! by UI Automation, the network and the volume by their events, the
//! battery by `WM_POWERBROADCAST`, the taskbar's settings by registry
//! notifications, the input language by the shell, the notifications'
//! count by the notification database's version. No polling.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use vanta_shell::flyouts::{self, Panel};
use vanta_shell::status::{self, AudioWatch, Battery, Network, NetworkWatch, Volume};
use vanta_shell::tasks::Model;
use vanta_shell::tray::{self, Part};
use vanta_shell::watch::RegistryWatch;
use vanta_shell::{launcher, notifications};
use vanta_ui::icon::{draw, Icon};
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Axis, Justify, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::motion::MOVE;
use vanta_ui::tokens::{icon::BOX, radius, windows as windows_marks, Color, TEXT_PRIMARY};
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::tip::Tips;
use vanta_ui::widgets::{
    centred, Access, Base, Context, Drawing, Look, Plate, Role, Widget, CLEAR,
};
use vanta_ui::{WeakWindow, Window};
use windows::core::Result;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_BUFFER_PRECISION_8BPC_UNORM,
    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB, D2D1_EXTEND_MODE_CLAMP,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, WM_APP};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::bar_layout::{self as layout, Element, Run};
use crate::i18n::{tr, trn};

// Windows 11's taskbar, DIPs (`_dev/research/S1.6-system-area.md`).

/// Start, Search, Task View and Widgets: as wide as Windows 11's app
/// (the look's sizes are the apps', `04` S1.8).
const SLOT: f32 = 44.0;
/// The hidden icons' arrow, and an app's icon there.
const NARROW: f32 = 32.0;
/// The input indicator.
const LANGUAGE: f32 = 44.0;
/// The network's and the volume's glyphs, and the battery's.
const STATUS: f32 = 24.0;
const BATTERY: f32 = 28.0;
/// Between the glyphs of the network, volume and battery.
const GLYPH_GAP: f32 = layout::STATUS_GAP;
/// The bell, as wide as the arrow.
const BELL: f32 = 32.0;
/// The show-desktop sliver.
const DESKTOP: f32 = 12.0;
/// An app's icon in the notification area (a small icon).
const TRAY_ICON: f32 = 16.0;
/// The plate under the pointer: as high as Windows 11's app's, never
/// higher than the look's apps' plates ([`plate`]).
const PLATE: f32 = 40.0;

/// The plate under the pointer: [`PLATE`], or the apps' plate when the
/// look makes the bar too shallow for it.
fn plate() -> f32 {
    PLATE.min(super::bar_parts::Metrics::of(&super::bar_parts::current()).plate)
}
/// The bell's count: a disc this wide at its top end corner.
const BADGE: f32 = 14.0;
/// Windows 11's Start logo, as wide as it measures on its taskbar: 23 px at
/// 100 % (the VM), 29 at 125 % (this laptop).
const START_LOGO: f32 = 23.0;

/// What the main bar's window is told, from the watches.
const TRAY_CHANGED: u32 = WM_APP + 0x52;
const TRAY_IMAGES: u32 = WM_APP + 0x53;
const NETWORK_CHANGED: u32 = WM_APP + 0x54;
const AIRPLANE_CHANGED: u32 = WM_APP + 0x55;
const AUDIO_CHANGED: u32 = WM_APP + 0x56;
const TASKBAR_SETTINGS: u32 = WM_APP + 0x57;
const SEARCH_SETTINGS: u32 = WM_APP + 0x58;
const NOTIFICATIONS_CHANGED: u32 = WM_APP + 0x59;
const FLYOUT_CLOSED: u32 = WM_APP + 0x5A;
const WM_POWERBROADCAST: u32 = 0x0218;

/// A button of the system area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Start,
    Search,
    TaskView,
    Widgets,
    /// The hidden icons' arrow.
    Arrow,
    /// An app's icon Windows promotes to the taskbar.
    Icon(u64),
    Language,
    /// The network, volume and battery: one button.
    Status,
    /// VANTA's clock (`04` S2, [`super::clock`]).
    Clock,
    /// VANTA's weather (`04` S3, [`super::weather`]).
    Weather,
    Bell,
    Desktop,
}

/// What a row holds, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Entry {
    Button(Key, f32),
    Gap(f32),
}

/// What the system area shows.
#[derive(Clone, Default)]
struct Status {
    /// Windows' taskbar settings.
    windows: status::TaskbarButtons,
    /// The bar's own switches: Search, Task View, Widgets.
    mine: (bool, bool, bool),
    tray: tray::Snapshot,
    language: Option<String>,
    network: Option<Network>,
    volume: Option<Volume>,
    battery: Option<Battery>,
    percent: bool,
    notifications: Option<u32>,
    /// The clock's width on the bars, once it is measured.
    clock: Option<f32>,
    /// The weather's width on the main bar, once it is measured.
    weather: Option<f32>,
}

/// What the main bar watches while it is shown.
struct Watches {
    tray: Option<tray::Watch>,
    tray_images: Option<RegistryWatch>,
    /// Held only: it tells the window, and stops when dropped.
    _network: Option<NetworkWatch>,
    airplane: Option<RegistryWatch>,
    audio: Option<AudioWatch>,
    taskbar: Option<RegistryWatch>,
    search: Option<RegistryWatch>,
    notifications: Option<notifications::Watch>,
}

#[derive(Default)]
struct Shared {
    status: Status,
    watches: Option<Watches>,
    /// The main bar's window: keys are sent for it, flyouts tell it.
    bar: isize,
    rows: Vec<Weak<Inner>>,
    /// The clock's ticks, heard while the bars show.
    ticks: Option<u64>,
    /// The weather's changes, heard while the bars show.
    weather: Option<u64>,
}

thread_local! {
    static SHARED: RefCell<Shared> = RefCell::default();
}

/// Reads the bar's own switches and Windows' settings, before the rows are
/// made.
pub fn prepare() {
    let mine = switches();
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.status.mine = mine;
        s.status.windows = status::taskbar_buttons();
    });
}

/// The bar's switches for Search, Task View and Widgets, as saved.
fn switches() -> (bool, bool, bool) {
    vanta_core::paths::data_dir().map_or((true, true, true), |dir| {
        let s = vanta_core::settings::load_settings(&dir);
        (s.bar_search, s.bar_task_view, s.bar_widgets)
    })
}

/// The bar's switches changed (Aesthetics → Taskbar): the rows follow.
pub fn switched() {
    let mine = switches();
    SHARED.with(|s| s.borrow_mut().status.mine = mine);
    refresh();
}

/// Starts watching for the main screen's bar, `window`: what changes is
/// told to it.
pub fn start(window: &Window) {
    let Some(hwnd) = window.hwnd().map(|h| h.0 as isize) else {
        return;
    };
    let watches = Watches {
        tray: tray::Watch::new(hwnd, TRAY_CHANGED),
        tray_images: RegistryWatch::new(tray::registry_path(), true, hwnd, TRAY_IMAGES),
        _network: NetworkWatch::new(hwnd, NETWORK_CHANGED),
        airplane: status::watch_airplane_mode(hwnd, AIRPLANE_CHANGED),
        audio: AudioWatch::new(hwnd, AUDIO_CHANGED),
        taskbar: status::watch_taskbar_settings(hwnd, TASKBAR_SETTINGS),
        search: status::watch_search_settings(hwnd, SEARCH_SETTINGS),
        notifications: notifications::Watch::start(HWND(hwnd as *mut _), NOTIFICATIONS_CHANGED),
    };
    let old = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.bar = hwnd;
        s.watches.replace(watches)
    });
    // They end their waits: nothing is held then.
    drop(old);
    read_all();
    let ticks = super::clock::listen(clock_ticked);
    if let Some(old) = SHARED.with(|s| s.borrow_mut().ticks.replace(ticks)) {
        super::clock::forget(old);
    }
    let heard = super::weather::listen(weather_changed);
    if let Some(old) = SHARED.with(|s| s.borrow_mut().weather.replace(heard)) {
        super::weather::forget(old);
    }
    for message in [
        TRAY_CHANGED,
        TRAY_IMAGES,
        NETWORK_CHANGED,
        AIRPLANE_CHANGED,
        AUDIO_CHANGED,
        TASKBAR_SETTINGS,
        SEARCH_SETTINGS,
        NOTIFICATIONS_CHANGED,
        FLYOUT_CLOSED,
        WM_POWERBROADCAST,
    ] {
        window.on_message(message, move |_, _| told(message));
    }
    refresh();
}

/// A button of the system area as a bar shows it (tests).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// What it is: `Start`, `Search`, `TaskView`, `Widgets`, `Arrow`,
    /// `Icon(..)`, `Language`, `Status`, `Bell` or `Desktop`.
    pub what: String,
    /// Its name, as its tooltip and UI Automation give it.
    pub name: String,
    /// Where it is in its bar's window, DIPs.
    pub frame: vanta_ui::layout::Rect,
}

/// Whether what Windows' own taskbar shows in its notification area was
/// read (tests).
pub fn tray_known() -> bool {
    SHARED.with(|s| s.borrow().status.tray.part(Part::Clock).is_some())
}

/// The system area's buttons `window`'s bar shows, start to end (tests).
pub fn shown(window: &Window) -> Vec<Shown> {
    let Some(hwnd) = window.hwnd() else {
        return Vec::new();
    };
    let rows: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().rows.iter().filter_map(Weak::upgrade).collect());
    SHARED.with(|s| {
        let s = s.borrow();
        rows.iter()
            .filter(|row| row.window.upgrade().and_then(|w| w.hwnd()) == Some(hwnd))
            .flat_map(|row| {
                row.buttons
                    .borrow()
                    .iter()
                    .map(|b| Shown {
                        what: format!("{:?}", b.key),
                        name: words(b.key, &s.status),
                        frame: b.base.frame(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    })
}

/// The bars went: nothing is watched.
pub fn stop() {
    flyouts::release();
    let (gone, ticks, heard) = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        s.bar = 0;
        s.rows.clear();
        s.status.clock = None;
        s.status.weather = None;
        (s.watches.take(), s.ticks.take(), s.weather.take())
    });
    if let Some(ticks) = ticks {
        super::clock::forget(ticks);
    }
    if let Some(heard) = heard {
        super::weather::forget(heard);
    }
    drop(gone);
}

/// The clock's tick (`turned`: the flip cards' figures before it, when
/// they changed): its width measured again, the bars laid out again when
/// it changed, else the clocks drawn again and their cards turned.
fn clock_ticked(turned: Option<&[String]>) -> bool {
    let rows: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().rows.iter().filter_map(Weak::upgrade).collect());
    let Some(first) = rows.first() else {
        return SHARED.with(|s| s.borrow().ticks.is_some());
    };
    let depth = super::bar_parts::Metrics::of(&super::bar_parts::current()).depth;
    let width = super::clock::width(&first.cx, depth);
    let moved = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let moved = s.status.clock.is_some_and(|w| (w - width).abs() > 0.01);
        s.status.clock = Some(width);
        moved
    });
    if moved {
        refresh();
        return true;
    }
    for row in &rows {
        for b in row.buttons.borrow().iter().filter(|b| b.key == Key::Clock) {
            row.tips.add(b.base.node, &super::clock::tooltip());
            if let Some(p) = b.parts.borrow().as_ref() {
                if let Err(e) = p.drawing.repaint() {
                    crate::log::error("clock", &e);
                }
                if let Some(from) = turned {
                    let f = b.base.frame();
                    if let Err(e) =
                        super::clock::turn(&row.cx, &p.holder, f.h, row.outer_left(b), from)
                    {
                        crate::log::error("clock", &e);
                    }
                }
            }
        }
    }
    true
}

/// The weather or its settings changed: its width measured again, the
/// bars laid out again when it changed, else the weather drawn again.
fn weather_changed() -> bool {
    let rows: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().rows.iter().filter_map(Weak::upgrade).collect());
    let Some(row) = rows.iter().find(|r| r.main) else {
        return SHARED.with(|s| s.borrow().weather.is_some());
    };
    let depth = super::bar_parts::Metrics::of(&super::bar_parts::current()).depth;
    let width = super::weather::width(&row.cx, depth);
    let moved = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let moved = s.status.weather.is_some_and(|w| (w - width).abs() > 0.01);
        s.status.weather = Some(width);
        moved
    });
    if moved {
        refresh();
        return true;
    }
    for b in row
        .buttons
        .borrow()
        .iter()
        .filter(|b| b.key == Key::Weather)
    {
        row.tips.add(b.base.node, &super::weather::tooltip());
        if let Some(p) = b.parts.borrow().as_ref() {
            let shown = p.drawing.repaint().and_then(|()| {
                if let Some((picture, _)) = &p.picture {
                    picture.repaint()?;
                }
                p.holder.SetOpacity(opacity(b.key))
            });
            if let Err(e) = shown {
                crate::log::error("weather", &e);
            }
        }
    }
    true
}

/// A button's opacity: the weather's fades with an old reading.
fn opacity(key: Key) -> f32 {
    if key == Key::Weather && super::weather::faded() {
        super::weather::FADED
    } else {
        1.0
    }
}

/// The speakers' volume. Nothing is borrowed while Windows is asked: it lets
/// this thread's messages in meanwhile (another window in front, another
/// language), and what they tell is kept in the same place.
fn volume() -> Option<Volume> {
    let taken = SHARED.with(|s| s.borrow_mut().watches.as_mut()?.audio.take());
    let mut audio = taken?;
    let volume = audio.volume();
    let spare = SHARED.with(|s| match s.borrow_mut().watches.as_mut() {
        Some(w) if w.audio.is_none() => {
            w.audio = Some(audio);
            None
        }
        _ => Some(audio),
    });
    drop(spare);
    volume
}

/// Reads everything once.
fn read_all() {
    let volume = volume();
    let (tray, notifications) = SHARED.with(|s| {
        let s = s.borrow();
        match &s.watches {
            Some(w) => (
                w.tray.as_ref().map(tray::Watch::snapshot),
                w.notifications
                    .as_ref()
                    .and_then(notifications::Watch::count),
            ),
            None => (None, None),
        }
    });
    let read = Status {
        windows: status::taskbar_buttons(),
        mine: SHARED.with(|s| s.borrow().status.mine),
        tray: tray.unwrap_or_default(),
        language: status::input_language(),
        network: Some(status::network()),
        volume,
        battery: status::battery(),
        percent: status::battery_percentage_enabled(),
        notifications,
        clock: SHARED.with(|s| s.borrow().status.clock),
        weather: SHARED.with(|s| s.borrow().status.weather),
    };
    SHARED.with(|s| s.borrow_mut().status = read);
}

/// A watch told the main bar's window `message`.
fn told(message: u32) {
    // Asked first, with nothing borrowed (see `volume`).
    let network =
        matches!(message, NETWORK_CHANGED | AIRPLANE_CHANGED).then(|| Some(status::network()));
    let volume = (message == AUDIO_CHANGED).then(volume);
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        let Some(w) = s.watches.as_mut() else {
            return;
        };
        match message {
            TRAY_CHANGED => {
                if let Some(t) = &w.tray {
                    s.status.tray = t.snapshot();
                }
            }
            TRAY_IMAGES => {
                if let Some(r) = w.tray_images.as_mut() {
                    r.arm();
                }
                if let Some(t) = &w.tray {
                    t.refresh();
                }
            }
            NETWORK_CHANGED | AIRPLANE_CHANGED => {
                if message == AIRPLANE_CHANGED {
                    if let Some(r) = w.airplane.as_mut() {
                        r.arm();
                    }
                }
                s.status.network = network.flatten();
                // Its tooltip says what it is connected to.
                if let Some(t) = &w.tray {
                    t.refresh();
                }
            }
            AUDIO_CHANGED => {
                s.status.volume = volume.flatten();
                if let Some(t) = &w.tray {
                    t.refresh();
                }
            }
            TASKBAR_SETTINGS | SEARCH_SETTINGS => {
                let watch = if message == TASKBAR_SETTINGS {
                    w.taskbar.as_mut()
                } else {
                    w.search.as_mut()
                };
                if let Some(r) = watch {
                    r.arm();
                }
                s.status.windows = status::taskbar_buttons();
                s.status.percent = status::battery_percentage_enabled();
                // It may show itself on the other screens from now on.
                super::bar::look_again();
            }
            NOTIFICATIONS_CHANGED => {
                s.status.notifications = w
                    .notifications
                    .as_ref()
                    .and_then(notifications::Watch::count);
            }
            WM_POWERBROADCAST => {
                s.status.battery = status::battery();
                if let Some(t) = &w.tray {
                    t.refresh();
                }
            }
            _ => {}
        }
    });
    if message == FLYOUT_CLOSED {
        leave_taskbar(super::bar::tasks().as_ref());
        return;
    }
    refresh();
}

/// The keyboard's input language changed, or another app came in front
/// (each app has its own).
pub fn language_changed() {
    let language = status::input_language();
    let changed = SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let changed = s.status.language != language;
        s.status.language = language;
        changed
    });
    if changed {
        refresh();
    }
}

/// The apps changed: the input language may be another app's, and a
/// flyout of the hidden taskbar that closed may have left it in front.
pub fn front_changed(model: &Model) {
    language_changed();
    leave_taskbar(Some(model));
}

/// Gives the foreground back from the hidden taskbar (see
/// [`flyouts::leave_hidden_taskbar`]): to the app in front before it.
fn leave_taskbar(model: Option<&Model>) {
    let windows: Vec<isize> = model
        .map(|m| m.windows().map(|w| w.hwnd).collect())
        .unwrap_or_default();
    let ordered = launcher::front_to_back(&windows);
    if flyouts::leave_hidden_taskbar(&ordered) {
        super::bar::look_again();
    }
}

/// Every row shows what is known now.
fn refresh() {
    let rows: Vec<Rc<Inner>> =
        SHARED.with(|s| s.borrow().rows.iter().filter_map(Weak::upgrade).collect());
    for row in rows {
        if let Err(e) = row.refresh() {
            crate::log::error("bar", &e);
        }
    }
}

/// The buttons `element` shows now: on the main screen's bar (`main`) the
/// notification area's and Widgets too, as Windows 11's.
fn buttons_of(element: Element, status: &Status, main: bool) -> Vec<(Key, f32)> {
    let tray = &status.tray;
    match element {
        Element::Start => vec![(Key::Start, SLOT)],
        Element::Search if status.windows.search && status.mine.0 => vec![(Key::Search, SLOT)],
        Element::TaskView if status.windows.task_view && status.mine.1 => {
            vec![(Key::TaskView, SLOT)]
        }
        Element::Widgets if main && status.windows.widgets && status.mine.2 => {
            vec![(Key::Widgets, SLOT)]
        }
        // On the main screen's bar, as Windows 11's (in its Widgets button).
        Element::Weather if main => status
            .weather
            .map(|w| vec![(Key::Weather, w)])
            .unwrap_or_default(),
        // On every bar, as Windows 11's clock.
        Element::Clock => status
            .clock
            .map(|w| vec![(Key::Clock, w)])
            .unwrap_or_default(),
        _ if !main => Vec::new(),
        Element::Tray => {
            let mut out = Vec::new();
            if tray.part(Part::HiddenIcons).is_some() {
                out.push((Key::Arrow, NARROW));
            }
            out.extend(tray.icons().iter().map(|i| (Key::Icon(i.id), NARROW)));
            out
        }
        Element::Language if tray.part(Part::Language).is_some() => {
            vec![(Key::Language, LANGUAGE)]
        }
        Element::Status => vec![(Key::Status, status_width(status))],
        Element::Bell => vec![(Key::Bell, BELL)],
        Element::Desktop if tray.part(Part::Desktop).is_some() => vec![(Key::Desktop, DESKTOP)],
        _ => Vec::new(),
    }
}

/// What `run` holds now, with the gaps between its elements and the apps
/// beside it ([`layout::gap`]); on the main screen (`main`) the
/// notification area too.
fn plan(run: &Run, status: &Status, main: bool) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut last = run.apps_before.then_some(Element::Apps);
    for &e in &run.elements {
        let buttons = buttons_of(e, status, main);
        if buttons.is_empty() {
            continue;
        }
        match last {
            Some(l) => {
                let gap = layout::gap(l, e);
                if gap > 0.0 {
                    out.push(Entry::Gap(gap));
                }
            }
            // Windows' distance from the screen's edge.
            None if run.at_edge && e == Element::Widgets => out.push(Entry::Gap(layout::EDGE)),
            None => {}
        }
        out.extend(buttons.into_iter().map(|(k, w)| Entry::Button(k, w)));
        last = Some(e);
    }
    if let Some(l) = last.filter(|&l| run.apps_after && l != Element::Apps) {
        let gap = layout::gap(l, Element::Apps);
        if gap > 0.0 {
            out.push(Entry::Gap(gap));
        }
    }
    out
}

/// The glyphs of the network, volume and battery, and the gaps between.
fn status_glyphs(status: &Status) -> Vec<(Icon, f32)> {
    let mut glyphs = Vec::new();
    if let Some(n) = status.network {
        glyphs.push((network_icon(n), STATUS));
    }
    if let Some(v) = status.volume {
        glyphs.push((volume_icon(v), STATUS));
    }
    if let Some(b) = status.battery {
        glyphs.push((battery_icon(b), BATTERY));
    }
    glyphs
}

/// How wide the network, volume and battery's button is (the battery's
/// percentage after its glyph when Windows shows it: measured with it).
fn status_width(status: &Status) -> f32 {
    let glyphs = status_glyphs(status);
    let gaps = glyphs.len().saturating_sub(1) as f32 * GLYPH_GAP;
    let mut w = glyphs.iter().map(|g| g.1).sum::<f32>() + gaps;
    if status.percent && status.battery.is_some() {
        // The text is laid out when drawn; its room is kept here.
        w += PERCENT;
    }
    w.max(STATUS)
}

/// The room the battery's percentage takes ("100%" in `caption`).
const PERCENT: f32 = 30.0;

fn network_icon(n: Network) -> Icon {
    match n {
        Network::Offline => Icon::GlobeOff,
        Network::Airplane => Icon::Plane,
        Network::Ethernet => Icon::EthernetPort,
        Network::Wifi { bars, .. } => match bars {
            0 | 1 => Icon::WifiZero,
            2 => Icon::WifiLow,
            3 => Icon::WifiHigh,
            _ => Icon::Wifi,
        },
    }
}

fn volume_icon(v: Volume) -> Icon {
    if v.muted {
        return Icon::VolumeX;
    }
    match v.level {
        0 => Icon::Volume,
        1 => Icon::Volume1,
        _ => Icon::Volume2,
    }
}

fn battery_icon(b: Battery) -> Icon {
    if b.charging {
        return Icon::BatteryCharging;
    }
    match b.percent {
        0..=10 => Icon::Battery,
        11..=40 => Icon::BatteryLow,
        41..=80 => Icon::BatteryMedium,
        _ => Icon::BatteryFull,
    }
}

/// What a button's tooltip and its name for assistive technology say.
fn words(key: Key, status: &Status) -> String {
    let tray = &status.tray;
    let windows = |part| tray.part(part).map(str::to_owned).unwrap_or_default();
    match key {
        Key::Start => tr("Start menu").to_owned(),
        Key::Search => tr("Search").to_owned(),
        Key::TaskView => tr("Task view").to_owned(),
        Key::Widgets => tr("Windows' widgets").to_owned(),
        // Windows names its button twice over ("Show hidden icons Show hidden
        // icons"); its tooltip says it once.
        Key::Arrow => tr("Show hidden icons").to_owned(),
        Key::Language => windows(Part::Language),
        Key::Desktop => windows(Part::Desktop),
        Key::Icon(id) => tray
            .icons()
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.name.clone())
            .unwrap_or_default(),
        Key::Status => [Part::Network, Part::Volume, Part::Battery]
            .into_iter()
            .filter_map(|p| tray.part(p))
            .collect::<Vec<_>>()
            .join("\n"),
        Key::Bell => match status.notifications {
            Some(n) if n > 0 => trn("{} notifications", u64::from(n), &[&n]),
            _ => tr("Notifications").to_owned(),
        },
        Key::Clock => super::clock::tooltip(),
        Key::Weather => super::weather::tooltip(),
    }
}

/// `text` for `key`'s tooltip. Windows' own words (the notification area's
/// names) are in Windows' language, which may not be VANTA's: each line is
/// embedded in the direction of its first letter (U+202B or U+202A …
/// U+202C; DirectWrite draws no isolates), so Arabic reads right to left in
/// an English tooltip and English left to right in an Arabic one.
fn as_written(key: Key, text: &str) -> String {
    match key {
        Key::Language | Key::Desktop | Key::Icon(_) | Key::Status => text
            .lines()
            .map(|line| {
                let open = if right_to_left(line) {
                    '\u{202B}'
                } else {
                    '\u{202A}'
                };
                format!("{open}{line}\u{202C}")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => text.to_owned(),
    }
}

/// Whether the first letter of `line` is written right to left (Hebrew,
/// Arabic, Syriac, Thaana, N'Ko and their presentation forms).
fn right_to_left(line: &str) -> bool {
    line.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| {
            matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        })
}

/// A row of the system area on one screen's bar. Cloning gives another
/// handle to the same.
#[derive(Clone)]
pub struct Row(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    /// Its elements, and what is beside it.
    run: Run,
    /// On the main screen's bar.
    main: bool,
    window: WeakWindow,
    tips: Tips,
    entries: RefCell<Vec<Entry>>,
    buttons: RefCell<Vec<Rc<Button>>>,
    /// The gaps' nodes.
    gaps: RefCell<Vec<NodeId>>,
    shown: Cell<bool>,
    me: Weak<Inner>,
}

struct Button {
    key: Key,
    width: Cell<f32>,
    base: Base,
    parts: RefCell<Option<Parts>>,
}

struct Parts {
    hover: Plate,
    drawing: Drawing,
    /// What the drawing is in: the clock's turning cards go there too.
    holder: ContainerVisual,
    /// The weather's glass plate, the clock's and its theme: kept while
    /// they show.
    _glass: Option<vanta_ui::glass::Plate>,
    _clock: Option<super::clock::Glass>,
    /// The weather's picture, apart so that it rises on hover, and its
    /// top.
    picture: Option<(Drawing, f32)>,
}

impl Row {
    /// The row of `run`'s elements on the bar in `window`, on the main
    /// screen (`main`) or another.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        window: &Window,
        tips: Tips,
        run: Run,
        main: bool,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Stack(Stack {
                axis: Axis::Horizontal,
                gap: 0.0,
                justify: Justify::Start,
                align: Align::Stretch,
                wrap: false,
                line_gap: 0.0,
            }),
            Props::aligned(Align::Start, Align::Stretch),
        );
        // The clock measured once for every bar, and its ticks started.
        if run.elements.contains(&Element::Clock) {
            if SHARED.with(|s| s.borrow().status.clock.is_none()) {
                let depth = super::bar_parts::Metrics::of(&super::bar_parts::current()).depth;
                let width = super::clock::width(cx, depth);
                SHARED.with(|s| s.borrow_mut().status.clock = Some(width));
            }
            super::clock::start(&cx.ui);
        }
        // The weather measured on the main screen's bar, and its refresh
        // started.
        if main && run.elements.contains(&Element::Weather) {
            if SHARED.with(|s| s.borrow().status.weather.is_none()) {
                let depth = super::bar_parts::Metrics::of(&super::bar_parts::current()).depth;
                let width = super::weather::width(cx, depth);
                SHARED.with(|s| s.borrow_mut().status.weather = Some(width));
            }
            super::weather::start(&cx.ui);
        }
        let wanted = SHARED.with(|s| plan(&run, &s.borrow().status, main));
        let inner = Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            node,
            run,
            main,
            window: window.downgrade(),
            tips,
            entries: RefCell::default(),
            buttons: RefCell::default(),
            gaps: RefCell::default(),
            shown: Cell::new(false),
            me: Weak::clone(me),
        });
        inner.arrange(tree, None, &wanted)?;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            s.rows.retain(|r| r.strong_count() > 0);
            s.rows.push(Rc::downgrade(&inner));
        });
        Ok(Self(inner))
    }
}

impl Row {
    /// Where each of its elements shows now, DIPs in its window: its
    /// buttons' frames joined, in order.
    pub fn frames(&self) -> Vec<(Element, vanta_ui::layout::Rect)> {
        let mut out: Vec<(Element, vanta_ui::layout::Rect)> = Vec::new();
        for b in self.0.buttons.borrow().iter() {
            let (e, f) = (element_of(b.key), b.base.frame());
            match out.last_mut() {
                Some((last, r)) if *last == e => {
                    let right = (r.x + r.w).max(f.x + f.w);
                    r.x = r.x.min(f.x);
                    r.w = right - r.x;
                }
                _ => out.push((e, f)),
            }
        }
        out
    }

    /// The visuals of its buttons of `element` (moved in the edit mode).
    pub fn visuals_of(&self, element: Element) -> Vec<windows::UI::Composition::ContainerVisual> {
        self.0
            .buttons
            .borrow()
            .iter()
            .filter(|b| element_of(b.key) == element)
            .map(|b| b.base.root.clone())
            .collect()
    }

    /// Its buttons at `opacity`, those of `element` (carried in the edit
    /// mode), the others whole.
    pub fn dim(&self, element: Option<Element>, opacity: f32) -> Result<()> {
        for b in self.0.buttons.borrow().iter() {
            let carried = Some(element_of(b.key)) == element;
            b.base
                .root
                .SetOpacity(if carried { opacity } else { 1.0 })?;
        }
        Ok(())
    }
}

/// The element a button is of.
fn element_of(key: Key) -> Element {
    match key {
        Key::Start => Element::Start,
        Key::Search => Element::Search,
        Key::TaskView => Element::TaskView,
        Key::Widgets => Element::Widgets,
        Key::Arrow | Key::Icon(_) => Element::Tray,
        Key::Language => Element::Language,
        Key::Status => Element::Status,
        Key::Clock => Element::Clock,
        Key::Weather => Element::Weather,
        Key::Bell => Element::Bell,
        Key::Desktop => Element::Desktop,
    }
}

impl Inner {
    /// Shows what is known now: the buttons made or taken away as the
    /// plan says, each drawn again.
    fn refresh(&self) -> Result<()> {
        let wanted = SHARED.with(|s| plan(&self.run, &s.borrow().status, self.main));
        if *self.entries.borrow() != wanted {
            let me = Weak::clone(&self.me);
            self.cx.change_scene(move |tree, scene| match me.upgrade() {
                Some(me) => me.arrange(tree, Some(scene), &wanted),
                None => Ok(()),
            });
            return Ok(());
        }
        self.repaint()
    }

    /// Every button drawn again and its words given again.
    fn repaint(&self) -> Result<()> {
        let status = SHARED.with(|s| s.borrow().status.clone());
        for b in self.buttons.borrow().iter() {
            self.tips
                .add(b.base.node, &as_written(b.key, &words(b.key, &status)));
            if let Some(p) = b.parts.borrow().as_ref() {
                p.drawing.repaint()?;
            }
        }
        Ok(())
    }

    /// The row made as `wanted` says.
    fn arrange(&self, tree: &mut Tree, scene: Option<&mut Scene>, wanted: &[Entry]) -> Result<()> {
        let old = std::mem::take(&mut *self.buttons.borrow_mut());
        let mut next = Vec::new();
        let mut made = Vec::new();
        for gap in self.gaps.borrow_mut().drain(..) {
            tree.remove(gap);
        }
        for b in &old {
            tree.detach(b.base.node);
        }
        let mut scene = scene;
        for entry in wanted {
            match *entry {
                Entry::Gap(w) => {
                    let gap =
                        tree.add(Kind::Leaf(Leaf::Fixed(Size::new(w, 0.0))), Props::default());
                    tree.append(self.node, gap);
                    self.gaps.borrow_mut().push(gap);
                }
                Entry::Button(key, width) => {
                    let b = match old.iter().find(|b| b.key == key) {
                        Some(b) => Rc::clone(b),
                        None => {
                            let b = self.make(tree, key, width)?;
                            made.push(Rc::clone(&b));
                            b
                        }
                    };
                    if b.width.replace(width) != width {
                        tree.set_props(b.base.node, button_props(width));
                    }
                    tree.append(self.node, b.base.node);
                    next.push(b);
                }
            }
        }
        for b in &old {
            if !next.iter().any(|n| n.base.node == b.base.node) {
                if let Some(scene) = scene.as_deref_mut() {
                    scene.hide(tree, b.base.node)?;
                }
                let _ = self.tips.remove(b.base.node);
                tree.remove(b.base.node);
            }
        }
        *self.buttons.borrow_mut() = next;
        *self.entries.borrow_mut() = wanted.to_vec();
        if self.shown.get() {
            if let Some(scene) = scene {
                for b in &made {
                    self.show_button(tree, scene, b)?;
                }
            }
        }
        self.repaint()
    }

    fn make(&self, tree: &mut Tree, key: Key, width: f32) -> Result<Rc<Button>> {
        let node = tree.add(Kind::Overlay, button_props(width));
        Ok(Rc::new(Button {
            key,
            width: Cell::new(width),
            base: Base::new(&self.cx, node, radius::SM)?,
            parts: RefCell::default(),
        }))
    }

    fn show_button(&self, tree: &Tree, scene: &mut Scene, b: &Rc<Button>) -> Result<()> {
        let cx = &self.cx;
        let r = b.base.show(tree, scene)?;
        let root = &b.base.root;
        let plates = cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtBottom(&plates)?;
        let hover = Plate::new(cx, &plates, Look::new(radius::SM, CLEAR, None))?;
        let holder: ContainerVisual = cx.ui.compositor().CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&holder)?;
        let weak = Rc::downgrade(b);
        let paint_cx = Rc::clone(cx);
        let me = Weak::clone(&self.me);
        let drawing = Drawing::new(
            cx,
            &holder,
            (r.w, r.h),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(b) if b.key == Key::Clock => {
                    let outer_left = me.upgrade().is_some_and(|row| row.outer_left(&b));
                    super::clock::paint(&paint_cx, dc, size.Height, outer_left)
                }
                Some(b) if b.key == Key::Weather => {
                    super::weather::paint(&paint_cx, dc, size.Height)
                }
                Some(b) => paint(&paint_cx, dc, b.key, size.Width, size.Height),
                None => Ok(()),
            }),
        )?;
        let clock = if b.key == Key::Clock {
            let outer_left = self.outer_left(b);
            super::clock::glass(
                cx,
                &holder,
                r.h,
                outer_left,
                vanta_ui::glass::Backdrop::Host,
                drawing.visual(),
            )?
        } else {
            None
        };
        let glass = if b.key == Key::Weather {
            super::weather::glass(cx, &holder, r.h, vanta_ui::glass::Backdrop::Host)?
        } else {
            None
        };
        let picture = match super::weather::picture_at(cx, r.h) {
            Some((x, y, size)) if b.key == Key::Weather => {
                let picture_cx = Rc::clone(cx);
                let d = Drawing::new(
                    cx,
                    &holder,
                    (size, size),
                    Box::new(move |dc, s| super::weather::paint_picture(&picture_cx, dc, s.Width)),
                )?;
                d.visual().SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
                Some((d, y))
            }
            _ => None,
        };
        holder.SetOpacity(opacity(b.key))?;
        *b.parts.borrow_mut() = Some(Parts {
            hover,
            drawing,
            holder,
            _glass: glass,
            _clock: clock,
            picture,
        });
        Self::arrange_button(b, r.w, r.h)?;
        Ok(())
    }

    /// The plate under the pointer: the button's width, [`plate`] high, in
    /// its middle.
    fn arrange_button(b: &Button, w: f32, h: f32) -> Result<()> {
        if let Some(p) = b.parts.borrow().as_ref() {
            let v = p.hover.visual();
            let plate = plate();
            v.SetSize(Vector2 { X: w, Y: plate })?;
            v.SetOffset(Vector3 {
                X: 0.0,
                Y: ((h - plate) / 2.0).max(0.0),
                Z: 0.0,
            })?;
        }
        Ok(())
    }

    /// Whether `b` is nearer the bar's left end than its right: the
    /// clock's screen edge is then on the left.
    fn outer_left(&self, b: &Button) -> bool {
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        let f = b.base.frame();
        f.x + f.w / 2.0 < window.size().0 / 2.0
    }

    /// The bar's window on the screen, in physical pixels.
    fn bar_on_screen(&self) -> Option<RECT> {
        let window = self.window.upgrade()?;
        let hwnd = window.hwnd()?;
        let mut rect = RECT::default();
        // SAFETY: `rect` is ours; a gone window fails the call.
        unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
        Some(rect)
    }

    /// Where the flyout of the hidden taskbar's button `part` is kept for
    /// `b`: the hidden icons' over `b`, the input indicator's on the bar;
    /// under it, the bar at the screen's top (`04` S1.7).
    fn keep(&self, b: &Button, part: Part, from: Option<(i32, i32)>) -> Option<flyouts::Keep> {
        let bar = self.bar_on_screen()?;
        let top = super::bar::at_top();
        if part == Part::Language {
            return Some(if top {
                flyouts::Keep::Below { bottom: bar.bottom }
            } else {
                flyouts::Keep::Above { top: bar.top }
            });
        }
        let f = b.base.frame();
        let to = bar.left + ((f.x + f.w / 2.0) * self.cx.scale).round() as i32;
        Some(flyouts::Keep::Over {
            from: from?,
            to,
            under: top.then_some(bar.bottom),
        })
    }

    /// `b` was clicked (`context`: with the right button).
    fn act(&self, b: &Button, context: bool) {
        let bar = SHARED.with(|s| s.borrow().bar);
        let own = self
            .window
            .upgrade()
            .and_then(|w| w.hwnd())
            .map_or(bar, |h| h.0 as isize);
        match b.key {
            Key::Start if !context => flyouts::open(Panel::Start, own),
            Key::Search if !context => flyouts::open(Panel::Search, own),
            Key::TaskView if !context => flyouts::open(Panel::TaskView, own),
            Key::Widgets if !context => flyouts::open(Panel::Widgets, own),
            Key::Status if !context => flyouts::open(Panel::QuickSettings, own),
            Key::Bell if !context => flyouts::open(Panel::Notifications, own),
            // Windows' clock opens the notification center with the
            // calendar (Win+N); VANTA's opens its own options on the right.
            Key::Clock if !context => flyouts::open(Panel::Notifications, own),
            Key::Clock => super::clock::edit(),
            // Its popover; with no place yet, its options.
            Key::Weather if !context && super::weather::settings().place.is_some() => {
                if let Some(window) = self.window.upgrade() {
                    super::weather_pop::toggle(&window, b.base.frame());
                }
            }
            Key::Weather => super::weather::edit(),
            Key::Desktop if !context => flyouts::open(Panel::Desktop, own),
            Key::Arrow | Key::Language if !context => {
                let part = if b.key == Key::Arrow {
                    Part::HiddenIcons
                } else {
                    Part::Language
                };
                SHARED.with(|s| {
                    let s = s.borrow();
                    let Some(watch) = s.watches.as_ref().and_then(|w| w.tray.as_ref()) else {
                        return;
                    };
                    if let Some(keep) = self.keep(b, part, s.status.tray.place(part)) {
                        flyouts::hold(keep, s.bar, FLYOUT_CLOSED);
                    }
                    watch.press(part);
                });
            }
            Key::Icon(id) => SHARED.with(|s| {
                if let Some(watch) = s.borrow().watches.as_ref().and_then(|w| w.tray.as_ref()) {
                    watch.invoke(id, context);
                }
            }),
            _ => {}
        }
    }
}

fn button_props(width: f32) -> Props {
    Props {
        min: Size::new(width, 0.0),
        max: Size::new(width, f32::INFINITY),
        ..Props::default()
    }
}

/// Draws button `key`'s face in a box `w` by `h` DIPs.
fn paint(cx: &Context, dc: &ID2D1DeviceContext, key: Key, w: f32, h: f32) -> Result<()> {
    let colour = cx.colour(TEXT_PRIMARY);
    let glyph = |icon: Icon, x: f32, size: f32| {
        draw(dc, icon, (x, (h - size) / 2.0), size, colour, cx.direction)
    };
    let middle = |icon: Icon| glyph(icon, (w - BOX) / 2.0, BOX);
    SHARED.with(|s| -> Result<()> {
        let s = s.borrow();
        let status = &s.status;
        match key {
            Key::Start => windows_logo(dc, w, h, cx.scale),
            Key::Search => middle(Icon::Search),
            Key::TaskView => middle(Icon::SquareStack),
            Key::Widgets => middle(Icon::LayoutDashboard),
            Key::Arrow => middle(Icon::ChevronUp),
            Key::Bell => {
                middle(Icon::Bell)?;
                match status.notifications {
                    Some(n) if n > 0 => badge(cx, dc, &notifications::text(n), w, h),
                    _ => Ok(()),
                }
            }
            // Drawn by the clock itself (`show_button`).
            Key::Desktop | Key::Clock | Key::Weather => Ok(()),
            Key::Language => match &status.language {
                Some(label) => centred(cx, dc, label, Style::CAPTION, colour, (w / 2.0, h / 2.0)),
                None => Ok(()),
            },
            Key::Icon(id) => match status.tray.icons().iter().find(|i| i.id == id) {
                Some(icon) => {
                    let pixels = Pixels {
                        width: icon.image.width,
                        height: icon.image.height,
                        bgra: icon.image.bgra.clone(),
                    };
                    let x = (w - TRAY_ICON) / 2.0;
                    let y = (h - TRAY_ICON) / 2.0;
                    draw_pixels(dc, &pixels, (x, y, TRAY_ICON, TRAY_ICON))
                }
                None => Ok(()),
            },
            Key::Status => {
                // From the start side: the network, the volume, the
                // battery and its percentage.
                let mut x = 0.0;
                let rtl = cx.rtl();
                for (icon, slot) in status_glyphs(status) {
                    let at = if rtl { w - x - slot } else { x };
                    glyph(icon, at + (slot - BOX) / 2.0, BOX)?;
                    x += slot + GLYPH_GAP;
                }
                if let (true, Some(b)) = (status.percent, status.battery) {
                    let text = format!("{}%", b.percent);
                    let room = PERCENT;
                    let at = if rtl { room / 2.0 } else { w - room / 2.0 };
                    centred(cx, dc, &text, Style::CAPTION, colour, (at, h / 2.0))?;
                }
                Ok(())
            }
        }
    })
}

/// The logo's size, gap and pane, and its top left, in DIPs: centred in
/// `w` × `h`, every edge on a whole pixel at `scale`.
fn logo_panes(w: f32, h: f32, scale: f32) -> (f32, f32, f32, f32, f32) {
    let size = (START_LOGO * scale).round();
    let gap = (size * 0.046).round().max(1.0);
    let pane = ((size - gap) / 2.0).floor();
    let size = 2.0 * pane + gap;
    let x0 = ((w * scale - size) / 2.0).round();
    let y0 = ((h * scale - size) / 2.0).round();
    (
        size / scale,
        gap / scale,
        pane / scale,
        x0 / scale,
        y0 / scale,
    )
}

/// Windows' logo: four panes split by a thin gap, Muelle's proportions,
/// in Muelle's Start blue from top to bottom; [`START_LOGO`] wide, its
/// panes on whole pixels at `scale`.
fn windows_logo(dc: &ID2D1DeviceContext, w: f32, h: f32, scale: f32) -> Result<()> {
    let (size, gap, pane, x0, y0) = logo_panes(w, h, scale);
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: vanta_ui::surface::d2d(windows_marks::START_TOP),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: vanta_ui::surface::d2d(windows_marks::START_BOTTOM),
        },
    ];
    // SAFETY: Direct2D calls on a context between BeginDraw and EndDraw;
    // the brushes live through the calls that use them.
    unsafe {
        let collection = dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        let gradient = dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: y0 },
                endPoint: Vector2 {
                    X: 0.0,
                    Y: y0 + size,
                },
            },
            None,
            &collection,
        )?;
        for row in 0..2 {
            for column in 0..2 {
                let left = x0 + column as f32 * (pane + gap);
                let top = y0 + row as f32 * (pane + gap);
                dc.FillRectangle(
                    &D2D_RECT_F {
                        left,
                        top,
                        right: left + pane,
                        bottom: top + pane,
                    },
                    &gradient,
                );
            }
        }
    }
    Ok(())
}

/// The bell's count: `text` on an accent disc at its glyph's top end
/// corner.
fn badge(cx: &Context, dc: &ID2D1DeviceContext, text: &str, w: f32, h: f32) -> Result<()> {
    let glyph_end = if cx.rtl() {
        (w - BOX) / 2.0
    } else {
        (w + BOX) / 2.0
    };
    let width = (cx.measure(text, Style::MICRO) + 6.0).max(BADGE);
    let centre = (glyph_end, (h - BOX) / 2.0 + 2.0);
    let accent: Color = cx.accent;
    // SAFETY: Direct2D calls on a context between BeginDraw and EndDraw;
    // the brush lives through the call that uses it.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&vanta_ui::surface::d2d(accent), None)?;
        dc.FillRoundedRectangle(
            &windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: centre.0 - width / 2.0,
                    top: centre.1 - BADGE / 2.0,
                    right: centre.0 + width / 2.0,
                    bottom: centre.1 + BADGE / 2.0,
                },
                radiusX: BADGE / 2.0,
                radiusY: BADGE / 2.0,
            },
            &brush,
        );
    }
    let on = vanta_ui::tokens::text_on(accent);
    centred(cx, dc, text, Style::MICRO, on, centre)
}

impl Widget for Row {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let visual = me.cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, me.node, &visual)?;
        // It slides to a new place as the apps beside it come and go
        // (Windows 11's taskbar centres its icons so).
        scene.animate(me.node, me.cx.motion(), Some(MOVE))?;
        me.shown.set(true);
        let buttons = me.buttons.borrow().clone();
        for b in &buttons {
            me.show_button(tree, scene, b)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        for b in me.buttons.borrow().iter() {
            let r = b.base.place(tree)?;
            if let Some(p) = b.parts.borrow().as_ref() {
                p.drawing.resize(&me.cx, (r.w, r.h))?;
            }
            Inner::arrange_button(b, r.w, r.h)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut std::collections::HashMap<NodeId, Interactive>) {
        // In the edit mode the bar's editor takes the pointer.
        if super::bar::editing() {
            return;
        }
        for b in self.0.buttons.borrow().iter() {
            map.insert(
                b.base.node,
                Interactive {
                    // Windows' own: reached with Win+T and Win+B, which stay
                    // Windows'.
                    focusable: false,
                    ..b.base.interactive()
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
        let Some(b) = b else {
            return Ok(false);
        };
        let hover = |on: bool| -> Result<()> {
            if let Some(p) = b.parts.borrow().as_ref() {
                p.hover.hover(on, true)?;
                if let (true, Some((picture, top))) = (on, &p.picture) {
                    super::weather::lift(&self.0.cx, picture.visual(), *top)?;
                }
            }
            Ok(())
        };
        if b.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(..) => {
                self.0.act(&b, false);
                Ok(true)
            }
            Event::ContextMenu(..) => {
                self.0.act(&b, true);
                Ok(true)
            }
            Event::Down(..) => Ok(true),
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let status = SHARED.with(|s| s.borrow().status.clone());
        for b in self.0.buttons.borrow().iter() {
            // Every line of its tooltip, on one: the group's name has the
            // network, the volume and the battery.
            let name = words(b.key, &status)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            out.push(Access::new(b.base.node, Role::Button, name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::bar_layout::{Zone, Zones};

    fn status() -> Status {
        Status {
            windows: status::TaskbarButtons {
                search: true,
                task_view: true,
                widgets: true,
            },
            mine: (true, true, true),
            ..Status::default()
        }
    }

    #[test]
    fn windows_own_words_run_in_their_own_direction_line_by_line() {
        let text = "الشبكة Home\r\nVolume Speakers: 64%";
        assert_eq!(
            as_written(Key::Status, text),
            "\u{202B}الشبكة Home\u{202C}\n\u{202A}Volume Speakers: 64%\u{202C}"
        );
        // Its first letter decides, not a number or a mark before it.
        assert!(right_to_left("\u{200F}99% متبقية"));
        assert!(!right_to_left("64% Speakers"));
        // VANTA's own words are in its language: left as they are.
        assert_eq!(as_written(Key::Bell, "3 notifications"), "3 notifications");
    }

    /// As Windows draws it: 23 px at 100 % (11 + 1 + 11), 29 at 125 %.
    #[test]
    fn the_start_logo_is_windows_size_on_whole_pixels() {
        for (scale, px, pane) in [(1.0, 23.0, 11.0), (1.25, 29.0, 14.0)] {
            let (size, gap, p, _, _) = logo_panes(44.0, 48.0, scale);
            assert_eq!(size * scale, px, "{scale}");
            assert_eq!(p * scale, pane, "{scale}");
            assert_eq!(gap * scale, 1.0, "{scale}");
        }
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let (_, gap, p, x0, y0) = logo_panes(44.0, 48.0, scale);
            for edge in [x0, y0, x0 + p + gap, y0 + p + gap] {
                let on = edge * scale;
                assert!((on - on.round()).abs() < 1e-3, "{scale}: {on}");
            }
        }
    }

    fn keys(entries: &[Entry]) -> Vec<Key> {
        entries
            .iter()
            .filter_map(|e| match e {
                Entry::Button(k, _) => Some(*k),
                Entry::Gap(_) => None,
            })
            .collect()
    }

    /// The runs of `zone` in `Windows`' layout, Windows' apps aligned to
    /// the start (`start`) or centred.
    fn runs(start: bool, zone: Zone) -> Vec<Run> {
        let zones = Zones::windows(start);
        layout::parts(zones.zone(zone), zone == Zone::Leading)
            .into_iter()
            .filter_map(|p| match p {
                layout::Part::Run(r) => Some(r),
                layout::Part::Apps => None,
            })
            .collect()
    }

    /// What the runs hold, one after the other.
    fn all(runs: &[Run], s: &Status, main: bool) -> Vec<Entry> {
        runs.iter().flat_map(|r| plan(r, s, main)).collect()
    }

    #[test]
    fn start_search_and_task_view_lead_the_apps_on_every_bar() {
        let s = status();
        for main in [true, false] {
            for (start, zone) in [(false, Zone::Centre), (true, Zone::Leading)] {
                assert_eq!(
                    keys(&all(&runs(start, zone), &s, main)),
                    [Key::Start, Key::Search, Key::TaskView]
                );
            }
        }
    }

    #[test]
    fn a_button_shows_only_when_windows_and_the_bar_both_show_it() {
        let mut s = status();
        s.windows.search = false;
        s.mine.1 = false;
        assert_eq!(
            keys(&all(&runs(false, Zone::Centre), &s, true)),
            [Key::Start]
        );
        s.mine.2 = false;
        assert!(all(&runs(false, Zone::Leading), &s, true).is_empty());
    }

    #[test]
    fn widgets_go_to_the_start_edge_or_before_the_tray_as_windows_puts_them() {
        let s = status();
        assert_eq!(
            all(&runs(false, Zone::Leading), &s, true),
            [Entry::Gap(layout::EDGE), Entry::Button(Key::Widgets, SLOT)]
        );
        let trailing = all(&runs(true, Zone::Trailing), &s, true);
        assert_eq!(trailing[0], Entry::Button(Key::Widgets, SLOT));
        assert_eq!(trailing[1], Entry::Gap(layout::AREA_GAP));
        // Only the main screen's bar has Widgets and the notification area.
        assert!(all(&runs(false, Zone::Leading), &s, false).is_empty());
        assert!(all(&runs(true, Zone::Trailing), &s, false).is_empty());
    }

    #[test]
    fn the_tray_without_the_taskbar_read_has_the_status_and_the_bell() {
        let s = status();
        assert_eq!(
            all(&runs(false, Zone::Trailing), &s, true),
            [
                Entry::Button(Key::Status, status_width(&s)),
                Entry::Gap(layout::BELL_GAP),
                Entry::Button(Key::Bell, BELL),
            ]
        );
    }

    #[test]
    fn centred_runs_keep_windows_gaps_and_part_from_the_apps() {
        let s = status();
        let zones = Zones::of(layout::Preset::Centred, false, &Default::default());
        let parts = layout::parts(zones.zone(Zone::Centre), false);
        let runs: Vec<Run> = parts
            .into_iter()
            .filter_map(|p| match p {
                layout::Part::Run(r) => Some(r),
                layout::Part::Apps => None,
            })
            .collect();
        // Widgets leads the group with no edge before it: it is not at
        // the screen's edge.
        assert_eq!(
            plan(&runs[0], &s, true),
            [
                Entry::Button(Key::Widgets, SLOT),
                Entry::Button(Key::Start, SLOT),
                Entry::Button(Key::Search, SLOT),
                Entry::Button(Key::TaskView, SLOT),
            ]
        );
        // After the apps, Windows' gap before the notification area.
        assert_eq!(
            plan(&runs[1], &s, true),
            [
                Entry::Gap(layout::AREA_GAP),
                Entry::Button(Key::Status, status_width(&s)),
                Entry::Gap(layout::BELL_GAP),
                Entry::Button(Key::Bell, BELL),
            ]
        );
        // Another screen's bar: the notification area is not there.
        assert!(plan(&runs[1], &s, false).is_empty());
    }

    #[test]
    fn an_element_carried_before_the_apps_parts_from_them() {
        let s = status();
        let run = Run {
            elements: vec![Element::Bell],
            apps_after: true,
            ..Run::default()
        };
        assert_eq!(
            plan(&run, &s, true),
            [Entry::Button(Key::Bell, BELL), Entry::Gap(layout::AREA_GAP)]
        );
    }

    #[test]
    fn the_status_button_is_as_wide_as_its_glyphs() {
        let mut s = status();
        assert_eq!(status_width(&s), STATUS);
        s.network = Some(Network::Ethernet);
        s.volume = Some(Volume {
            muted: false,
            level: 2,
            percent: 50,
        });
        s.battery = Some(Battery {
            percent: 64,
            charging: false,
        });
        assert_eq!(status_width(&s), STATUS * 2.0 + BATTERY + GLYPH_GAP * 2.0);
        s.percent = true;
        assert_eq!(
            status_width(&s),
            STATUS * 2.0 + BATTERY + GLYPH_GAP * 2.0 + PERCENT
        );
    }

    #[test]
    fn the_glyphs_follow_what_they_show() {
        assert_eq!(network_icon(Network::Offline), Icon::GlobeOff);
        assert_eq!(
            network_icon(Network::Wifi {
                bars: 4,
                has_internet: true
            }),
            Icon::Wifi
        );
        assert_eq!(
            volume_icon(Volume {
                muted: true,
                level: 3,
                percent: 90
            }),
            Icon::VolumeX
        );
        assert_eq!(
            battery_icon(Battery {
                percent: 5,
                charging: true
            }),
            Icon::BatteryCharging
        );
        assert_eq!(
            battery_icon(Battery {
                percent: 95,
                charging: false
            }),
            Icon::BatteryFull
        );
    }
}
