//! The widgets panel (`04` S7): 0.1.0's panel of small tools, Alt+W by
//! default ([`vanta_core::shortcut::Shortcuts::widgets`]), rebuilt with
//! `vanta-ui`. A tall Frosted panel at the main screen's far edge, where
//! Windows opens its notification centre: 400 DIP wide (0.1.0's), 12 DIP
//! in from the work area's edges (Windows 11's flyouts), its pieces one
//! card each in [`Kind::ALL`]'s order: those switched on in Aesthetics ›
//! Widgets and offered here ([`super::aesthetics_widgets::offered`]).
//!
//! Escape (with the search empty), the shortcut again, its close button or
//! going elsewhere closes it. Closed, it draws nothing and asks Windows
//! nothing. Open, its clocks and countdowns are read again each second;
//! what changes its rows (the next prayer, the day, the calendar read, a
//! clip copied) builds it again where it was scrolled to. Its engines are
//! 0.1.0's ([`crate::widgets`]), its data `widgets.json`; the focus timer
//! is the island's (`04` S4, [`super::island::Shared::timer`]), its
//! stopwatch 0.1.0's. Files dropped on it go to the shelf.
//!
//! `#![allow(unsafe_code)]`: the work area, and the files dropped on it.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_ui::glass::{self, Backdrop, Kind as GlassKind, Material};
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive, Key, Mods};
use vanta_ui::layout::{Align, Insets, Kind as Layout, NodeId, Props, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, Color, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::Card;
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::progress::ProgressBar;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::{Access, Base, Context, Handler, Look, Plate, Range, Role, Widget, CLEAR};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};

use super::island;
use crate::i18n::{tr, trf, trn};
use crate::widgets::{
    self, calc, calendar, clipboard, desktops, launcher, prayer, radios, screen_time, shelf, timer,
    tray_icons, usb, world, Kind,
};

/// The panel's shortcut, as the tray's window holds it.
pub const SHORTCUT: i32 = 3;

/// Its width (0.1.0's), its distance from the work area's edges (Windows
/// 11's flyouts) and the room inside its edges.
const WIDTH: f32 = 400.0;
const EDGE: f32 = space::SCALE[3];
pub(super) const PAD: f32 = space::SCALE[4];
/// The search's results, the clips and the tray's icons it lists at most
/// (0.1.0's).
const RESULTS: usize = 6;
const CLIPS: usize = 8;
const TRAY: usize = 14;
const DESKS: usize = 8;
/// An app's icon in the search's results.
const ICON: f32 = 20.0;
/// How long "Copied" shows, and how long typing in the notes rests before
/// they are written (0.1.0's).
const SAID_FOR: Duration = Duration::from_secs(2);
const NOTES_REST: Duration = Duration::from_millis(900);
/// A dropped file (winuser.h's `WM_DROPFILES`) and the window going
/// inactive (`WM_ACTIVATE`).
const WM_DROPFILES: u32 = 0x0233;
const WM_ACTIVATE: u32 = 0x0006;

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = RefCell::default();
    static WORK: Cell<Option<(RECT, f32)>> = const { Cell::new(None) };
    /// Its second's tick: a new count ends the one before.
    static TICKS: Cell<u64> = const { Cell::new(0) };
    /// 0.1.0's stopwatch, kept while VANTA runs.
    static STOPWATCH: RefCell<timer::Stopwatch> = RefCell::default();
    /// The apps' icons read, by file.
    static ICONS: RefCell<HashMap<PathBuf, Option<Rc<Pixels>>>> = RefCell::default();
    /// The screens and the drives, read on threads as it opens.
    static SCREENS: RefCell<Option<Vec<crate::display_control::Monitor>>> = RefCell::default();
    static DRIVES: RefCell<Option<Vec<usb::Drive>>> = RefCell::default();
    /// What it said last ("Copied") and when.
    static SAID: RefCell<Option<(String, Instant)>> = RefCell::default();
    /// The place the prayer times are for, and when it was read.
    static PLACE: RefCell<Option<(Option<vanta_core::weather::Place>, Instant)>> = RefCell::default();
    /// The drives being ejected now, by id.
    static EJECTING: RefCell<Vec<String>> = RefCell::default();
    /// The notes typed and not yet written: their count of changes.
    static NOTES: Cell<u64> = const { Cell::new(0) };
    /// A file is being dragged off the shelf: going elsewhere does not
    /// close it.
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    /// The theme behind the head, by its accent (none: no theme).
    static HEAD: Cell<Option<Color>> = const { Cell::new(None) };
    /// Light or dark whatever Windows' own is (the quality gate's
    /// pictures).
    static MODE: Cell<Option<Theme>> = const { Cell::new(None) };
}

/// The band of the theme at the top of the panel, inside its padding: as
/// high as the head with room round it (`04` S6, the panel's header).
const BAND: f32 = 56.0;

/// The panel while it is open.
struct Open {
    window: Window,
    view: View,
    _glass: glass::Plate,
    /// The theme's band behind the head, and the theme in it.
    _band: (glass::Plate, Rc<super::theme::Backing>),
    shown: Rc<RefCell<Option<Rc<Pieces>>>>,
    /// What its rows were built from ([`sign`]).
    sign: RefCell<String>,
    /// [`Once::tray`].
    tray: Rc<RefCell<Vec<tray_icons::Icon>>>,
}

/// How long the place read is good for.
const PLACE_FOR: Duration = Duration::from_secs(30);

/// What is read once as it opens (0.1.0's).
#[derive(Default)]
struct Once {
    /// The tray's icons, as switched since.
    tray: Rc<RefCell<Vec<tray_icons::Icon>>>,
    desks: desktops::Desktops,
    day: screen_time::Day,
}

/// The pieces as built: what the second's tick and the events change.
#[derive(Default)]
struct Pieces {
    said: Option<Value>,
    scroll: Option<ScrollView>,
    search: Option<Search>,
    radios: Vec<(radios::Kind, Toggle, Value)>,
    prayer: Option<(Value, Value)>,
    world: Vec<(String, Value, Value)>,
    focus: Option<FocusRows>,
    notes: Option<TextField>,
}

struct FocusRows {
    phase: Value,
    left: Value,
    go: Button,
    bar: ProgressBar,
    watch: Value,
    watch_go: Button,
}

// ------------------------------------------------------------ the panel

/// Holds the panel's shortcut while the panel is on, or lets it go (and
/// closes it): at the start, and when its switch or its key changes.
pub fn hold() {
    let on = widgets::current().on;
    let chord = vanta_core::paths::data_dir()
        .and_then(|d| vanta_core::settings::load_settings(&d).shortcuts.widgets)
        .filter(|_| on);
    if let Some(app) = super::App::running() {
        if !app.hold(SHORTCUT, chord) {
            crate::log::info("the widgets panel's shortcut is held by another program");
        }
    }
    if !on {
        close();
    }
    // The Shortcuts page says what its key does now.
    super::shortcuts::follow();
}

/// Opens it, or closes it when it is open.
pub fn toggle() {
    if is_open() {
        close();
        return;
    }
    if let Err(e) = open() {
        crate::log::error("widgets", &e);
    }
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// Its window while it is open (tests).
pub fn window() -> Option<Window> {
    OPEN.with(|o| o.borrow().as_ref().map(|o| o.window.clone()))
}

/// What it shows to assistive technology (tests).
pub fn snapshot() -> Option<vanta_ui::access::Snapshot> {
    OPEN.with(|o| o.borrow().as_ref().and_then(|o| o.view.snapshot()))
}

/// Its cards' titles, in order (tests).
pub fn cards() -> Vec<String> {
    snapshot()
        .map(|s| {
            s.elements
                .iter()
                .filter(|e| e.access.role == Role::Heading)
                .map(|e| e.access.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Opens it light or dark whatever Windows' own mode is, until `None`
/// (the quality gate's pictures).
#[doc(hidden)]
pub fn picture_in(mode: Option<Theme>) {
    MODE.set(mode);
}

/// Closes it: the notes are written, nothing of it is left.
pub fn close() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    TICKS.with(|t| t.set(t.get() + 1));
    save_notes(&open);
    DRAGGING.with(|d| d.set(false));
    open.window.close();
}

/// Tests: the panels open in this place instead of on the user's screen,
/// at this scale.
#[doc(hidden)]
pub fn use_work_area(work: Option<(RECT, f32)>) {
    WORK.set(work);
}

/// The main screen's work area, physical pixels, and its scale.
pub(super) fn work_area() -> Option<(RECT, f32)> {
    if let Some(work) = WORK.get() {
        return Some(work);
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain queries; `info` is ours, its size set.
    let monitor = unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if !GetMonitorInfoW(m, &mut info).as_bool() {
            return None;
        }
        m
    };
    Some((info.rcWork, super::bar::monitor_scale(monitor)))
}

/// The place of a panel `width` DIPs wide: the work area's far edge,
/// `EDGE` in.
pub(super) fn place(work: RECT, width: f32, scale: f32, rtl: bool) -> RECT {
    let px = |dips: f32| (dips * scale).round() as i32;
    let (w, edge) = (px(width), px(EDGE));
    let left = if rtl {
        work.left + edge
    } else {
        work.right - edge - w
    };
    RECT {
        left,
        top: work.top + edge,
        right: left + w,
        bottom: work.bottom - edge,
    }
}

fn open() -> Result<()> {
    if !widgets::current().on {
        return Ok(());
    }
    let Some(ui) = Ui::current() else {
        return Ok(());
    };
    let Some((work, scale)) = work_area() else {
        return Ok(());
    };
    let rtl = super::bar::direction() == vanta_ui::layout::Direction::Rtl;
    let rect = place(work, WIDTH, scale, rtl);
    let theme = MODE.get().unwrap_or_else(super::bar::system_theme);
    let window = Window::island(&ui, rect, theme, scale)?;
    window.set_title(tr("VANTA widgets"))?;
    window.use_host_backdrop();
    let (w, h) = window.size();
    let glass = glass::Plate::new(
        &ui,
        Material::new(GlassKind::Frosted),
        Backdrop::Host,
        radius::LG,
        theme,
        scale,
    )?;
    glass.set_size(&ui, w, h)?;
    window.root().Children()?.InsertAtBottom(glass.visual())?;
    // The chosen theme in a band behind the head; nothing there without
    // one. Its scrim keeps the head's light text and controls clear.
    let band = glass::Plate::new(
        &ui,
        Material::new(GlassKind::Frosted),
        Backdrop::Host,
        radius::MD,
        Theme::Dark,
        scale,
    )?;
    band.show_shadow(false)?;
    band.set_size(&ui, w - 2.0 * PAD, BAND)?;
    band.visual().SetOffset(windows_numerics::Vector3 {
        X: PAD,
        Y: PAD,
        Z: 0.0,
    })?;
    window.root().Children()?.InsertAtTop(band.visual())?;
    let backing = super::theme::Backing::new(
        &ui,
        &super::theme::themes(),
        &band,
        super::theme::Place::Panel,
        &[(w - 2.0 * PAD, BAND)],
        super::theme::dimmest(),
        |look| {
            let accent = look.map(|l| accent_of(l.accent));
            if HEAD.replace(accent) != accent {
                band_follows();
            }
        },
    )?;
    HEAD.set(backing.look().map(|l| accent_of(l.accent)));
    band.visual().SetIsVisible(backing.shows())?;
    let once = Rc::new(read_once());
    let tray = Rc::clone(&once.tray);
    let shown: Rc<RefCell<Option<Rc<Pieces>>>> = Rc::default();
    let build: Build = {
        let (shown, once) = (Rc::clone(&shown), Rc::clone(&once));
        Rc::new(move |b| {
            let pieces = Rc::new(build(b, &once)?);
            b.keep(Rc::clone(&pieces) as Rc<dyn std::any::Any>);
            *shown.borrow_mut() = Some(pieces);
            Ok(())
        })
    };
    let view = View::over(
        &ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
        None,
    )?;
    view.on_input(|_, event| {
        if let Event::Key(_, chord) = event {
            if chord.mods == Mods::NONE && chord.key == Key::ESCAPE {
                close();
            }
        }
        Ok(())
    });
    hear(&window);
    let open = Rc::new(Open {
        window: window.clone(),
        view,
        _glass: glass,
        _band: (band, backing),
        shown,
        sign: RefCell::new(sign()),
        tray,
    });
    OPEN.with(|o| *o.borrow_mut() = Some(open));
    if let Some(s) = pieces().and_then(|p| p.search.clone()) {
        s.show();
    }
    read_slowly(&ui);
    window.show(true);
    window.take_foreground();
    focus_first();
    tick();
    Ok(())
}

/// What its window hears beside its widgets: going elsewhere, files
/// dropped on it.
fn hear(window: &Window) {
    window.on_message(WM_ACTIVATE, |w, _| {
        // The low word: WA_INACTIVE (0) when another window takes over.
        if w & 0xFFFF == 0 {
            if !DRAGGING.with(Cell::get) {
                let ui = Ui::current();
                // Closed after the message: its window goes in its turn.
                if let Some(ui) = ui {
                    let _ = ui.after(Duration::ZERO, close);
                }
            }
        } else {
            DRAGGING.with(|d| d.set(false));
        }
    });
    if let Some(hwnd) = window.hwnd() {
        // SAFETY: a window of this thread.
        unsafe { DragAcceptFiles(hwnd, true) };
    }
    window.on_message(WM_DROPFILES, |w, _| {
        let files = dropped(HDROP(w as *mut _));
        if files.is_empty() || !widgets::current().has(Kind::Shelf) {
            return;
        }
        let mut saved = widgets::current();
        shelf::add(&mut saved.shelf, &files, widgets::SHELF_MAX);
        widgets::save(&saved);
        rebuild();
    });
}

/// The files of a drop, which is let go.
fn dropped(drop: HDROP) -> Vec<String> {
    let mut files = Vec::new();
    // SAFETY: the drop Windows handed the window, read and then finished;
    // each buffer is of the length passed.
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..n {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            let path = String::from_utf16_lossy(&buf[..got.min(len)]);
            if !path.is_empty() {
                files.push(path);
            }
        }
        DragFinish(drop);
    }
    files
}

/// What is read once as it opens, here.
fn read_once() -> Once {
    let saved = widgets::current();
    Once {
        tray: if saved.has(Kind::Tray) && super::aesthetics_widgets::offered(Kind::Tray) {
            Rc::new(RefCell::new(tray_icons::list()))
        } else {
            Rc::default()
        },
        desks: if saved.has(Kind::Desktops) {
            desktops::list()
        } else {
            desktops::Desktops::default()
        },
        day: if saved.has(Kind::ScreenTime) {
            widgets::watch::today_now()
        } else {
            screen_time::Day::default()
        },
    }
}

/// What takes a moment, read on threads: the radios, the screens, the
/// drives. Each builds it again, or shows itself, when it comes.
fn read_slowly(ui: &Rc<Ui>) {
    let saved = widgets::current();
    let shows = |k| saved.has(k) && super::aesthetics_widgets::offered(k);
    let Ok(poster) = ui.poster() else {
        return;
    };
    // Whether it is offered here or not: one may have been plugged in.
    if saved.has(Kind::Toggles) {
        let poster = poster.clone();
        radios::refresh(move || {
            poster.post(radios_read);
        });
    }
    if shows(Kind::Brightness) {
        SCREENS.with(|s| *s.borrow_mut() = None);
        let poster = poster.clone();
        let _ = std::thread::Builder::new()
            .name("panel-screens".into())
            .spawn(move || {
                let found = crate::display_control::monitors();
                poster.post(move || {
                    SCREENS.with(|s| *s.borrow_mut() = Some(found));
                    rebuild();
                });
            });
    }
    if shows(Kind::Usb) {
        read_drives(&poster);
    }
}

fn read_drives(poster: &vanta_ui::ui::Poster) {
    DRIVES.with(|d| *d.borrow_mut() = None);
    let poster = poster.clone();
    let _ = std::thread::Builder::new()
        .name("panel-drives".into())
        .spawn(move || {
            let found = usb::list();
            poster.post(move || {
                DRIVES.with(|d| *d.borrow_mut() = Some(found));
                rebuild();
            });
        });
}

/// The radios were read or switched: their rows show it.
fn radios_read() {
    let Some(pieces) = pieces() else {
        return;
    };
    let now = radios::last();
    // One this PC has not is no row: they were made before Windows said so.
    let made: Vec<_> = pieces.radios.iter().map(|(kind, ..)| *kind).collect();
    if made != rows_of(now) {
        drop(pieces);
        return rebuild();
    }
    for (kind, toggle, state) in &pieces.radios {
        let on = now.of(*kind);
        let done = toggle
            .set_on(on == Some(true))
            .and_then(|()| toggle.set_enabled(on.is_some()))
            .and_then(|()| state.set_text(tr(radio_word(on, now.known))));
        if let Err(e) = done {
            crate::log::error("widgets", &e);
        }
    }
}

/// The radios with a row: both until Windows has said which there are.
fn rows_of(now: radios::Radios) -> Vec<radios::Kind> {
    [radios::Kind::WiFi, radios::Kind::Bluetooth]
        .into_iter()
        .filter(|&kind| !now.known || now.of(kind).is_some())
        .collect()
}

fn radio_word(on: Option<bool>, known: bool) -> &'static str {
    match on {
        Some(true) => "Switched on",
        Some(false) => "Switched off",
        None if known => "Not on this PC",
        None => "…",
    }
}

fn pieces() -> Option<Rc<Pieces>> {
    OPEN.with(|o| o.borrow().as_ref().and_then(|o| o.shown.borrow().clone()))
}

/// Builds it again where it was scrolled to, the search keeping the keys.
/// A theme's accent as the UI's colour.
fn accent_of(rgb: [u8; 3]) -> Color {
    Color::rgb(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}

/// A theme was chosen, changed or taken away while the panel is open: the
/// band shows it or goes, and the head is built again over it.
fn band_follows() {
    let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    if let Err(e) = open._band.0.visual().SetIsVisible(open._band.1.shows()) {
        crate::log::error("widgets", &e);
    }
    rebuild_now(&open);
}

/// Whether the head lies on a theme (tests).
pub fn head_themed() -> bool {
    HEAD.get().is_some() && OPEN.with(|o| o.borrow().as_ref().is_some_and(|o| o._band.1.shows()))
}

fn rebuild() {
    let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    rebuild_now(&open);
}

fn rebuild_now(open: &Rc<Open>) {
    let scrolled = pieces()
        .and_then(|p| p.scroll.as_ref().map(|s| s.state().offset))
        .unwrap_or_default();
    let query = pieces().and_then(|p| p.search.as_ref().map(|s| s.field.text()));
    let typing = open.window.focused().is_some();
    if let Err(e) = open.view.restyle(
        open.view.theme(),
        open.view.direction(),
        super::menu::words(),
    ) {
        crate::log::error("widgets", &e);
        return;
    }
    *open.sign.borrow_mut() = sign();
    if typing {
        focus_first();
    }
    if let Some(p) = pieces() {
        if let Some(s) = &p.scroll {
            s.scroll_to(scrolled, false);
        }
        if let Some(search) = &p.search {
            if let Some(q) = &query {
                if let Err(e) = search.field.set_text(q) {
                    crate::log::error("widgets", &e);
                }
            }
            search.show();
        }
    }
    tick_now();
}

/// The search takes the keys as it opens (0.1.0's).
fn focus_first() {
    let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    if let Some(field) = pieces().and_then(|p| p.search.as_ref().map(|s| s.field.clone())) {
        open.window.focus(Some(field.field_node()), Some(false));
    }
}

/// What its rows were built from: built again when it changes.
fn sign() -> String {
    let saved = widgets::current();
    let mut s = String::new();
    if saved.has(Kind::Prayer) {
        if let Some((next, _)) = next_prayer(&saved) {
            s.push_str(next);
        }
    }
    s.push('|');
    s.push_str(&chrono::Local::now().format("%Y-%m-%d").to_string());
    if saved.has(Kind::Calendar) {
        s.push_str(&format!("|{:?}", calendar_state(&saved)));
    }
    if saved.has(Kind::Clipboard) {
        s.push_str(&format!("|{}", clipboard::changes()));
    }
    if saved.has(Kind::World) {
        for c in &saved.cities {
            if let Some(there) = world::find(c).and_then(|c| world::now_in(c.zone)) {
                s.push_str(&format!("|{}", there.day));
            }
        }
    }
    s
}

/// The calendar as read now (reading it, the panel is told when it comes).
fn calendar_state(saved: &widgets::Saved) -> calendar::State {
    let poster = Ui::current().and_then(|ui| ui.poster().ok());
    calendar::coming(&saved.calendar, 4, move || {
        if let Some(p) = poster {
            p.post(tick_now);
        }
    })
}

/// Reads the clocks again now, then each second while it is open.
fn tick() {
    let count = TICKS.with(|t| {
        t.set(t.get() + 1);
        t.get()
    });
    tick_now();
    let Some(ui) = Ui::current() else {
        return;
    };
    // The next whole second.
    let into = chrono::Local::now().timestamp_subsec_millis();
    let wait = Duration::from_millis(u64::from(1000 - into.min(999)));
    let _ = ui.after(wait, move || {
        if TICKS.with(Cell::get) == count && is_open() {
            tick();
        }
    });
}

/// Reads what changes by the second, and builds it again when its rows
/// would change.
fn tick_now() {
    let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    if sign() != *open.sign.borrow() {
        rebuild();
        return;
    }
    let Some(p) = pieces() else {
        return;
    };
    if let Err(e) = second(&p) {
        crate::log::error("widgets", &e);
    }
}

/// What changes by the second.
fn second(p: &Pieces) -> Result<()> {
    let saved = widgets::current();
    if let Some(said) = &p.said {
        let text = SAID.with(|s| {
            s.borrow()
                .as_ref()
                .filter(|(_, at)| at.elapsed() < SAID_FOR)
                .map(|(t, _)| t.clone())
        });
        said.set_text(&text.unwrap_or_default())?;
    }
    if let Some((_, away)) = &p.prayer {
        if let Some((_, wait)) = next_prayer(&saved) {
            let (h, m) = prayer::away(wait);
            let text = if h > 0 {
                trf("in {} h {} min", &[&h, &m])
            } else {
                trf("in {} min", &[&m])
            };
            away.set_text(&text)?;
        }
    }
    let h24 = hour24();
    for (name, gap, time) in &p.world {
        let Some(there) = world::find(name).and_then(|c| world::now_in(c.zone)) else {
            continue;
        };
        gap.set_text(&gap_text(&there))?;
        time.set_text(&prayer::clock(
            f64::from(there.hour * 60 + there.minute),
            h24,
        ))?;
    }
    if let Some(f) = &p.focus {
        let shared = focus_shared();
        let now = island::now();
        let timer = shared.timer();
        f.phase.set_text(&match timer.phase {
            vanta_core::island::Phase::Focus => trf("Focus {}", &[&timer.round]),
            vanta_core::island::Phase::Rest => tr("Break").to_owned(),
        })?;
        f.left.set_text(&timer::clock(timer.left(now)))?;
        f.bar.set_value(Some(f64::from(timer.progress(now))))?;
        f.go.set_label(tr(if timer.running() { "Pause" } else { "Start" }))?;
        drop(timer);
        let (shown, running) = STOPWATCH.with(|w| {
            let w = w.borrow();
            (w.shown(Instant::now()), w.running())
        });
        f.watch.set_text(&timer::clock(shown))?;
        f.watch_go
            .set_label(tr(if running { "Stop" } else { "Start" }))?;
    }
    Ok(())
}

/// The clock's 24 hours, as the taskbar's clock shows them.
fn hour24() -> bool {
    super::clock::settings().hour24(super::clock::windows_h24())
}

/// The island's timer, its lengths the saved ones (the island off, it is
/// not told them).
fn focus_shared() -> Rc<island::Shared> {
    let shared = island::shared();
    if !island::on() {
        if let Some(dir) = vanta_core::paths::data_dir() {
            shared.config.borrow_mut().focus =
                vanta_core::settings::load_settings(&dir).island.focus;
        }
    }
    shared
}

/// Says `what` in its head for a moment.
fn say(what: &str) {
    SAID.with(|s| *s.borrow_mut() = Some((tr(what).to_owned(), Instant::now())));
    tick_now();
}

/// The notes are written now when they changed.
fn save_notes(open: &Open) {
    if NOTES.with(Cell::get) == 0 {
        return;
    }
    NOTES.with(|n| n.set(0));
    let notes = open
        .shown
        .borrow()
        .as_ref()
        .and_then(|p| p.notes.as_ref().map(TextField::text));
    if let Some(text) = notes {
        let mut saved = widgets::current();
        saved.notes = text;
        widgets::save(&saved);
    }
}

// ------------------------------------------------------------ building

/// A column of `gap`, its children as wide as it.
fn column(tree: &mut Tree, gap: f32) -> NodeId {
    tree.add(
        Layout::Stack(Stack::column().gap(gap).align(Align::Stretch)),
        Props::default(),
    )
}

/// A row of `gap`, its children in the middle across it.
fn row(tree: &mut Tree, gap: f32) -> NodeId {
    tree.add(
        Layout::Stack(Stack::row().gap(gap).align(Align::Center)),
        Props::default(),
    )
}

/// A line of text in a row: it takes the room left.
fn grow(b: &mut Builder, text: &str, style: Style, colour: vanta_ui::tokens::Token) -> Value {
    let cx = Rc::clone(b.cx());
    let v = Value::new(&cx, b.tree(), text, style, colour);
    b.tree().set_props(v.node(), Props::flex(1.0));
    v
}

/// A line of text at a row's end.
fn end(b: &mut Builder, text: &str, style: Style, colour: vanta_ui::tokens::Token) -> Value {
    let cx = Rc::clone(b.cx());
    let v = Value::new(&cx, b.tree(), text, style, colour).at_end();
    let w = cx.measure(text, style).ceil().max(1.0);
    b.tree().set_props(
        v.node(),
        Props {
            min: vanta_ui::layout::Size::new(w, 0.0),
            ..Props::default()
        },
    );
    v
}

/// A word to the user in a piece: secondary, as 0.1.0's hints.
fn hint(b: &mut Builder, at: NodeId, text: &str) {
    let cx = Rc::clone(b.cx());
    let l = Label::new(&cx, b.tree(), tr(text), Style::BODY, TEXT_SECONDARY);
    b.tree().append(at, l.node());
    b.still(l);
}

/// A card titled `title` in `at`: where its rows go.
/// A field as wide as its card (a field is otherwise its own width).
fn full_width(b: &mut Builder, node: NodeId) {
    let props = b.tree().props(node);
    b.tree().set_props(
        node,
        Props {
            min: vanta_ui::layout::Size::ZERO,
            max: vanta_ui::layout::Size::INFINITE,
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
}

fn card(b: &mut Builder, at: NodeId, title: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let card = match Card::new(&cx, b.tree(), space::SCALE[2]) {
        Ok(c) => c,
        Err(e) => {
            crate::log::error("widgets", &e);
            return at;
        }
    };
    b.tree().append(at, card.node());
    let content = card.content();
    b.live(card);
    let t = Label::new(&cx, b.tree(), tr(title), Style::BODY_STRONG, TEXT_PRIMARY).heading();
    b.tree().append(content, t.node());
    b.still(t);
    content
}

#[allow(clippy::too_many_lines)]
fn build(b: &mut Builder, once: &Once) -> Result<Pieces> {
    let cx = Rc::clone(b.cx());
    let mut p = Pieces::default();
    let outer = b.tree().add(
        Layout::Padding(Insets::all(PAD)),
        Props::aligned(Align::Stretch, Align::Stretch),
    );
    let page = b.page();
    b.tree().append(page, outer);
    let col = column(b.tree(), space::SCALE[3]);
    b.tree().append(outer, col);

    // The head: its name, what it said, the way out. On a theme it lies
    // in the theme's band, drawn light with its controls on micro-plates.
    let head = row(b.tree(), space::SCALE[2]);
    let head_cx = match HEAD.get() {
        Some(accent) => {
            let band = b.tree().add(
                Layout::Padding(Insets::all(space::SCALE[3])),
                Props {
                    min: vanta_ui::layout::Size::new(0.0, BAND),
                    max: vanta_ui::layout::Size::new(f32::INFINITY, BAND),
                    ..Props::aligned(Align::Stretch, Align::Center)
                },
            );
            b.tree().append(col, band);
            b.tree().append(band, head);
            Context::within(&cx, Theme::Dark, Some(accent))?
        }
        None => {
            b.tree().append(col, head);
            Rc::clone(&cx)
        }
    };
    let title = Value::new(
        &head_cx,
        b.tree(),
        tr("Widgets"),
        Style::TITLE,
        TEXT_PRIMARY,
    );
    b.tree().set_props(title.node(), Props::flex(1.0));
    b.tree().append(head, title.node());
    b.still(title);
    let said = Value::new(
        &head_cx,
        b.tree(),
        tr("Copied"),
        Style::CAPTION,
        TEXT_SECONDARY,
    )
    .at_end();
    let room = head_cx
        .measure(tr("Copied"), Style::CAPTION)
        .ceil()
        .max(1.0);
    b.tree().set_props(
        said.node(),
        Props {
            min: vanta_ui::layout::Size::new(room, 0.0),
            ..Props::default()
        },
    );
    said.set_text("")?;
    b.tree().append(head, said.node());
    b.still(said.clone());
    p.said = Some(said);
    let close_button = IconButton::new(&head_cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    close_button.on_invoke(|| {
        if let Some(ui) = Ui::current() {
            let _ = ui.after(Duration::ZERO, close);
        }
    });
    b.tree().append(head, close_button.node());
    b.live(close_button);

    // The pieces, one card each, scrolled.
    let cards = column(b.tree(), space::SCALE[3]);
    let scroll = ScrollView::new(&cx, b.tree(), cards, tr("Widgets"))?;
    b.tree().set_props(scroll.node(), Props::flex(1.0));
    b.tree().append(col, scroll.node());
    b.live(scroll.clone());
    p.scroll = Some(scroll);
    let saved = widgets::current();
    let shown: Vec<Kind> = saved
        .shown()
        .into_iter()
        .filter(|k| super::aesthetics_widgets::offered(*k))
        .collect();
    if shown.is_empty() {
        hint(
            b,
            cards,
            "Switch pieces on in Settings \u{203a} Aesthetics \u{203a} Widgets.",
        );
    }
    for kind in shown {
        match kind {
            Kind::Search => p.search = Some(Search::build(b, cards)?),
            Kind::Toggles => toggles(b, cards, &mut p)?,
            Kind::Brightness => brightness(b, cards)?,
            Kind::Calendar => calendar_piece(b, cards, &saved),
            Kind::Prayer => prayer_piece(b, cards, &saved, &mut p),
            Kind::World => world_piece(b, cards, &saved, &mut p),
            Kind::Timer => focus_piece(b, cards, &mut p)?,
            Kind::Clipboard => clipboard_piece(b, cards)?,
            Kind::Notes => notes_piece(b, cards, &saved, &mut p)?,
            Kind::Shelf => shelf_piece(b, cards, &saved)?,
            Kind::Usb => usb_piece(b, cards)?,
            Kind::ScreenTime => screen_piece(b, cards, &once.day)?,
            Kind::Tray => tray_piece(b, cards, &once.tray)?,
            Kind::Desktops => desks_piece(b, cards, &once.desks)?,
        }
    }
    Ok(p)
}

// ------------------------------------------------------------ the search

/// The search: apps by name, or a sum worked out.
#[derive(Clone)]
struct Search {
    field: TextField,
    list: NodeId,
    sum: (Press, Value),
    apps: Vec<(Press, Picture, Value)>,
    note: Value,
    found: Rc<RefCell<Vec<launcher::App>>>,
}

impl Search {
    fn build(b: &mut Builder, at: NodeId) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let content = card(b, at, "Search and calculator");
        let field = TextField::search(
            &cx,
            b.tree(),
            tr("Search apps, or type a sum"),
            tr("Search apps, or type a sum"),
        )?;
        full_width(b, field.node());
        b.tree().append(content, field.node());
        b.live(field.clone());
        let list = column(b.tree(), 0.0);
        b.tree().append(content, list);
        // The sum: its value, and what a press does. The rows are left out
        // of the list until the search finds something (`show`).
        let sum_row = Press::new(&cx, b.tree(), "")?;
        b.tree().append(list, sum_row.node());
        b.live(sum_row.clone());
        let value = grow(b, "", Style::TITLE, TEXT_PRIMARY);
        b.tree().append(sum_row.content(), value.node());
        b.still(value.clone());
        let copy = end(b, tr("Click to copy"), Style::CAPTION, TEXT_SECONDARY);
        b.tree().append(sum_row.content(), copy.node());
        b.still(copy);
        sum_row.on_invoke(|| {
            if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                s.submit(None);
            }
        });
        let mut apps = Vec::new();
        for i in 0..RESULTS {
            let r = Press::new(&cx, b.tree(), "")?;
            b.tree().append(list, r.node());
            b.live(r.clone());
            let picture = Picture::new(&cx, b.tree(), ICON);
            b.tree().append(r.content(), picture.node());
            b.live(picture.clone());
            let name = grow(b, "", Style::BODY, TEXT_PRIMARY);
            b.tree().append(r.content(), name.node());
            b.still(name.clone());
            if i == 0 {
                let enter = end(b, tr("Enter"), Style::CAPTION, TEXT_SECONDARY);
                b.tree().append(r.content(), enter.node());
                b.still(enter);
            }
            r.on_invoke(move || {
                if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                    s.submit(Some(i));
                }
            });
            apps.push((r, picture, name));
        }
        let note = Value::new(&cx, b.tree(), "", Style::BODY, TEXT_SECONDARY);
        b.tree().append(list, note.node());
        b.still(note.clone());
        let search = Self {
            field: field.clone(),
            list,
            sum: (sum_row, value),
            apps,
            note,
            found: Rc::default(),
        };
        field.on_change(|_| {
            if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                s.show();
            }
        });
        field.on_submit(|_| {
            if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                s.submit(Some(0));
            }
        });
        // Escape in an empty search closes the panel (it gives the key back).
        Ok(search)
    }

    /// Shows what the search finds now.
    fn show(&self) {
        if let Err(e) = self.show_now() {
            crate::log::error("widgets", &e);
        }
    }

    fn show_now(&self) -> Result<()> {
        let typed = self.field.text();
        let mut nodes: Vec<NodeId> = Vec::new();
        self.found.borrow_mut().clear();
        if !typed.trim().is_empty() {
            if let Some(value) = calc::work_out(&typed) {
                self.sum
                    .1
                    .set_text(&format!("\u{200e}= {}", calc::show(value)))?;
                nodes.push(self.sum.0.node());
            } else {
                let poster = Ui::current().and_then(|ui| ui.poster().ok());
                let apps = launcher::apps(move || {
                    if let Some(p) = poster {
                        p.post(|| {
                            if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                                s.show();
                            }
                        });
                    }
                });
                let found: Vec<launcher::App> = launcher::search(&apps, &typed, RESULTS)
                    .into_iter()
                    .cloned()
                    .collect();
                if found.is_empty() {
                    self.note.set_text(tr(if apps.is_empty() {
                        "Reading your apps…"
                    } else {
                        "Nothing by that name."
                    }))?;
                    nodes.push(self.note.node());
                }
                let mut wanted = Vec::new();
                for ((r, picture, name), app) in self.apps.iter().zip(&found) {
                    name.set_text(&app.name)?;
                    let file = app.file().map(PathBuf::from);
                    let pixels = file
                        .as_ref()
                        .and_then(|f| ICONS.with(|i| i.borrow().get(f).cloned()));
                    match pixels {
                        Some(p) => picture.set_pixels(p)?,
                        None => {
                            picture.set_pixels(None)?;
                            if let Some(f) = file {
                                wanted.push(f);
                            }
                        }
                    }
                    nodes.push(r.node());
                }
                load_icons(wanted, ICON);
                *self.found.borrow_mut() = found;
            }
        }
        let list = self.list;
        let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
            return Ok(());
        };
        open.view.change_tree(move |tree| {
            for child in tree.children(list).to_vec() {
                tree.detach(child);
            }
            for n in nodes {
                tree.append(list, n);
            }
        })
    }

    /// Enter or a press: the sum is copied, or the app `i` opens.
    fn submit(&self, i: Option<usize>) {
        let typed = self.field.text();
        if let Some(value) = calc::work_out(&typed) {
            if clipboard::copy_text(&calc::show(value)) {
                say("Copied");
            }
            return;
        }
        let app = i.and_then(|i| self.found.borrow().get(i).cloned());
        if let Some(app) = app {
            launcher::open(&app);
            if let Some(ui) = Ui::current() {
                let _ = ui.after(Duration::ZERO, close);
            }
        }
    }
}

/// Reads the icons of `files` at `size` DIPs on a thread; the search shows
/// them as they come.
fn load_icons(files: Vec<PathBuf>, size: f32) {
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| ICONS.with(|i| !i.borrow().contains_key(f)))
        .collect();
    if files.is_empty() {
        return;
    }
    let Some(open) = OPEN.with(|o| o.borrow().clone()) else {
        return;
    };
    let px = (size * open.window.scale()).round() as u32;
    let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    for f in &files {
        ICONS.with(|i| i.borrow_mut().insert(f.clone(), None));
    }
    let _ = std::thread::Builder::new()
        .name("panel-icons".into())
        .spawn(move || {
            let read = super::overview::icons::load(&files, px);
            poster.post(move || {
                ICONS.with(|i| {
                    let mut i = i.borrow_mut();
                    for (f, p) in read {
                        i.insert(f, p.map(Rc::new));
                    }
                });
                if let Some(s) = pieces().and_then(|p| p.search.clone()) {
                    s.show();
                }
            });
        });
}

// ------------------------------------------------------------ the pieces

fn toggles(b: &mut Builder, at: NodeId, p: &mut Pieces) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Wi-Fi and Bluetooth");
    let now = radios::last();
    for kind in rows_of(now) {
        let on = now.of(kind);
        let line = row(b.tree(), space::SCALE[3]);
        b.tree().append(content, line);
        let words = column(b.tree(), 0.0);
        b.tree().set_props(words, Props::flex(1.0));
        b.tree().append(line, words);
        let name = Value::new(&cx, b.tree(), tr(kind.name()), Style::BODY, TEXT_PRIMARY);
        b.tree().append(words, name.node());
        b.still(name);
        let state = Value::new(
            &cx,
            b.tree(),
            tr(radio_word(on, now.known)),
            Style::CAPTION,
            TEXT_SECONDARY,
        );
        b.tree().append(words, state.node());
        b.still(state.clone());
        // Named as its line says, for assistive technology; the line
        // shows the name, so the switch draws none.
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(on == Some(true));
        toggle.set_name(tr(kind.name()));
        toggle.set_enabled(on.is_some())?;
        toggle.on_change(move |to| {
            let poster = Ui::current().and_then(|ui| ui.poster().ok());
            radios::switch(kind, to, move || {
                if let Some(p) = poster {
                    p.post(radios_read);
                }
            });
        });
        b.tree().append(line, toggle.node());
        b.live(toggle.clone());
        p.radios.push((kind, toggle, state));
    }
    Ok(())
}

fn brightness(b: &mut Builder, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Screen brightness");
    let Some(screens) = SCREENS.with(|s| s.borrow().clone()) else {
        hint(b, content, "Asking the screens…");
        return Ok(());
    };
    let able: Vec<_> = screens.iter().filter(|m| m.brightness.is_some()).collect();
    if able.is_empty() {
        hint(b, content, "No screen here lets its brightness be set.");
        return Ok(());
    }
    for m in able {
        let Some((min, now, max)) = m.brightness else {
            continue;
        };
        let name = if m.name.is_empty() {
            tr("Screen")
        } else {
            &m.name
        };
        let slider = Slider::new(
            &cx,
            b.tree(),
            name,
            Range {
                min: f64::from(min),
                max: f64::from(max.max(min + 1)),
                value: f64::from(now),
                step: 1.0,
            },
        )?;
        let span = f64::from(max.saturating_sub(min).max(1));
        let slider = slider.format(move |v| {
            crate::home::overview::percent(((v - f64::from(min)) / span * 100.0).round())
        });
        let screen = m.hmonitor;
        // A screen takes a moment over each change: told once it rests.
        slider.on_settle(move |v| {
            let v = v.round() as u32;
            let _ = std::thread::Builder::new()
                .name("panel-brightness".into())
                .spawn(move || {
                    crate::display_control::set_brightness(screen, v);
                });
        });
        b.tree().append(content, slider.node());
        b.live(slider);
    }
    Ok(())
}

fn calendar_piece(b: &mut Builder, at: NodeId, saved: &widgets::Saved) {
    let content = card(b, at, "Calendar");
    match calendar_state(saved) {
        calendar::State::Unset => hint(
            b,
            content,
            "Choose a calendar in Settings \u{203a} Aesthetics \u{203a} Widgets.",
        ),
        calendar::State::Reading => hint(b, content, "Reading the calendar…"),
        calendar::State::Failed => hint(b, content, "The calendar couldn't be read."),
        calendar::State::Ready(events) if events.is_empty() => {
            hint(b, content, "Nothing coming up.");
        }
        calendar::State::Ready(events) => {
            let h24 = hour24();
            for e in &events {
                let (day, minute) = calendar::when(e);
                let day_word = match day {
                    d if d < 0 => tr("Now").to_owned(),
                    0 => tr("Today").to_owned(),
                    1 => tr("Tomorrow").to_owned(),
                    d => trn("In {} days", d.unsigned_abs(), &[&d]),
                };
                let when = if e.all_day || day < 0 {
                    day_word
                } else {
                    format!("{day_word} \u{00b7} {}", prayer::clock(minute as f64, h24))
                };
                let place = if e.place.is_empty() {
                    when
                } else {
                    format!("{when} \u{00b7} {}", e.place)
                };
                let title = if e.title.is_empty() {
                    tr("Event").to_owned()
                } else {
                    e.title.clone()
                };
                two_lines(b, content, &title, &place);
            }
        }
    }
}

/// A row of two lines: a title, and under it a caption.
fn two_lines(b: &mut Builder, at: NodeId, title: &str, caption: &str) -> (Value, Value) {
    let cx = Rc::clone(b.cx());
    let words = column(b.tree(), 0.0);
    b.tree().append(at, words);
    let t = Value::new(&cx, b.tree(), title, Style::BODY, TEXT_PRIMARY);
    b.tree().append(words, t.node());
    b.still(t.clone());
    let c = Value::new(&cx, b.tree(), caption, Style::CAPTION, TEXT_SECONDARY);
    b.tree().append(words, c.node());
    b.still(c.clone());
    (t, c)
}

/// The weather's place, for the prayer times: asked each second while it is
/// open, read from the settings now and then.
fn prayer_place() -> Option<vanta_core::weather::Place> {
    PLACE.with(|p| {
        let mut kept = p.borrow_mut();
        kept.take_if(|(_, at)| at.elapsed() > PLACE_FOR);
        kept.get_or_insert_with(|| {
            let place = vanta_core::paths::data_dir()
                .and_then(|d| vanta_core::settings::load_settings(&d).weather.place);
            (place, Instant::now())
        })
        .0
        .clone()
    })
}

/// Today's times at the weather's place (none: no place, or none there).
fn prayer_times(saved: &widgets::Saved) -> Option<prayer::Times> {
    use chrono::{Datelike, Offset};
    let place = prayer_place()?;
    let now = chrono::Local::now();
    let offset = now.offset().fix().local_minus_utc() / 60;
    prayer::times(
        (now.year(), now.month(), now.day()),
        place.latitude,
        place.longitude,
        offset,
        saved.prayer,
        saved.hanafi,
        super::clock::hijri(now.year(), now.month(), now.day()).is_some_and(|(_, m, _)| m == 9),
    )
}

/// The next prayer and how many minutes away it is.
fn next_prayer(saved: &widgets::Saved) -> Option<(&'static str, f64)> {
    use chrono::Timelike;
    let times = prayer_times(saved)?;
    let now = chrono::Local::now();
    let minute = f64::from(now.hour() * 60 + now.minute()) + f64::from(now.second()) / 60.0;
    Some(times.next(minute))
}

fn prayer_piece(b: &mut Builder, at: NodeId, saved: &widgets::Saved, p: &mut Pieces) {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Prayer times");
    let Some(place) = prayer_place() else {
        hint(
            b,
            content,
            "Choose the weather's city first: the times are for it.",
        );
        return;
    };
    let (Some(times), Some((next, _))) = (prayer_times(saved), next_prayer(saved)) else {
        hint(
            b,
            content,
            "The times can't be worked out this far north or south.",
        );
        return;
    };
    let head = row(b.tree(), space::SCALE[2]);
    b.tree().append(content, head);
    let name = grow(b, tr(next), Style::BODY_STRONG, TEXT_PRIMARY);
    b.tree().append(head, name.node());
    b.still(name.clone());
    let away = end(
        b,
        &trf("in {} h {} min", &[&23, &59]),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(head, away.node());
    b.still(away.clone());
    p.prayer = Some((name, away));
    // The day's six, the next one bright.
    let cells = b.tree().add(
        Layout::Stack(Stack::row().gap(0.0).align(Align::Start)),
        Props::default(),
    );
    b.tree().append(content, cells);
    let h24 = hour24();
    for (name, minute) in times.list() {
        let cell = b.tree().add(
            Layout::Stack(Stack::column().gap(space::SCALE[0]).align(Align::Center)),
            Props::flex(1.0),
        );
        b.tree().append(cells, cell);
        let colour = if name == next {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        };
        let n = Label::new(&cx, b.tree(), tr(name), Style::CAPTION, colour);
        b.tree().append(cell, n.node());
        b.still(n);
        let style = if name == next {
            Style::BODY_STRONG
        } else {
            Style::BODY
        };
        let t = Label::new(&cx, b.tree(), prayer::clock(minute, h24), style, colour);
        b.tree().append(cell, t.node());
        b.still(t);
    }
    let foot = Label::new(
        &cx,
        b.tree(),
        format!("{} \u{00b7} {}", place.name, tr(saved.prayer.name())),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(content, foot.node());
    b.still(foot);
    if times.estimated {
        hint(
            b,
            content,
            "Some of these times are estimated: the sun hardly goes down here at night.",
        );
    }
}

/// How far a city's clock is from ours, and its day when not ours.
fn gap_text(there: &world::There) -> String {
    let (way, h, m) = world::gap(there.ahead);
    let gap = match way {
        std::cmp::Ordering::Equal => tr("Same time").to_owned(),
        std::cmp::Ordering::Greater if m == 0 => trf("{} h ahead", &[&h]),
        std::cmp::Ordering::Greater => trf("{} h {} min ahead", &[&h, &m]),
        std::cmp::Ordering::Less if m == 0 => trf("{} h behind", &[&h]),
        std::cmp::Ordering::Less => trf("{} h {} min behind", &[&h, &m]),
    };
    match there.day {
        1 => format!("{} \u{00b7} {gap}", tr("Tomorrow")),
        -1 => format!("{} \u{00b7} {gap}", tr("Yesterday")),
        _ => gap,
    }
}

fn world_piece(b: &mut Builder, at: NodeId, saved: &widgets::Saved, p: &mut Pieces) {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "World clocks");
    if saved.cities.is_empty() {
        hint(
            b,
            content,
            "Choose cities in Settings \u{203a} Aesthetics \u{203a} Widgets.",
        );
        return;
    }
    for name in &saved.cities {
        let line = row(b.tree(), space::SCALE[3]);
        b.tree().append(content, line);
        let words = column(b.tree(), 0.0);
        b.tree().set_props(words, Props::flex(1.0));
        b.tree().append(line, words);
        let city = Value::new(&cx, b.tree(), tr(name), Style::BODY, TEXT_PRIMARY);
        b.tree().append(words, city.node());
        b.still(city);
        let gap = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY);
        b.tree().append(words, gap.node());
        b.still(gap.clone());
        let time = end(b, "00:00 PM", Style::TITLE, TEXT_PRIMARY);
        b.tree().append(line, time.node());
        b.still(time.clone());
        p.world.push((name.clone(), gap, time));
    }
}

fn focus_piece(b: &mut Builder, at: NodeId, p: &mut Pieces) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Focus timer and stopwatch");
    let line = row(b.tree(), space::SCALE[2]);
    b.tree().append(content, line);
    let words = column(b.tree(), 0.0);
    b.tree().set_props(words, Props::flex(1.0));
    b.tree().append(line, words);
    let phase = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY);
    b.tree().append(words, phase.node());
    b.still(phase.clone());
    let left = Value::new(&cx, b.tree(), "00:00", Style::TITLE, TEXT_PRIMARY);
    b.tree().append(words, left.node());
    b.still(left.clone());
    let go = Button::new(&cx, b.tree(), tr("Start"), Variant::Primary)?;
    go.on_invoke(|| {
        let shared = focus_shared();
        {
            let mut t = shared.timer();
            if t.running() {
                t.pause(island::now());
            } else {
                t.start(island::now());
            }
        }
        island::timer_changed();
        tick_now();
    });
    let skip = Button::new(&cx, b.tree(), tr("Skip"), Variant::Secondary)?;
    skip.on_invoke(|| {
        focus_shared().timer().skip(island::now());
        island::timer_changed();
        tick_now();
    });
    let reset = Button::new(&cx, b.tree(), tr("Reset"), Variant::Secondary)?;
    reset.on_invoke(|| {
        focus_shared().timer().stop();
        island::timer_changed();
        tick_now();
    });
    for button in [&go, &skip, &reset] {
        b.tree().append(line, button.node());
        b.live(button.clone());
    }
    let bar = ProgressBar::new(&cx, b.tree(), tr("Focus timer"), Some(0.0))?;
    b.tree().append(content, bar.node());
    b.live(bar.clone());
    // The stopwatch.
    let line = row(b.tree(), space::SCALE[2]);
    b.tree().append(content, line);
    let watch = grow(b, "00:00", Style::TITLE, TEXT_PRIMARY);
    b.tree().append(line, watch.node());
    b.still(watch.clone());
    let watch_go = Button::new(&cx, b.tree(), tr("Start"), Variant::Secondary)?;
    watch_go.on_invoke(|| {
        STOPWATCH.with(|w| w.borrow_mut().toggle(Instant::now()));
        tick_now();
    });
    let watch_reset = Button::new(&cx, b.tree(), tr("Reset"), Variant::Secondary)?;
    watch_reset.on_invoke(|| {
        STOPWATCH.with(|w| w.borrow_mut().reset());
        tick_now();
    });
    for button in [&watch_go, &watch_reset] {
        b.tree().append(line, button.node());
        b.live(button.clone());
    }
    p.focus = Some(FocusRows {
        phase,
        left,
        go,
        bar,
        watch,
        watch_go,
    });
    Ok(())
}

fn clipboard_piece(b: &mut Builder, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Clipboard history");
    let items = clipboard::list();
    if items.is_empty() {
        hint(b, content, "What you copy from now on shows here.");
        return Ok(());
    }
    for (i, text) in items.iter().enumerate().take(CLIPS) {
        let r = Press::new(&cx, b.tree(), &clipboard::preview(text, 200))?;
        b.tree().append(content, r.node());
        b.live(r.clone());
        let words = grow(b, &clipboard::preview(text, 60), Style::BODY, TEXT_PRIMARY);
        b.tree().append(r.content(), words.node());
        b.still(words);
        let forget = IconButton::new(&cx, b.tree(), Icon::X, tr("Forget this"), Variant::Ghost)?;
        forget.on_invoke(move || {
            clipboard::forget(i);
            tick_now();
        });
        b.tree().append(r.content(), forget.node());
        b.live(forget);
        r.on_invoke(move || {
            if clipboard::copy(i) {
                say("Copied");
            }
        });
    }
    let foot = row(b.tree(), 0.0);
    b.tree()
        .set_props(foot, Props::aligned(Align::End, Align::Center));
    b.tree().append(content, foot);
    let all = Button::new(&cx, b.tree(), tr("Forget all"), Variant::Secondary)?;
    all.on_invoke(|| {
        clipboard::clear();
        tick_now();
    });
    b.tree().append(foot, all.node());
    b.live(all);
    Ok(())
}

fn notes_piece(b: &mut Builder, at: NodeId, saved: &widgets::Saved, p: &mut Pieces) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Quick notes");
    // Typed and not yet written, the notes the panel holds win.
    let text = pieces()
        .and_then(|p| p.notes.as_ref().map(TextField::text))
        .filter(|_| NOTES.with(Cell::get) > 0)
        .unwrap_or_else(|| saved.notes.clone());
    let field = TextField::area(
        &cx,
        b.tree(),
        tr("Quick notes"),
        tr("Jot something down…"),
        4,
    )?;
    field.set_max(widgets::NOTES_MAX / 4);
    field.set_text(&text)?;
    full_width(b, field.node());
    field.on_change(|_| {
        let count = NOTES.with(|n| {
            n.set(n.get() + 1);
            n.get()
        });
        if let Some(ui) = Ui::current() {
            let _ = ui.after(NOTES_REST, move || {
                if NOTES.with(Cell::get) == count {
                    if let Some(open) = OPEN.with(|o| o.borrow().clone()) {
                        save_notes(&open);
                    }
                }
            });
        }
    });
    b.tree().append(content, field.node());
    b.live(field.clone());
    p.notes = Some(field);
    Ok(())
}

fn shelf_piece(b: &mut Builder, at: NodeId, saved: &widgets::Saved) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "File shelf");
    if saved.shelf.is_empty() {
        hint(
            b,
            content,
            "Drop files here; drag them out where they are wanted.",
        );
        return Ok(());
    }
    for (i, path) in saved.shelf.iter().enumerate() {
        // One on another computer: until it says that it isn't.
        let here = crate::there::any(path, rebuild);
        let r = Press::new(&cx, b.tree(), &shelf::name(path))?.draggable(here);
        b.tree().append(content, r.node());
        b.live(r.clone());
        let colour = if here { TEXT_PRIMARY } else { TEXT_SECONDARY };
        let name = grow(
            b,
            &clipboard::preview(&shelf::name(path), 40),
            Style::BODY,
            colour,
        );
        b.tree().append(r.content(), name.node());
        b.still(name);
        let off = IconButton::new(
            &cx,
            b.tree(),
            Icon::X,
            tr("Take off the shelf"),
            Variant::Ghost,
        )?;
        off.on_invoke(move || {
            let mut saved = widgets::current();
            if i < saved.shelf.len() {
                saved.shelf.remove(i);
            }
            widgets::save(&saved);
            rebuild();
        });
        b.tree().append(r.content(), off.node());
        b.live(off);
        if here {
            let (open_path, drag_path) = (path.clone(), path.clone());
            r.on_double(move || crate::report::open(&open_path));
            r.on_drag(move || {
                // The drag is Windows' own from here: going elsewhere does
                // not close the panel.
                DRAGGING.with(|d| d.set(shelf::drag(vec![drag_path.clone()])));
            });
        }
    }
    Ok(())
}

fn usb_piece(b: &mut Builder, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Eject drives");
    let Some(drives) = DRIVES.with(|d| d.borrow().clone()) else {
        hint(b, content, "Looking for drives…");
        return Ok(());
    };
    if drives.is_empty() {
        hint(b, content, "No drive to remove.");
        return Ok(());
    }
    for d in drives {
        let line = row(b.tree(), space::SCALE[3]);
        b.tree().append(content, line);
        let words = column(b.tree(), 0.0);
        b.tree().set_props(words, Props::flex(1.0));
        b.tree().append(line, words);
        let label = if d.label.is_empty() {
            tr("Drive").to_owned()
        } else {
            clipboard::preview(&d.label, 26)
        };
        let (t, _) = two_lines(
            b,
            words,
            &format!("{label} ({})", d.letter),
            &trf("{} free of {}", &[&usb::size(d.free), &usb::size(d.total)]),
        );
        let _ = t;
        let eject = Button::new(&cx, b.tree(), tr("Eject"), Variant::Secondary)?;
        let id = d.id.clone();
        eject.set_enabled(!EJECTING.with(|e| e.borrow().contains(&id)))?;
        let weak = eject.downgrade();
        eject.on_invoke(move || {
            let _ = weak.upgrade().map(|b| b.set_enabled(false));
            eject_drive(id.clone());
        });
        b.tree().append(line, eject.node());
        b.live(eject);
    }
    Ok(())
}

/// Ejects a drive on a thread: Windows writes what is still to be written
/// on it first, and asks every program about it.
fn eject_drive(id: String) {
    let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    EJECTING.with(|e| e.borrow_mut().push(id.clone()));
    let of = id.clone();
    let started = std::thread::Builder::new()
        .name("panel-eject".into())
        .spawn(move || {
            let done = usb::eject(&id);
            let then = poster.clone();
            poster.post(move || {
                EJECTING.with(|e| e.borrow_mut().retain(|x| *x != id));
                match done {
                    Ok(()) => say("Safe to remove"),
                    Err(usb::Refused::InUse) => say("In use: close what is open on it"),
                    Err(usb::Refused::Gone) => {}
                }
                read_drives(&then);
            });
        });
    if started.is_err() {
        EJECTING.with(|e| e.borrow_mut().retain(|x| *x != of));
    }
}

/// Hours and minutes as 0.1.0 wrote them.
fn hm(seconds: u64) -> String {
    let (h, m) = screen_time::hours_minutes(seconds);
    if h > 0 {
        trf("{} h {} min", &[&h, &m])
    } else {
        trf("{} min", &[&m])
    }
}

fn screen_piece(b: &mut Builder, at: NodeId, day: &screen_time::Day) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Screen time");
    let head = row(b.tree(), space::SCALE[2]);
    b.tree().append(content, head);
    let total = grow(b, &hm(day.total()), Style::TITLE, TEXT_PRIMARY);
    b.tree().append(head, total.node());
    b.still(total);
    let today = end(b, tr("Today"), Style::CAPTION, TEXT_SECONDARY);
    b.tree().append(head, today.node());
    b.still(today);
    let most = day.most_used();
    let Some(top) = most.first().map(|(_, s)| *s).filter(|s| *s > 0) else {
        hint(b, content, "Counting starts now.");
        return Ok(());
    };
    for (exe, seconds) in most.into_iter().take(5) {
        let line = row(b.tree(), space::SCALE[2]);
        b.tree().append(content, line);
        let name = grow(
            b,
            &clipboard::preview(&screen_time::title(exe), 24),
            Style::BODY,
            TEXT_PRIMARY,
        );
        b.tree().append(line, name.node());
        b.still(name);
        let time = end(b, &hm(seconds), Style::CAPTION, TEXT_SECONDARY);
        b.tree().append(line, time.node());
        b.still(time);
        let share = ProgressBar::new(
            &cx,
            b.tree(),
            &screen_time::title(exe),
            Some(seconds as f64 / top as f64),
        )?;
        b.tree().append(content, share.node());
        b.live(share);
    }
    Ok(())
}

/// Switches a tray icon on a thread (what else VANTA changes in Windows may
/// be waited for); `kept` has it as switched, and as it was again when
/// Windows kept it.
fn switch_tray(kept: &Rc<RefCell<Vec<tray_icons::Icon>>>, ids: Vec<String>, on: bool) {
    let mark = |kept: &RefCell<Vec<tray_icons::Icon>>, ids: &[String], on: bool| {
        if let Some(icon) = kept.borrow_mut().iter_mut().find(|i| i.ids == ids) {
            icon.shown = on;
        }
    };
    mark(kept, &ids, on);
    let Some(poster) = Ui::current().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("panel-tray".into())
        .spawn(move || {
            let done = tray_icons::show(&ids, on);
            poster.post(move || {
                super::changed::elsewhere();
                if done {
                    return;
                }
                let open = OPEN.with(|o| o.borrow().clone());
                if let Some(open) = open {
                    mark(&open.tray, &ids, !on);
                    rebuild();
                }
            });
        });
}

fn tray_piece(
    b: &mut Builder,
    at: NodeId,
    kept: &Rc<RefCell<Vec<tray_icons::Icon>>>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let icons = kept.borrow().clone();
    let content = card(b, at, "Hidden tray icons");
    if icons.is_empty() {
        hint(b, content, "No tray icons to show.");
        return Ok(());
    }
    for icon in icons.iter().take(TRAY) {
        let line = row(b.tree(), space::SCALE[3]);
        b.tree().append(content, line);
        let name = grow(
            b,
            &clipboard::preview(&icon.name, 34),
            Style::BODY,
            TEXT_PRIMARY,
        );
        b.tree().append(line, name.node());
        b.still(name);
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(icon.shown);
        toggle.set_name(&icon.name);
        let ids = icon.ids.clone();
        let kept = Rc::clone(kept);
        toggle.on_change(move |on| switch_tray(&kept, ids.clone(), on));
        b.tree().append(line, toggle.node());
        b.live(toggle);
    }
    let foot = Label::new(
        &cx,
        b.tree(),
        tr("On: kept out on the taskbar."),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(content, foot.node());
    b.still(foot);
    Ok(())
}

fn desks_piece(b: &mut Builder, at: NodeId, desks: &desktops::Desktops) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let content = card(b, at, "Virtual desktops");
    let line = row(b.tree(), space::SCALE[2]);
    b.tree().append(content, line);
    for (i, name) in desks.names.iter().enumerate().take(DESKS) {
        let variant = if i == desks.current {
            Variant::Primary
        } else {
            Variant::Secondary
        };
        let chip = Button::new(&cx, b.tree(), &(i + 1).to_string(), variant)?.describe(&if name
            .is_empty()
        {
            trf("Desktop {}", &[&(i + 1)])
        } else {
            name.clone()
        });
        if i != desks.current {
            chip.on_invoke(move || go_to_desktop(Some(i)));
        }
        b.tree().append(line, chip.node());
        b.live(chip);
    }
    let add = IconButton::new(
        &cx,
        b.tree(),
        Icon::Plus,
        tr("New desktop"),
        Variant::Secondary,
    )?;
    add.on_invoke(|| go_to_desktop(None));
    b.tree().append(line, add.node());
    b.live(add);
    Ok(())
}

/// Goes to desktop `i`, or makes a new one: the keys go to Windows from a
/// thread (each takes a moment) and the panel closes as the desktop
/// slides (0.1.0's).
fn go_to_desktop(i: Option<usize>) {
    let _ = std::thread::Builder::new()
        .name("desktops".into())
        .spawn(move || match i {
            Some(i) => {
                desktops::go(i);
            }
            None => {
                desktops::add();
            }
        });
    if let Some(ui) = Ui::current() {
        let _ = ui.after(Duration::ZERO, close);
    }
}

// ------------------------------------------------------------ Press

/// A row that is one button: what it holds in a row, a plate that shows
/// only under the pointer (`02` §5, a ghost button's). A double click and
/// a drag may mean something of their own (the shelf's files).
#[derive(Clone)]
struct Press(Rc<PressInner>);

struct PressInner {
    base: Base,
    content: NodeId,
    name: String,
    draggable: Cell<bool>,
    plate: RefCell<Option<Plate>>,
    on_invoke: Handler<()>,
    on_double: Handler<()>,
    on_drag: Handler<()>,
}

impl Press {
    fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str) -> Result<Self> {
        let node = tree.add(
            Layout::Padding(Insets::symmetric(space::SCALE[2], space::SCALE[1])),
            Props::default(),
        );
        let content = tree.add(
            Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::flex(1.0),
        );
        tree.append(node, content);
        Ok(Self(Rc::new(PressInner {
            base: Base::new(cx, node, radius::SM)?,
            content,
            name: name.to_owned(),
            draggable: Cell::new(false),
            plate: RefCell::default(),
            on_invoke: Handler::default(),
            on_double: Handler::default(),
            on_drag: Handler::default(),
        })))
    }

    fn draggable(self, on: bool) -> Self {
        self.0.draggable.set(on);
        self
    }

    fn content(&self) -> NodeId {
        self.0.content
    }

    fn on_invoke(&self, f: impl Fn() + 'static) {
        self.0.on_invoke.set(move |()| f());
    }

    fn on_double(&self, f: impl Fn() + 'static) {
        self.0.on_double.set(move |()| f());
    }

    fn on_drag(&self, f: impl Fn() + 'static) {
        self.0.on_drag.set(move |()| f());
    }
}

impl Widget for Press {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        let plate = Plate::new(
            &cx,
            &me.base.root,
            Look::new(radius::SM, CLEAR, None).flat(),
        )?;
        let holds = cx.container(&me.base.root)?;
        scene.show_holding(tree, me.base.node, &me.base.root, &holds)?;
        me.base.place(tree)?;
        *me.plate.borrow_mut() = Some(plate);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree).map(|_| ())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        map.insert(
            me.base.node,
            Interactive {
                focusable: true,
                draggable: me.draggable.get(),
                ..me.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let hover = |on: bool| -> Result<()> {
            match me.plate.borrow().as_ref() {
                Some(p) => p.hover(on, true),
                None => Ok(()),
            }
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, _) if n == me.base.node => {
                me.on_invoke.call(());
                Ok(true)
            }
            Event::Down(n, _, 2) if n == me.base.node => {
                me.on_double.call(());
                Ok(true)
            }
            Event::DragStart(n) if n == me.base.node => {
                me.on_drag.call(());
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        out.push(Access::new(me.base.node, Role::Button, me.name.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radio_this_pc_has_not_gets_no_row() {
        use radios::{Kind, Radios};
        let mut now = Radios::default();
        assert_eq!(rows_of(now), [Kind::WiFi, Kind::Bluetooth], "not asked yet");
        now.known = true;
        assert!(rows_of(now).is_empty());
        now.bluetooth = Some(false);
        assert_eq!(rows_of(now), [Kind::Bluetooth]);
    }

    #[test]
    fn it_stands_at_the_far_edge_inside_the_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let r = place(work, WIDTH, 1.25, false);
        assert_eq!((r.right, r.top, r.bottom), (1920 - 15, 15, 1032 - 15));
        assert_eq!(r.right - r.left, 500);
        let r = place(work, WIDTH, 1.25, true);
        assert_eq!(r.left, 15, "right to left: the left edge");
    }
}
