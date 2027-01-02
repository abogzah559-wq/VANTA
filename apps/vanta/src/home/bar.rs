//! The VANTA bar (`04` S1.1): on each screen, in the Windows taskbar's
//! place, while it is on (Aesthetics → Taskbar → "VANTA bar"; saved as
//! `vanta_bar`).
//!
//! Turning it on hides Windows' taskbar ([`vanta_shell::taskbar`]: invisible
//! and click-through, auto-hide on through the ledger) with the guard
//! holding it first, so that the taskbar comes back if VANTA dies
//! ([`crate::guarded`]); then a bar is made on each screen, as deep as
//! Windows' taskbar was there, and registered as an AppBar along the
//! bottom so maximised windows end at it ([`vanta_shell::appbar`]).
//! Turning it off takes the bars away and gives the taskbar back. Off,
//! Windows' taskbar is never touched.
//!
//! Hiding and giving back run in order on a thread of their own (the
//! guard may take a moment to start; Explorer may be slow to answer); the
//! bars are made and taken away on the UI thread. What a bar shows comes
//! with S1.2 to S1.8: so far its glass and the apps ([`super::bar_apps`]).
//!
//! What Windows changes under the bars (`04` S1.11), as Muelle 0.1.34's
//! dock follows it (`apps/dock/src/app/events.rs`): when Explorer starts
//! again (`TaskbarCreated`) its new taskbar is hidden again and the bars
//! are made again, its AppBars and its tray being new; when Windows wakes
//! or a display changes, the taskbar is hidden again if Explorer showed
//! it, and the bars are made again when the screens are not those they
//! were made for (a display plugged in or out, another resolution or
//! scale, a remote session).
//!
//! `#![allow(unsafe_code)]`: the screens are listed through Win32 calls
//! with no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::bar_layout::{self, Layout, Part, Zone};
use vanta_core::bar_look::{BarLook, Hide};
use vanta_core::guard::Held;
use vanta_shell::appbar::{AppBar, Edge, ABN_FULLSCREENAPP, ABN_POSCHANGED};
use vanta_shell::grouping::{self, Pin};
use vanta_shell::tasks::{Model, Watcher};
use vanta_shell::{order, pins, taskbar};
use vanta_ui::glass::{Backdrop, Plate};
use vanta_ui::layout::{
    Align, Axis, Insets, Justify, Leaf, NodeId, Props, Rect, Size, Stack, Tree,
};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::tokens::motion::MOVE;
use vanta_ui::tokens::{Theme, LINE_SUBTLE};
use vanta_ui::ui::{Poster, Ui};
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::choice::{Toggle, WeakToggle};
use vanta_ui::widgets::Widget;
use vanta_ui::{WeakWindow, Window};
use windows::core::{Interface, BOOL};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, HDC, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, RegisterWindowMessageW, MSGFLT_ALLOW, PBT_APMRESUMEAUTOMATIC,
    WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE,
    WM_POWERBROADCAST, WM_RBUTTONDOWN,
};
use windows::UI::Composition::SpriteVisual;
use windows_numerics::{Vector2, Vector3};

/// VANTA is ending: the thread hides nothing more.
static ENDING: AtomicBool = AtomicBool::new(false);

/// The bar is asked for, as the thread that hides Windows' taskbar sees it.
static WANTED: AtomicBool = AtomicBool::new(false);
/// How often the bar was turned on, for the thread to know the newest.
static ASKED: AtomicU64 = AtomicU64::new(0);

/// The message a bar's AppBar notifications come in.
const APPBAR_CALLBACK: u32 = WM_APP + 0x51;

/// The pointer left the window (it asks for this as it moves in).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Muelle's wait for Explorer to settle before its taskbar is hidden
/// again (`TASKBAR_DELAY_MS`), and how many times it is tried at most
/// while Explorer starts (`TASKBAR_MAX_ATTEMPTS`).
const RETAKE_DELAY: Duration = Duration::from_millis(600);
const RETAKE_TRIES: u8 = 50;
/// Tries at hiding it the first time while Explorer has none yet (a minute:
/// at sign-in VANTA may be there first), and at a guard that does not start.
const TAKE_TRIES: u8 = 100;
const GUARD_TRIES: u8 = 3;
/// Tries at making the bars before Windows' taskbar comes back instead, and
/// the wait between two while there is no screen to make one on.
const MAKE_TRIES: u8 = 10;
const NO_SCREEN: Duration = Duration::from_secs(2);
/// When a screen's taskbar is looked for once more after a display change.
const LATE_TASKBAR: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
/// Muelle's wait for a burst of display changes to end
/// (`REFRESH_DELAY_MS`).
const DISPLAYS_DELAY: Duration = Duration::from_millis(120);

/// By when an island that moves is where it goes ([`MOVE`]).
const MOVED: Duration = Duration::from_millis(800);

/// Windows 11's taskbar, DIPs: a bar's depth on a screen whose taskbar
/// could not be measured.
const DEPTH: f32 = 48.0;

/// The pins the bar starts with, read on the bar's thread: VANTA's own,
/// or Windows' (read this once: `true`), and what is known of each.
type Pins = Option<(Vec<String>, bool, Vec<Pin>)>;

/// Where VANTA keeps the bar's pins.
fn pins_file(dir: &std::path::Path) -> PathBuf {
    dir.join("bar-pins.json")
}

/// What the bar's thread does, in order.
enum Job {
    /// Hide Windows' taskbar, the guard holding it first; the number of
    /// times the bar was asked for by then.
    Take(Poster, u64),
    /// Give it back; the guard lets it go.
    Give(Poster),
    /// Hide it again: Explorer showed it, or a new one (`04` S1.11).
    Again(Poster),
    /// Put these icons of the notification area out on it, for the bar.
    IconsOut(Poster, Vec<u64>),
    /// And back where they were.
    IconsBack,
}

/// One screen's bar.
struct Screen {
    window: Window,
    /// What it shows over its glass: the apps.
    view: View,
    /// Its glass: one piece, or an island a zone.
    pieces: Vec<Piece>,
    /// Where they show now (tests).
    shown: Rc<RefCell<Vec<Rect>>>,
    appbar: Rc<RefCell<Option<AppBar>>>,
    /// Its hiding, unless the look keeps it shown (`04` S1.8).
    hider: Option<super::bar_hide::Hider>,
}

/// A piece of a bar's glass, and the hairline along its inner side.
#[derive(Clone)]
struct Piece {
    plate: Plate,
    /// The theme behind it, when "also on the bar" is on (`04` S6).
    theme: Rc<super::theme::Backing>,
    line: SpriteVisual,
    /// An island's glass and hairline, which slide with what
    /// its zone holds; none for the one piece the window's size.
    slides: Option<(Animated, Animated)>,
    /// Where it was last placed; none while it shows nothing.
    at: Rc<Cell<Option<Rect>>>,
}

impl Drop for Screen {
    /// Its strip goes before its window: Windows knows the AppBar by it.
    /// It takes no more dropped files first: OLE lets its window go.
    fn drop(&mut self) {
        if let Some(hwnd) = self.window.hwnd() {
            super::bar_drop::refuse(hwnd);
        }
        // Taking the strip back waits for Explorer: nothing is held then.
        let strip = self.appbar.borrow_mut().take();
        drop(strip);
    }
}

/// A bar's glass: one piece the size of its window, or an island round each
/// zone that shows something ([`Layout::islands`]), the window's only parts;
/// full width, the glass's edge lies past the screen's edge and the
/// hairline runs along the inner side.
struct Glass {
    node: NodeId,
    pieces: Vec<Piece>,
    /// Each zone's node and what it holds (the islands').
    zones: Vec<(NodeId, NodeId)>,
    layout: Layout,
    ui: Weak<Ui>,
    window: WeakWindow,
    /// Counts the times the islands moved: the window keeps where they
    /// were until the last has ended.
    moves: Rc<Cell<u32>>,
    scale: f32,
    /// Where the pieces show, as last placed.
    shown: Rc<RefCell<Vec<Rect>>>,
}

impl Widget for Glass {
    fn node(&self) -> NodeId {
        self.node
    }

    fn show(&self, tree: &Tree, _: &mut Scene) -> windows::core::Result<()> {
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> windows::core::Result<()> {
        let Some(ui) = self.ui.upgrade() else {
            return Ok(());
        };
        // In the window: the plates are in its root.
        let whole = tree.absolute(self.node);
        let frames: Vec<Option<Rect>> = if self.zones.is_empty() {
            vec![Some(whole)]
        } else {
            self.zones
                .iter()
                .map(|&(zone, holds)| (tree.frame(holds).w > 0.0).then(|| tree.absolute(zone)))
                .collect()
        };
        let px = 1.0 / self.scale;
        let was = self
            .shown
            .replace(frames.iter().flatten().copied().collect());
        if !self.zones.is_empty() {
            self.cut(&ui, whole, was)?;
        }
        for (piece, frame) in self.pieces.iter().zip(frames) {
            let Some(r) = frame else {
                piece.at.set(None);
                piece.plate.set_size(&ui, 0.0, 0.0)?;
                piece.line.SetSize(Vector2 { X: 0.0, Y: 0.0 })?;
                if let Some((glass, line)) = &piece.slides {
                    glass.size(Vector2 { X: 0.0, Y: 0.0 }, None)?;
                    line.size(Vector2 { X: 0.0, Y: 0.0 }, None)?;
                }
                continue;
            };
            // An island moves as its zone's elements do; one that comes
            // shows where it is.
            let spring = piece
                .at
                .replace(Some(r))
                .filter(|&was| was != r)
                .map(|_| MOVE);
            piece.plate.set_scale(&ui, self.scale)?;
            let (x, y, w, h, line) = if !self.zones.is_empty() {
                let (x, y, w, h) = self.layout.island((r.x, r.w), whole.w, r.h);
                (x, r.y + y, w, h, 0.0)
            } else if self.layout.floating {
                (r.x, r.y, r.w, r.h, 0.0)
            } else {
                // Past the window's sides and its long edges.
                (r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0, r.w)
            };
            piece.plate.set_size(&ui, w, h)?;
            piece.theme.set_sizes(&[(w, h)])?;
            let (at, size) = (Vector3 { X: x, Y: y, Z: 0.0 }, Vector2 { X: w, Y: h });
            let line_at = Vector3 {
                X: r.x,
                Y: if self.layout.top { r.y + r.h - px } else { r.y },
                Z: 0.0,
            };
            let line_size = Vector2 { X: line, Y: px };
            match &piece.slides {
                Some((glass, hairline)) => {
                    glass.offset(at, spring)?;
                    glass.size(size, spring)?;
                    hairline.offset(line_at, spring)?;
                    hairline.size(line_size, spring)?;
                }
                None => {
                    piece.plate.visual().SetOffset(at)?;
                    piece.line.SetOffset(line_at)?;
                    piece.line.SetSize(line_size)?;
                }
            }
        }
        Ok(())
    }
}

impl Glass {
    /// The window is where its islands are, `was` where they were: between
    /// them the pointer reaches what is under it. While they move it is in
    /// both places.
    fn cut(&self, ui: &Ui, whole: Rect, was: Vec<Rect>) -> windows::core::Result<()> {
        let Some(window) = self.window.upgrade() else {
            return Ok(());
        };
        let scale = self.scale;
        let deep = (whole.h * scale).ceil() as i32;
        let parts = move |frames: &[Rect]| -> Vec<RECT> {
            let part = |r: &Rect| RECT {
                left: (r.x * scale).floor() as i32,
                top: 0,
                right: ((r.x + r.w) * scale).ceil() as i32,
                bottom: deep,
            };
            frames.iter().map(part).collect()
        };
        let now = parts(&self.shown.borrow());
        let old = parts(&was);
        if old == now || old.is_empty() {
            if self.moves.get() == 0 {
                window.show_parts(Some(now));
            }
            return Ok(());
        }
        let turn = self.moves.get() + 1;
        self.moves.set(turn);
        window.show_parts(Some([old, now].concat()));
        let (moves, shown) = (Rc::clone(&self.moves), Rc::clone(&self.shown));
        let window = self.window.clone();
        ui.after(MOVED, move || {
            if moves.get() == turn {
                moves.set(0);
                if let Some(window) = window.upgrade() {
                    window.show_parts(Some(parts(&shown.borrow())));
                }
            }
        })
    }
}

#[derive(Default)]
struct State {
    /// On, as the user last asked.
    wanted: bool,
    /// Windows' taskbar is hidden (as the thread last said).
    taken: bool,
    /// The bars shown.
    screens: Vec<Screen>,
    /// The open apps and their windows, while the bars are shown (`04`
    /// S1.2): what the bars will show, kept by Windows' events.
    tasks: Option<Watcher>,
    /// Where Windows' taskbars were before they were hidden: how deep each
    /// screen's bar is.
    places: Vec<Place>,
    jobs: Option<Sender<Job>>,
    /// The thread that does them.
    thread: Option<JoinHandle<()>>,
    ui: Option<Rc<Ui>>,
    /// From Windows' taskbar hidden to the bars shown, the last time
    /// (`04` S1's budget: the first paint within 150 ms).
    painted: Option<Duration>,
    /// The switches that turn it on or off: each follows it.
    switches: Vec<WeakToggle>,
    /// Told when nothing of the bar is left: the UI may go.
    settled: Option<Rc<dyn Fn()>>,
    /// How the bars were laid out when they were made.
    layout: Layout,
    /// What of the UI's look they were built with.
    worn: Option<Worn>,
    /// The screens they were made for: each one's rectangle and scale.
    made_for: Vec<(RECT, u32)>,
    /// What Windows changed under them (`04` S1.11).
    again: Again,
}

/// Where one of Windows' taskbars was, and its screen's dots per inch then.
type Place = (RECT, u32);

/// What the bars' colours come from beside their own look: Windows' mode,
/// its contrast and transparency, and the accent.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Worn {
    theme: Theme,
    glass: vanta_ui::glass::State,
    accent: vanta_ui::tokens::Color,
}

fn worn(ui: &Ui) -> Option<Worn> {
    Some(Worn {
        theme: system_theme(),
        glass: ui.glass().ok()?.state(),
        accent: ui.accent(),
    })
}

/// What Windows changed under the bars, not yet followed.
#[derive(Default)]
struct Again {
    /// A try at hiding the taskbar again is waiting.
    waiting: bool,
    /// Tries since it was last hidden.
    tries: u8,
    /// Explorer started again: the bars are made again once its taskbar
    /// is hidden.
    remake: bool,
    /// A look at the screens is waiting.
    screens: bool,
    /// Times in a row the bars could not be made.
    unmade: u8,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    /// The bars were last styled over a theme.
    static THEMED: Cell<bool> = const { Cell::new(false) };
}

/// The bars' mode: dark over a theme, else as their look reads.
fn bar_theme(look: &BarLook, themed: bool) -> Theme {
    if themed {
        Theme::Dark
    } else {
        super::bar_parts::theme(look, system_theme(), super::bar_ground::under(look))
    }
}

/// A bar's theme came, went or changed: the bars are styled again when
/// one came or went (their mode, their layers, their glass).
fn themed(look: Option<&vanta_core::theme::Look>) {
    if look.is_some() == THEMED.with(Cell::get) {
        return;
    }
    let poster = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.ui.clone()));
    if let Some(Ok(poster)) = poster.map(|ui| ui.poster()) {
        poster.post_quiet(restyle);
    }
}

/// The accent of the theme behind the bars, if one shows.
fn theme_accent(pieces: &[Piece]) -> Option<vanta_ui::tokens::Color> {
    pieces.iter().find_map(|p| p.theme.look()).map(|l| {
        vanta_ui::tokens::Color::rgb(u32::from_be_bytes([
            0,
            l.accent[0],
            l.accent[1],
            l.accent[2],
        ]))
    })
}

/// Whether the bar is on (as last asked).
pub fn on() -> bool {
    STATE.with(|s| s.borrow().wanted)
}

/// The open apps and their windows, while the bars are shown.
pub fn tasks() -> Option<Model> {
    STATE.with(|s| s.borrow().tasks.as_ref().map(Watcher::model))
}

/// How many times the bar's windows were listed since it was shown.
pub fn task_reads() -> Option<u64> {
    STATE.with(|s| s.borrow().tasks.as_ref().map(Watcher::reads))
}

/// Whether anything of the bar is still there: it keeps the UI.
pub fn holds_ui() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.wanted || s.taken || !s.screens.is_empty()
    })
}

/// Bars shown now, one a screen.
pub fn screens() -> usize {
    STATE.with(|s| s.borrow().screens.len())
}

/// Each bar's window (tests: where they are).
pub fn windows() -> Vec<Window> {
    STATE.with(|s| {
        s.borrow()
            .screens
            .iter()
            .map(|s| s.window.clone())
            .collect()
    })
}

/// Where the glass of the bar in `window` shows: the whole bar, or each
/// island (tests).
pub fn glass(window: &Window) -> Vec<Rect> {
    STATE.with(|s| {
        s.borrow()
            .screens
            .iter()
            .find(|s| s.window.hwnd() == window.hwnd())
            .map(|s| s.shown.borrow().clone())
            .unwrap_or_default()
    })
}

/// A hidden bar comes out while an app asks for attention, and hides again
/// once none does (`04` S1.8; Muelle's dock does so).
fn attention(model: &Model) {
    let asking = model.windows().any(|w| w.flashing && !w.elsewhere);
    let hiders: Vec<_> = STATE.with(|s| {
        s.borrow()
            .screens
            .iter()
            .filter_map(|s| s.hider.clone())
            .collect()
    });
    for h in hiders {
        h.set_asking(asking);
    }
}

/// Each screen's bar hidden or not, while the look hides them (tests).
pub fn hidden() -> Vec<bool> {
    STATE.with(|s| {
        s.borrow()
            .screens
            .iter()
            .filter_map(|s| s.hider.as_ref().map(super::bar_hide::Hider::hidden))
            .collect()
    })
}

/// Whether the bars are at the screens' top (`04` S1.7).
pub fn at_top() -> bool {
    STATE.with(|s| s.try_borrow().is_ok_and(|s| s.layout.top))
}

/// Whether Windows' taskbar is hidden, as the bar's thread last said.
pub fn taken() -> bool {
    STATE.with(|s| s.borrow().taken)
}

/// How long after Windows' taskbar was hidden the bars were shown, the
/// last time they were made.
pub fn painted_after() -> Option<Duration> {
    STATE.with(|s| s.borrow().painted)
}

/// `f` runs when nothing of the bar is left (see [`holds_ui`]).
pub fn on_settle(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().settled = Some(Rc::new(f)));
}

/// `toggle` shows the bar on or off from now on, wherever it is turned
/// on or off (the Overview's strip, the Aesthetics page, the panic
/// hotkey).
pub fn follow(toggle: &Toggle) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.switches.retain(|t| t.upgrade().is_some());
        s.switches.push(toggle.downgrade());
    });
}

/// Every switch shows the bar as it is now asked to be.
fn sync() {
    let (on, switches) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.switches.retain(|t| t.upgrade().is_some());
        let live: Vec<Toggle> = s.switches.iter().filter_map(WeakToggle::upgrade).collect();
        (s.wanted, live)
    });
    for t in switches {
        if let Err(e) = t.set_on(on) {
            crate::log::error("bar", &e);
        }
    }
    // The taskbar's extras are the bar's while it is on.
    super::extras::bar_changed();
    super::aesthetics_off::follow();
    tell_edit();
}

fn data_dir() -> Option<PathBuf> {
    vanta_core::paths::data_dir()
}

/// Turns the bar on or off on `ui`'s thread.
pub fn set(ui: &Rc<Ui>, on: bool) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.wanted == on {
            return false;
        }
        s.wanted = on;
        WANTED.store(on, Ordering::Relaxed);
        s.again.unmade = 0;
        s.ui = Some(Rc::clone(ui));
        if on && !s.taken {
            s.places = places_now();
        }
        true
    });
    if changed && !on {
        stop_parts();
    }
    let _gone = STATE.with(|s| {
        if !changed {
            return None;
        }
        let mut s = s.borrow_mut();
        // The taskbar comes back on the thread.
        let gone = (!on).then(|| leave(&mut s));
        if let Ok(poster) = ui.poster() {
            let job = if on {
                Job::Take(poster, ASKED.fetch_add(1, Ordering::Relaxed) + 1)
            } else {
                Job::Give(poster)
            };
            send(&mut s, job);
        }
        gone
    });
    // The bars go at once, their strips with them.
    sync();
    if !on {
        edit(false);
    }
}

/// Puts `job` on the bar's thread, started the first time.
fn send(s: &mut State, job: Job) {
    let job = match &s.jobs {
        Some(jobs) => match jobs.send(job) {
            Ok(()) => return,
            Err(failed) => failed.0,
        },
        None => job,
    };
    let (jobs, queue) = channel::<Job>();
    let started = std::thread::Builder::new()
        .name("vanta-bar".into())
        .spawn(move || {
            for job in queue {
                run(job);
            }
        });
    match started {
        Ok(thread) => {
            let _ = jobs.send(job);
            s.jobs = Some(jobs);
            s.thread = Some(thread);
        }
        Err(e) => crate::log::error("bar", &e),
    }
}

/// What came of a try at hiding Windows' taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    Taken,
    Refused,
    /// Explorer has no taskbar yet.
    NoTaskbar,
    /// The guard did not start.
    NoGuard,
}

/// Windows' taskbar puts out the icons `ids`, which it keeps behind its
/// arrow, for the bar to show them; none: those put out go back.
pub(super) fn show_icons(ids: Option<Vec<u64>>) {
    STATE.with(|s| {
        // Told while the bars change: the next word of the tray asks again.
        let Ok(mut s) = s.try_borrow_mut() else {
            return;
        };
        let Some(poster) = s.ui.as_ref().and_then(|ui| ui.poster().ok()) else {
            return;
        };
        if s.taken {
            let job = match ids {
                Some(ids) => Job::IconsOut(poster, ids),
                None => Job::IconsBack,
            };
            send(&mut s, job);
        }
    });
}

/// Tries until the taskbar is hidden, for as long as what is missing may
/// still come and `wait` (between two tries) says to go on.
fn take_patiently(mut take: impl FnMut() -> Take, mut wait: impl FnMut() -> bool) -> bool {
    let (mut absent, mut unguarded) = (0, 0);
    loop {
        match take() {
            Take::Taken => return true,
            Take::Refused => return false,
            Take::NoTaskbar => absent += 1,
            Take::NoGuard => unguarded += 1,
        }
        if absent >= TAKE_TRIES || unguarded >= GUARD_TRIES || !wait() {
            return false;
        }
    }
}

/// Whether the bar asked for as the `asked`th is still wanted: not turned
/// off since (nor off and on again: that is another's to do), and VANTA is
/// not ending.
fn still_wanted(asked: u64) -> bool {
    WANTED.load(Ordering::Relaxed)
        && !ENDING.load(Ordering::Relaxed)
        && ASKED.load(Ordering::Relaxed) == asked
}

/// A job, on the bar's thread.
fn run(job: Job) {
    let Some(dir) = data_dir() else {
        return;
    };
    let guard = crate::guarded::get();
    match job {
        Job::Take(poster, asked) => {
            let take = || {
                let held = match guard {
                    Some(g) => g.hold(Held::Taskbar),
                    None => Err("no guard".to_owned()),
                };
                match held {
                    Err(why) => {
                        crate::log::error("bar", &format!("the guard did not start: {why}"));
                        Take::NoGuard
                    }
                    Ok(()) if !still_wanted(asked) => Take::Refused,
                    Ok(()) if taskbar::take_over(&dir) => Take::Taken,
                    Ok(()) if taskbar::is_there() => Take::Refused,
                    Ok(()) => Take::NoTaskbar,
                }
            };
            let taken = take_patiently(take, || {
                std::thread::sleep(RETAKE_DELAY);
                still_wanted(asked)
            });
            // The pins: VANTA's own, or the first time Windows' (`04`
            // S1.3: read once, then VANTA's).
            let pins: Pins = taken
                .then(|| {
                    let _com = super::overview::icons::Com::new();
                    let (pins, fresh) = order::load(&pins_file(&dir))
                        .map(|p| (p, false))
                        .or_else(|| pins::taskbar_pins_if_readable().map(|p| (p, true)))?;
                    let known = grouping::read(&pins);
                    Some((pins, fresh, known))
                })
                .flatten();
            if !taken {
                // Whatever was done is undone: nothing is held then.
                taskbar::give_back(&dir);
                if let Some(g) = guard {
                    let _ = g.release(&Held::Taskbar);
                }
                crate::log::error("bar", &"Windows' taskbar could not be hidden");
                if still_wanted(asked) {
                    // The switch turns itself off: the user is told why.
                    say_not_on();
                }
            }
            let at = Instant::now();
            poster.post(move || told(taken, Some(asked), at, pins));
        }
        Job::Again(poster) => {
            let taken = !ENDING.load(Ordering::Relaxed) && taskbar::take_over(&dir);
            poster.post(move || retaken(taken));
        }
        Job::IconsOut(poster, ids) => {
            // Given back meanwhile: they are not wanted out any more.
            if WANTED.load(Ordering::Relaxed) && !ENDING.load(Ordering::Relaxed) {
                taskbar::icons_out(&dir, &ids);
                poster.post(super::bar_system::icons_out);
            }
        }
        Job::IconsBack => {
            taskbar::icons_back(&dir);
        }
        Job::Give(poster) => {
            let back = taskbar::give_back(&dir);
            if !back {
                crate::log::error("bar", &"Windows' taskbar was not given back whole");
            }
            if let Some(g) = guard {
                if let Err(why) = g.release(&Held::Taskbar) {
                    crate::log::error("bar", &why);
                }
            }
            let at = Instant::now();
            poster.post(move || told(false, None, at, None));
        }
    }
}

fn say_not_on() {
    super::toasts::say(
        crate::i18n::tr("The VANTA bar could not be turned on"),
        crate::i18n::tr("Windows' taskbar is as it was."),
    );
}

/// The thread did a job (hiding the taskbar, `asked` as that one), done `at`: the
/// taskbar is hidden (`taken`) or not; the bar's `pins` read. When it could
/// not be hidden the bar is off for this run; the setting stays.
fn told(taken: bool, asked: Option<u64>, at: Instant, pins: Pins) {
    let (failed, settled) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.taken = taken;
        // One asked for before it was turned off and on again says nothing
        // of the newer.
        let newest = asked == Some(ASKED.load(Ordering::Relaxed));
        let failed = newest && !taken && s.wanted;
        if failed {
            s.wanted = false;
            WANTED.store(false, Ordering::Relaxed);
        }
        let gone = !s.wanted && !s.taken && s.screens.is_empty();
        if gone {
            // The UI is the app's again, to let go when nothing shows.
            s.ui = None;
        }
        (failed, gone.then(|| s.settled.clone()).flatten())
    });
    if failed {
        sync();
    }
    if let Some(f) = settled {
        f();
    }
    let wanted = STATE.with(|s| {
        let s = s.borrow();
        (taken && s.wanted && s.screens.is_empty())
            .then(|| s.ui.clone())
            .flatten()
            .map(|ui| (ui, s.places.clone()))
    });
    let Some((ui, places)) = wanted else {
        return;
    };
    let (pins, fresh, known) = pins.unwrap_or_default();
    super::bar_apps::start(
        data_dir().map(|d| pins_file(&d)),
        pins,
        known,
        fresh,
        ui.poster().ok(),
    );
    if make(&ui, &places) {
        let painted = at.elapsed();
        STATE.with(|s| s.borrow_mut().painted = Some(painted));
        crate::log::info(&format!(
            "bar: shown {} ms after Windows' taskbar went",
            painted.as_millis()
        ));
        look_again();
    }
    let tasks = match Watcher::start() {
        Ok(tasks) => {
            // Apps' progress bars and overlay icons come to the bar while
            // Windows' taskbar is hidden.
            if !tasks.take_taskband() {
                crate::log::error("bar", &"apps' taskbar calls stay with Explorer");
            }
            super::bar_apps::update(&tasks.model());
            super::bar_flight::sync(&tasks.model());
            tasks.on_change(|model| {
                super::bar_full::check();
                super::bar_apps::update(model);
                super::bar_system::front_changed(model);
                attention(model);
                super::bar_flight::sync(model);
            });
            tasks.on_language(super::bar_system::language_changed);
            // Its minimise effect (`04` S1.9).
            tasks.on_pressed(super::bar_flight::pressed);
            tasks.on_minimizing(super::bar_flight::minimizing);
            tasks.on_moving(super::bar_flight::moving);
            tasks.on_moved(super::bar_flight::note);
            Some(tasks)
        }
        Err(e) => {
            crate::log::error("bar", &e);
            None
        }
    };
    STATE.with(|s| s.borrow_mut().tasks = tasks);
    // The window in front when the bars came: they were made before
    // anything told of it.
    super::bar_hide::check_front();
}

/// Every screen's whole rectangle (physical pixels), the main one first:
/// Windows lists them in an order of its own.
pub(crate) fn monitors() -> Vec<(HMONITOR, RECT)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the vector `monitors` passed, alive through the
        // enumeration.
        let found = unsafe { &mut *(data.0 as *mut Vec<(HMONITOR, RECT)>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a monitor Windows handed us; `info` is ours, its size set.
        if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
            found.push((m, info.rcMonitor));
        }
        true.into()
    }
    let mut found: Vec<(HMONITOR, RECT)> = Vec::new();
    // SAFETY: the callback writes only into `found`, which outlives the call.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize));
    }
    main_first(&mut found);
    found
}

/// The main screen before the others, which keep their order.
fn main_first<T>(screens: &mut [(T, RECT)]) {
    screens.sort_by_key(|(_, r)| !is_main(*r));
}

/// How deep the bar on `screen` is: with Windows' height (the look's
/// default) as Windows' taskbar there was, or [`DEPTH`] at the screen's
/// scale; otherwise the look's height at the screen's scale.
fn depth(monitor: HMONITOR, screen: RECT, places: &[Place]) -> i32 {
    let height = f32::from(super::bar_parts::current().height);
    if height != DEPTH {
        return (height * monitor_scale(monitor)).round() as i32;
    }
    taskbar_depth(screen, monitor_dpi(monitor), places)
        .unwrap_or_else(|| (DEPTH * monitor_scale(monitor)).round() as i32)
}

/// How deep Windows' taskbar on `screen` was, at the scale it has now
/// (`dpi`): at another its pixels say nothing.
fn taskbar_depth(screen: RECT, dpi: u32, places: &[Place]) -> Option<i32> {
    let (p, _) = places.iter().find(|(p, then)| {
        let (x, y) = ((p.left + p.right) / 2, (p.top + p.bottom) / 2);
        *then == dpi
            && (screen.left..screen.right).contains(&x)
            && (screen.top - (p.bottom - p.top)..screen.bottom + (p.bottom - p.top)).contains(&y)
    })?;
    Some((p.bottom - p.top).min(p.right - p.left)).filter(|&deep| deep > 0)
}

/// Where Windows' taskbars are now, each with its screen's scale.
fn places_now() -> Vec<Place> {
    taskbar::places()
        .into_iter()
        .map(|r| {
            // SAFETY: a plain query on a rectangle of ours.
            let monitor = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
            (r, monitor_dpi(monitor))
        })
        .collect()
}

/// `monitor`'s scale: its pixels to a DIP.
pub(crate) fn monitor_scale(monitor: HMONITOR) -> f32 {
    monitor_dpi(monitor) as f32 / 96.0
}

/// `monitor`'s dots per inch, as apps aware of each screen's scale see it.
fn monitor_dpi(monitor: HMONITOR) -> u32 {
    let (mut x, mut y) = (96, 96);
    // SAFETY: a monitor Windows listed; `x` and `y` are ours.
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    y
}

/// The screens now: each one's rectangle and scale.
fn screens_now() -> Vec<(RECT, u32)> {
    monitors()
        .into_iter()
        .map(|(m, r)| (r, monitor_dpi(m)))
        .collect()
}

/// Windows' own mode, which its taskbar follows ("Choose your default
/// Windows mode"), not the apps' one; or its contrast theme's.
pub fn system_theme() -> Theme {
    if let Some(theme) = vanta_ui::glass::contrast_theme() {
        return theme;
    }
    let light = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
        .is_ok_and(|v| v != 0);
    if light {
        Theme::Light
    } else {
        Theme::Dark
    }
}

/// Which way the bars run: the saved one's answer while there are none.
/// Not the language's, as the windows of VANTA itself ([`super::direction`]).
pub fn direction() -> vanta_ui::layout::Direction {
    let way = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        (!s.screens.is_empty()).then_some(s.layout.way)
    });
    way.unwrap_or_else(|| saved_layout().way).direction()
}

/// How the bar is laid out, as saved (Aesthetics → Taskbar).
fn saved_layout() -> Layout {
    data_dir().map_or_else(Layout::default, |dir| {
        Layout::from_settings(&vanta_core::settings::load_settings(&dir))
    })
}

/// The strip `thickness` pixels deep along `edge` of `screen` that a bar
/// keeps for itself.
fn strip(edge: Edge, screen: RECT, thickness: i32) -> RECT {
    match edge {
        Edge::Top => RECT {
            bottom: screen.top + thickness,
            ..screen
        },
        _ => RECT {
            top: screen.bottom - thickness,
            ..screen
        },
    }
}

/// The bar's window in the strip it keeps along `edge`: `inset` from the
/// screen's edge and sides (floating), the rest of the strip.
fn bar_window(edge: Edge, strip: RECT, inset: i32) -> RECT {
    let sides = RECT {
        left: strip.left + inset,
        right: strip.right - inset,
        ..strip
    };
    match edge {
        Edge::Top => RECT {
            top: strip.top + inset,
            ..sides
        },
        _ => RECT {
            bottom: strip.bottom - inset,
            ..sides
        },
    }
}

/// Whether `screen` is the main one: Windows puts it at the origin. Only
/// its bar has the notification area and Widgets, as Windows 11's taskbar.
fn is_main(screen: RECT) -> bool {
    (screen.left..screen.right).contains(&0) && (screen.top..screen.bottom).contains(&0)
}

/// Makes the bars and shows them. Windows' taskbar is hidden by now: when
/// none could be made it is tried again, and a PC whose bars cannot be made
/// gets Windows' taskbar back. Whether they are there.
fn make(ui: &Rc<Ui>, places: &[Place]) -> bool {
    let made = match UNMAKE.take() {
        0 => make_screens(ui, places),
        left => {
            UNMAKE.set(left - 1);
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ))
        }
    };
    let (none, why) = match made {
        Ok(screens) if !screens.is_empty() => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.screens = screens;
                s.again.unmade = 0;
            });
            follow_ground(ui);
            return true;
        }
        // Unplugged, or not awake yet: nobody sees a taskbar either.
        Ok(_) => (true, "there is no screen".to_owned()),
        Err(e) => (false, e.to_string()),
    };
    let tries = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let tries = &mut s.again.unmade;
        *tries = tries.saturating_add(u8::from(!none));
        *tries
    });
    crate::log::error("bar", &format!("the bars were not made: {why}"));
    let delay = if none { NO_SCREEN } else { RETAKE_DELAY };
    let again = if tries < MAKE_TRIES {
        ui.after(delay, make_again)
    } else {
        Err(windows::core::Error::empty())
    };
    if again.is_err() {
        set(ui, false);
        say_not_on();
    }
    false
}

/// The bars once more, if there are still none.
fn make_again() {
    let none = STATE.with(|s| {
        let s = s.borrow();
        (s.wanted && s.taken && s.screens.is_empty())
            .then(|| s.ui.clone().map(|ui| (ui, s.places.clone())))
            .flatten()
    });
    if let Some((ui, places)) = none {
        if make(&ui, &places) {
            // The open apps as they are: what changes later is told.
            let model = STATE.with(|s| s.borrow().tasks.as_ref().map(Watcher::model));
            if let Some(model) = model {
                super::bar_apps::update(&model);
            }
            // No bar was there to hear of Explorer's own.
            retake(false);
        }
    }
}

thread_local! {
    static UNMAKE: Cell<u8> = const { Cell::new(0) };
    static BUILT: Cell<u32> = const { Cell::new(0) };
}

/// How often a bar's things were built so far (tests).
pub fn built() -> u32 {
    BUILT.get()
}

/// The next `times` tries at making the bars fail (tests).
pub fn refuse_screens(times: u8) {
    UNMAKE.set(times);
}

/// The bars, one a screen, each an AppBar along the screen's bottom or
/// top, laid out as saved ([`super::bar_layout`]).
fn make_screens(ui: &Rc<Ui>, places: &[Place]) -> windows::core::Result<Vec<Screen>> {
    let layout = saved_layout();
    let worn = worn(ui);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.layout = layout.clone();
        s.worn = worn;
    });
    super::bar_parts::set_current(super::bar_parts::saved());
    let look = super::bar_parts::current();
    // Windows' mode, unless the look lays the bar on what reads better
    // in the other, or a theme lies behind it.
    let themes = super::theme::themes();
    let wants = themes.on_bar && themes.current.is_some();
    THEMED.with(|t| t.set(wants));
    let theme = bar_theme(&look, wants);
    let edge = if layout.top { Edge::Top } else { Edge::Bottom };
    let mut screens = Vec::new();
    super::bar_system::prepare();
    let found = monitors();
    let made_for = found.iter().map(|&(m, r)| (r, monitor_dpi(m))).collect();
    STATE.with(|s| s.borrow_mut().made_for = made_for);
    // SAFETY: a static name; the same number every time.
    let restarted = unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) };
    for (monitor, screen) in found {
        let deep = depth(monitor, screen, places);
        let inset = (layout.inset() * monitor_scale(monitor)).round() as i32;
        let main = is_main(screen);
        // Its apps' windows, for its hiding to wait while they show.
        let previews_held: Rc<RefCell<Option<super::bar_previews::Previews>>> = Rc::default();
        let rest = bar_window(edge, strip(edge, screen, deep + inset), inset);
        let window = Window::bar(ui, rest, theme)?;
        // What assistive technology names it, as Windows' own is "Taskbar".
        window.set_title(crate::i18n::tr("VANTA bar"))?;
        window.use_host_backdrop();
        let corner = layout.corner(deep as f32 / window.scale());
        let pieces = (0..if layout.islands() { Zone::ALL.len() } else { 1 })
            .map(|_| {
                // Frosted: Windows 11's taskbar is acrylic (`02` §3's
                // materials).
                let plate = Plate::new(
                    ui,
                    super::bar_parts::material(&look),
                    Backdrop::Host,
                    corner,
                    theme,
                    window.scale(),
                )?;
                let backing = super::theme::Backing::new(
                    ui,
                    &themes,
                    &plate,
                    super::theme::Place::Bar,
                    &[(
                        (rest.right - rest.left) as f32 / window.scale(),
                        (rest.bottom - rest.top) as f32 / window.scale(),
                    )],
                    super::theme::dimmest(),
                    themed,
                )?;
                dress(ui, &plate, &look, backing.shows(), layout.islands())?;
                window.root().Children()?.InsertAtTop(plate.visual())?;
                // Along its inner side a hairline, as Windows 11's taskbar
                // has and as the app's own (the sidebar's edge): one
                // physical pixel of `line.subtle`, which shows in both
                // modes where the glass's own edge (white) would not on a
                // light one.
                let line = ui.compositor().CreateSpriteVisual()?;
                hairline(ui, &line, theme)?;
                line.SetIsVisible(super::bar_parts::line_shown(&look))?;
                window.root().Children()?.InsertAtTop(&line)?;
                let slides = if layout.islands() {
                    plate.follow_size(ui)?;
                    Some((
                        Animated::new(ui.motion(), &plate.visual().cast()?)?,
                        Animated::new(ui.motion(), &line.cast()?)?,
                    ))
                } else {
                    None
                };
                Ok(Piece {
                    plate,
                    theme: backing,
                    line,
                    slides,
                    at: Rc::default(),
                })
            })
            .collect::<windows::core::Result<Vec<_>>>()?;
        let shown = Rc::new(RefCell::new(Vec::new()));
        let build: Build = {
            let (pieces, ui, shown) = (pieces.clone(), Rc::downgrade(ui), Rc::clone(&shown));
            let window = window.downgrade();
            // While the apps magnify, the band's room round their row.
            let room = super::bar_magnify::Band::of(&look).map(|band| band.room());
            let previews_slot = Rc::clone(&previews_held);
            Rc::new(move |b| {
                let Some(window) = window.upgrade() else {
                    return Ok(());
                };
                BUILT.with(|n| n.set(n.get() + 1));
                // As laid out now: a new layout builds it again.
                let layout = STATE
                    .with(|s| s.try_borrow().map(|s| s.layout.clone()).ok())
                    .unwrap_or_else(saved_layout);
                let page = b.page();
                let glass = b.tree().add(
                    vanta_ui::layout::Kind::Leaf(Leaf::Fixed(Size::ZERO)),
                    Props::aligned(Align::Stretch, Align::Stretch),
                );
                b.tree().append(page, glass);
                let cx = Rc::clone(b.cx());
                // Its words are VANTA's, and read as they do.
                cx.set_reading(super::direction());
                let apps = super::bar_apps::Apps::new(&cx, b.tree(), &window)?;
                let layer = b.layer().clone();
                let previews = super::bar_previews::Previews::new(&cx, &layer, b.tree(), &window)?;
                apps.set_previews(previews.clone());
                *previews_slot.borrow_mut() = Some(previews.clone());
                b.tree()
                    .set_props(apps.node(), Props::aligned(Align::Start, Align::Stretch));
                let tips = b.tips().clone();
                let depth = window.size().1;
                let zones = layout
                    .zones(super::bar_apps::start_aligned())
                    .with_clock(super::clock::at())
                    .with_weather(super::weather::shown());
                // The edit mode's guides, under the elements.
                let under = editing().then(|| {
                    let under = b.tree().add(
                        vanta_ui::layout::Kind::Leaf(Leaf::Fixed(Size::ZERO)),
                        Props::aligned(Align::Stretch, Align::Stretch),
                    );
                    b.tree().append(page, under);
                    under
                });
                // The centre's elements make way for the others', as Windows
                // 11's do.
                let sides = b.tree().add(
                    vanta_ui::layout::Kind::Sides(bar_layout::AREA_GAP),
                    Props::aligned(Align::Stretch, Align::Stretch),
                );
                b.tree().append(page, sides);
                let mut holders = Vec::new();
                let mut rows = Vec::new();
                for zone in Zone::ALL {
                    let (start, end) = layout.room_in(
                        &zones,
                        zone,
                        depth,
                        super::bar_parts::Metrics::of(&super::bar_parts::current()).plate,
                    );
                    // Whole pixels: what the zone holds ends where it does.
                    let scale = cx.scale;
                    let whole = |v: f32| (v * scale).round() / scale;
                    let (start, end) = (whole(start), whole(end));
                    let holder = b.tree().add(
                        vanta_ui::layout::Kind::Padding(Insets {
                            start,
                            top: 0.0,
                            end,
                            bottom: 0.0,
                        }),
                        Props::aligned(Align::Start, Align::Stretch),
                    );
                    let holds = b.tree().add(
                        vanta_ui::layout::Kind::Stack(Stack {
                            axis: Axis::Horizontal,
                            gap: 0.0,
                            justify: Justify::Start,
                            align: Align::Stretch,
                            wrap: false,
                            line_gap: 0.0,
                        }),
                        Props::aligned(Align::Start, Align::Stretch),
                    );
                    b.tree().append(sides, holder);
                    b.tree().append(holder, holds);
                    for part in bar_layout::parts(zones.zone(zone), layout.flush(zone)) {
                        match part {
                            Part::Apps => {
                                // While the apps magnify, the band's room at
                                // each end of their row (`04` S1.8).
                                let spacer = |tree: &mut vanta_ui::layout::Tree, w: f32| {
                                    let n = tree.add(
                                        vanta_ui::layout::Kind::Leaf(
                                            vanta_ui::layout::Leaf::Fixed(
                                                vanta_ui::layout::Size::new(w, 0.0),
                                            ),
                                        ),
                                        Props::default(),
                                    );
                                    tree.append(holds, n);
                                };
                                if let Some(w) = room {
                                    spacer(b.tree(), w);
                                }
                                b.tree().append(holds, apps.node());
                                if let Some(w) = room {
                                    spacer(b.tree(), w);
                                }
                            }
                            Part::Run(run) => {
                                let row = super::bar_system::Row::new(
                                    &cx,
                                    b.tree(),
                                    &window,
                                    tips.clone(),
                                    run,
                                    main,
                                )?;
                                b.tree().append(holds, row.node());
                                rows.push(row.clone());
                                b.live(row);
                            }
                        }
                    }
                    holders.push((holder, holds));
                }
                apps.share(sides, holders.iter().map(|h| h.0).collect(), tips);
                // The edit mode's editor, over everything: it takes the
                // pointer.
                if let Some(under) = under {
                    if let Ok(zones_shown) = <[(NodeId, NodeId); 3]>::try_from(holders.clone()) {
                        let editor = super::bar_edit::Editor::new(
                            &cx,
                            &window,
                            b.tree(),
                            under,
                            zones_shown,
                            rows,
                            apps.clone(),
                            zones.clone(),
                            (
                                super::bar_parts::Metrics::of(&super::bar_parts::current()).plate,
                                layout.end_room(
                                    depth,
                                    super::bar_parts::Metrics::of(&super::bar_parts::current())
                                        .plate,
                                ),
                            ),
                        )?;
                        b.tree().append(page, editor.node());
                        b.live(editor);
                    }
                }
                let scale = b.cx().scale;
                b.still(Glass {
                    node: glass,
                    pieces: pieces.clone(),
                    zones: if layout.islands() {
                        holders
                    } else {
                        Vec::new()
                    },
                    layout,
                    ui: Weak::clone(&ui),
                    window: window.downgrade(),
                    moves: Rc::default(),
                    scale,
                    shown: Rc::clone(&shown),
                });
                b.live(apps);
                b.live(previews);
                Ok(())
            })
        };
        let view = View::over(
            ui,
            &window,
            theme,
            layout.way.direction(),
            super::menu::words(),
            build,
            theme_accent(&pieces),
        )?;
        super::bar_apps::hook(&window);
        let appbar = Rc::new(RefCell::new(None::<AppBar>));
        // Every bar is an AppBar, which Windows tells when a window filling
        // a screen opens or closes (`bar_full`); a bar that hides keeps no
        // strip of the screen, as Windows' hidden taskbar keeps none.
        if let Some(hwnd) = window.hwnd() {
            *appbar.borrow_mut() = AppBar::register(hwnd, APPBAR_CALLBACK);
        }
        let keeps_strip = look.hide == Hide::Never;
        let reserve: Rc<dyn Fn()> = {
            let (appbar, weak) = (Rc::clone(&appbar), window.downgrade());
            Rc::new(move || {
                let granted = appbar
                    .borrow_mut()
                    .as_mut()
                    .filter(|_| keeps_strip)
                    .and_then(|a| a.reserve(edge, screen, deep + inset));
                if let (Some(rect), Some(w)) = (granted, weak.upgrade()) {
                    w.set_bounds(bar_window(edge, rect, inset));
                }
            })
        };
        reserve();
        let again = {
            let (appbar, ui) = (Rc::clone(&appbar), Rc::downgrade(ui));
            move |code: usize, _: isize| {
                // Sent while VANTA may be in one of its own calls to
                // Windows (its strip taken, say): done on the next turn of
                // the loop.
                let Some(ui) = ui.upgrade() else {
                    return;
                };
                let done = if code == ABN_FULLSCREENAPP {
                    ui.after(Duration::ZERO, super::bar_full::check)
                } else if code == ABN_POSCHANGED {
                    let (appbar, reserve) = (Rc::clone(&appbar), Rc::clone(&reserve));
                    ui.after(Duration::ZERO, move || {
                        if let Some(a) = appbar.borrow_mut().as_mut() {
                            a.forget();
                        }
                        reserve();
                    })
                } else {
                    Ok(())
                };
                if let Err(e) = done {
                    crate::log::error("bar", &e);
                }
            }
        };
        window.on_message(APPBAR_CALLBACK, again);
        let hider = super::bar_hide::Hider::new(ui, &window, look.hide, layout.top, rest, {
            let previews = Rc::clone(&previews_held);
            move || {
                super::bar_menu::current().is_some_and(|m| m.is_open())
                    || previews
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| p.showing().is_some())
                    || vanta_shell::flyouts::holding()
            }
        })?;
        // The hidden taskbar's tooltips go when the pointer comes in; a
        // hidden bar comes back.
        let inside = Rc::new(Cell::new(false));
        let entered = Rc::clone(&inside);
        let over = hider.clone();
        window.on_message(WM_MOUSEMOVE, move |_, _| {
            if !entered.replace(true) {
                taskbar::dismiss_hidden_tooltips();
            }
            if let Some(h) = over.as_ref() {
                h.pointer_in();
            }
        });
        let out = hider.clone();
        window.on_message(WM_MOUSELEAVE, move |_, _| {
            inside.set(false);
            if let Some(h) = out.as_ref() {
                h.pointer_out();
            }
        });
        for down in [WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN] {
            let bar = window.hwnd().map_or(0, |h| h.0 as isize);
            window.on_message(down, move |_, at| {
                let (x, y) = (at as i16, (at >> 16) as i16);
                super::bar_system::pressed(bar, down == WM_LBUTTONDOWN, (x.into(), y.into()));
            });
        }
        // What Windows changes under it (`04` S1.11), told to every
        // window of the desktop: each bar's notice is one.
        if restarted != 0 {
            window.on_message(restarted, |_, _| retake(true));
            // Explorer is a lesser process than a VANTA run as
            // administrator: Windows lets its notice reach the bars only
            // so (the tray's window has it, as the one that added an
            // icon).
            if let Some(hwnd) = window.hwnd() {
                // SAFETY: this thread's own window.
                let allowed =
                    unsafe { ChangeWindowMessageFilterEx(hwnd, restarted, MSGFLT_ALLOW, None) };
                if let Err(e) = allowed {
                    crate::log::error("bar", &e);
                }
            }
        }
        window.on_message(WM_DISPLAYCHANGE, |_, _| {
            screens_changed();
            retake(false);
            look_again();
        });
        window.on_message(WM_DPICHANGED, |_, _| screens_changed());
        window.on_message(WM_POWERBROADCAST, |event, _| {
            if event == PBT_APMRESUMEAUTOMATIC as usize {
                screens_changed();
                retake(false);
            }
        });
        if main {
            // The system area's watches tell the main screen's bar.
            super::bar_system::start(&window);
        }
        // Not over a window that fills its screen.
        if super::bar_full::follow(&window, &previews_held) {
            window.show(false);
        }
        if let Some(hwnd) = window.hwnd() {
            super::bar_drop::accept(hwnd);
        }
        screens.push(Screen {
            window,
            view,
            pieces,
            shown,
            appbar,
            hider,
        });
    }
    Ok(screens)
}

/// A piece's plate dressed as `look` says (`04` S1.8): its glass shown or
/// not and the layers over it.
/// `plate` as `look` has it; over a theme its glass and its layers give
/// way to the theme.
fn dress(
    ui: &Ui,
    plate: &Plate,
    look: &BarLook,
    themed: bool,
    island: bool,
) -> windows::core::Result<()> {
    plate.set_material(ui, super::bar_parts::material(look))?;
    plate.show_edge(ui, look.outline)?;
    plate.show_glass(ui, super::bar_parts::glass_shown(look) && !themed)?;
    plate.show_shadow(super::bar_parts::shadow_shown(look, island) || themed && !island)?;
    let rtl = direction() == vanta_ui::layout::Direction::Rtl;
    let layers = if themed {
        Vec::new()
    } else {
        super::bar_parts::layers(ui, look, rtl)?
    };
    plate.set_layers(ui, &layers)
}

/// `line` in `theme`'s hairline colour.
fn hairline(ui: &Ui, line: &SpriteVisual, theme: Theme) -> windows::core::Result<()> {
    let c = ui.compositor();
    line.SetBrush(&c.CreateColorBrushWithColor(ui_color(LINE_SUBTLE.get(theme)))?)
}

/// Windows said that something of its look changed (it says so of far more:
/// a new wallpaper, a program's path): the bars are built again when it is
/// something they show.
pub fn look_changed() {
    let before = STATE.with(|s| {
        let s = s.borrow();
        s.ui.clone()
            .filter(|_| !s.screens.is_empty())
            .map(|ui| (ui, s.worn))
    });
    if let Some((ui, before)) = before {
        if worn(&ui) != before {
            restyle();
        }
        follow_ground(&ui);
    }
}

/// A bar the wallpaper shows through follows it: read again when it is
/// another.
fn follow_ground(ui: &Ui) {
    let look = super::bar_parts::current();
    match ui.poster() {
        Ok(poster) => super::bar_ground::follow(&look, at_top(), move || {
            poster.post(restyle);
        }),
        Err(e) => crate::log::error("bar", &e),
    }
}

/// The pointer, carrying something from another program, comes over the bar
/// in the window `bar` or leaves it: Windows sends no other word of it
/// meanwhile.
pub fn carried_over(bar: isize, over: bool) {
    let hider = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        s.screens
            .iter()
            .find(|s| s.window.hwnd().is_some_and(|h| h.0 as isize == bar))
            .and_then(|s| s.hider.clone())
    });
    match hider {
        Some(h) if over => h.pointer_in(),
        Some(h) => h.pointer_out(),
        None => {}
    }
}

/// The bars follow Windows' mode, and the UI's language and accent.
pub fn restyle() {
    let (ui, windows) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.ui.clone(),
            s.screens
                .iter()
                .map(|s| (s.view.clone(), s.pieces.clone()))
                .collect::<Vec<_>>(),
        )
    });
    let Some(ui) = ui else {
        return;
    };
    let worn = worn(&ui);
    STATE.with(|s| s.borrow_mut().worn = worn);
    let look = super::bar_parts::current();
    let themed = windows
        .iter()
        .any(|(_, pieces)| pieces.iter().any(|p| p.theme.shows()));
    THEMED.with(|t| t.set(themed));
    let islands = STATE.with(|s| s.borrow().layout.islands());
    let theme = bar_theme(&look, themed);
    // The minimise effect as the look has it now (`04` S1.9).
    let model = STATE.with(|s| s.borrow().tasks.as_ref().map(Watcher::model));
    if let Some(model) = model {
        super::bar_flight::sync(&model);
    }
    for (view, pieces) in windows {
        let done = view
            .set_themed(theme_accent(&pieces))
            .and_then(|()| view.window().set_title(crate::i18n::tr("VANTA bar")))
            .and_then(|()| view.restyle(theme, direction(), super::menu::words()))
            .and_then(|()| {
                pieces.iter().try_for_each(|p| {
                    p.plate.set_theme(&ui, theme)?;
                    dress(&ui, &p.plate, &look, p.theme.shows(), islands)?;
                    p.line.SetIsVisible(super::bar_parts::line_shown(&look))?;
                    hairline(&ui, &p.line, theme)
                })
            });
        if let Err(e) = done {
            crate::log::error("bar", &e);
        }
    }
}

/// The bars take the look saved in the settings (`04` S1.8): a new depth
/// (Windows moves what it keeps out of their place), icon size, gap,
/// magnifying or hiding builds them again; any other part restyles them
/// where they are, in the same frame.
pub fn relook() {
    let old = super::bar_parts::current();
    let new = super::bar_parts::saved();
    if new == old {
        return;
    }
    super::bar_parts::set_current(new.clone());
    if screens() == 0 {
        return;
    }
    // A new depth, icon size, gap or band: the buttons are made again.
    if new.height != old.height
        || new.icon != old.icon
        || new.gap != old.gap
        || super::bar_magnify::Band::of(&new) != super::bar_magnify::Band::of(&old)
        || new.hide != old.hide
    {
        let Some(ui) = STATE.with(|s| s.borrow().ui.clone()) else {
            return;
        };
        let places = STATE.with(|s| s.borrow().places.clone());
        let gone = STATE.with(|s| std::mem::take(&mut s.borrow_mut().screens));
        drop(gone);
        make(&ui, &places);
        return;
    }
    if let Some(ui) = STATE.with(|s| s.borrow().ui.clone()) {
        follow_ground(&ui);
    }
    restyle();
}

/// The edit mode (`04` S1.7, [`super::bar_edit`]): on, and who follows it.
#[derive(Default)]
struct EditMode {
    on: bool,
    /// Told when it turns on or off, while it says it is there.
    told: Option<Rc<dyn Fn() -> bool>>,
}

thread_local! {
    static EDIT: RefCell<EditMode> = RefCell::default();
}

/// Where everything goes in the bars' layout, what does not show now too.
pub fn zones() -> bar_layout::Zones {
    STATE.with(|s| s.borrow().layout.zones(super::bar_apps::start_aligned()))
}

/// Whether the bars are in the edit mode.
pub fn editing() -> bool {
    EDIT.with(|e| e.try_borrow().is_ok_and(|e| e.on))
}

/// `f` is told each time the edit mode turns on or off, or the bar or its
/// layout changes, until it says it is gone (`false`) or another is told
/// (the settings page made anew).
pub fn on_edit(f: impl Fn() -> bool + 'static) {
    let f: Rc<dyn Fn() -> bool> = Rc::new(f);
    let before = EDIT.with(|e| e.borrow_mut().told.replace(f));
    drop(before);
}

/// Turns the edit mode on or off: on only while the bars show the custom
/// layout. The bars are built again with or without the editor.
pub fn edit(on: bool) {
    let custom = STATE.with(|s| s.borrow().layout.preset == bar_layout::Preset::Custom);
    let on = on && custom && screens() > 0;
    let changed = EDIT.with(|e| {
        let mut e = e.borrow_mut();
        let changed = e.on != on;
        e.on = on;
        changed
    });
    if !changed {
        return;
    }
    if !on {
        super::bar_edit::forget();
    }
    restyle();
    tell_edit();
}

/// Whether the edit mode can be on: the bar on, its layout Custom.
pub fn editable() -> bool {
    on() && saved_layout().preset == bar_layout::Preset::Custom
}

/// Tells what follows the edit mode (`on_edit`) that it, or whether it can
/// be on, may have changed; forgets it when it is gone.
fn tell_edit() {
    let told = EDIT.with(|e| e.borrow().told.clone());
    if told.is_some_and(|f| !f()) {
        EDIT.with(|e| e.borrow_mut().told = None);
    }
}

/// Keeps `zones` as the custom layout (the edit mode's drop); the bars
/// and the Aesthetics page's preview follow.
pub fn save_zones(zones: &bar_layout::Zones) {
    let Some(dir) = data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.bar_zones = zones.to_saved();
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        crate::log::error("bar", &e);
    }
    relayout();
    super::aesthetics_look::shown_again();
}

/// Whether the bars are up: on, Windows' taskbar hidden, the bars made.
fn up(s: &State) -> bool {
    s.wanted && s.taken && !s.screens.is_empty()
}

/// Windows' taskbar is hidden again after Muelle's wait for Explorer to
/// settle (`04` S1.11): Explorer showed it again (waking, a display
/// changing), or started again (`remake`: its taskbar, its AppBars and
/// its tray are new, and the bars are made again once it is hidden).
fn retake(remake: bool) {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !up(&s) {
            return None;
        }
        s.again.remake |= remake;
        s.again.tries = 0;
        if std::mem::replace(&mut s.again.waiting, true) {
            return None;
        }
        s.ui.clone()
    });
    if let Some(ui) = ui {
        if let Err(e) = ui.after(RETAKE_DELAY, try_again) {
            STATE.with(|s| s.borrow_mut().again.waiting = false);
            crate::log::error("bar", &e);
        }
    }
}

/// Windows may make a screen's taskbar long after the screen is there, and a
/// hidden one that had the focus shows its tooltip a moment later: both are
/// looked for twice more.
pub fn look_again() {
    let ui = STATE.with(|s| {
        let s = s.try_borrow().ok()?;
        up(&s).then(|| s.ui.clone()).flatten()
    });
    let Some(ui) = ui else {
        return;
    };
    for delay in LATE_TASKBAR {
        let looked = ui.after(delay, || {
            if !STATE.with(|s| up(&s.borrow())) {
                return;
            }
            if taskbar::needs_visibility_repair() {
                retake(false);
            } else {
                taskbar::dismiss_hidden_tooltips();
            }
        });
        if let Err(e) = looked {
            crate::log::error("bar", &e);
        }
    }
}

/// Asks the bar's thread to hide the taskbar again.
fn try_again() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.again.waiting = false;
        if !up(&s) {
            return;
        }
        s.again.tries = s.again.tries.saturating_add(1);
        if let Some(poster) = s.ui.as_ref().and_then(|ui| ui.poster().ok()) {
            send(&mut s, Job::Again(poster));
        }
    });
}

/// The thread tried: the taskbar is hidden (`taken`) or Explorer is still
/// starting, when it is tried again a while later, as many times as
/// Muelle tries.
fn retaken(taken: bool) {
    /// What follows a try.
    enum Next {
        Nothing,
        Remake,
        Again(Rc<Ui>),
        GiveUp,
    }
    let next = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !up(&s) {
            Next::Nothing
        } else if taken {
            s.again.tries = 0;
            if std::mem::take(&mut s.again.remake) {
                Next::Remake
            } else {
                Next::Nothing
            }
        } else if s.again.waiting {
            // Asked again meanwhile: that try is to come.
            Next::Nothing
        } else if s.again.tries >= RETAKE_TRIES {
            Next::GiveUp
        } else {
            s.again.waiting = true;
            s.ui.clone().map_or(Next::Nothing, Next::Again)
        }
    });
    match next {
        Next::Nothing => {}
        Next::Remake => {
            remake();
            // Apps' taskbar calls, from the new taskbar.
            let claimed = STATE.with(|s| s.borrow().tasks.as_ref().map(Watcher::take_taskband));
            if claimed == Some(false) {
                crate::log::error("bar", &"apps' taskbar calls stay with Explorer");
            }
        }
        Next::Again(ui) => {
            if let Err(e) = ui.after(RETAKE_DELAY, try_again) {
                STATE.with(|s| s.borrow_mut().again.waiting = false);
                crate::log::error("bar", &e);
            }
        }
        // Until Explorer starts again or Windows wakes, as Muelle.
        Next::GiveUp => crate::log::error("bar", &"Windows' taskbar could not be hidden again"),
    }
}

/// A display was plugged in or out, changed its resolution or its scale,
/// or Windows woke (`04` S1.11): once Muelle's wait for the burst to end,
/// the bars are made again if the screens are not those they were made
/// for.
fn screens_changed() {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !up(&s) || std::mem::replace(&mut s.again.screens, true) {
            return None;
        }
        s.ui.clone()
    });
    let Some(ui) = ui else {
        return;
    };
    let looked = ui.after(DISPLAYS_DELAY, || {
        let changed = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.again.screens = false;
            up(&s) && s.made_for != screens_now()
        });
        if changed {
            remake();
        }
    });
    if let Err(e) = looked {
        STATE.with(|s| s.borrow_mut().again.screens = false);
        crate::log::error("bar", &e);
    }
}

/// Forgets the screens the bars were made for, as if Windows had changed
/// them since (tests: this laptop has one screen and one mode).
pub fn forget_screens() {
    STATE.with(|s| s.borrow_mut().made_for.clear());
}

/// The bars made again for the screens as they are now, as another
/// layout makes them.
fn remake() {
    let made = STATE.with(|s| {
        let s = s.borrow();
        up(&s)
            .then(|| s.ui.clone().map(|ui| (ui, s.places.clone())))
            .flatten()
    });
    let Some((ui, places)) = made else {
        return;
    };
    let gone = STATE.with(|s| std::mem::take(&mut s.borrow_mut().screens));
    drop(gone);
    make(&ui, &places);
}

/// The bar's layout changed (Aesthetics → Taskbar): the bars are laid out
/// again, made again when their windows change (floating, the edge, the
/// islands' glass).
pub fn relayout() {
    let (ui, places, old) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.clone(), s.places.clone(), s.layout.clone())
    });
    let new = saved_layout();
    if new.preset != bar_layout::Preset::Custom {
        edit(false);
    }
    tell_edit();
    if new == old || screens() == 0 {
        return;
    }
    let Some(ui) = ui else {
        return;
    };
    if new.floating != old.floating
        || new.top != old.top
        || new.islands() != old.islands()
        || new.corner != old.corner
        || new.margin != old.margin
    {
        let gone = STATE.with(|s| std::mem::take(&mut s.borrow_mut().screens));
        drop(gone);
        make(&ui, &places);
        return;
    }
    STATE.with(|s| s.borrow_mut().layout = new);
    restyle();
}

/// The guard gave everything back (the panic hotkey): the bars go, and
/// the bar stays off for this run.
pub fn given_back() {
    WANTED.store(false, Ordering::Relaxed);
    STATE.with(|s| s.borrow_mut().wanted = false);
    stop_parts();
    let gone = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(poster) = s.ui.as_ref().and_then(|ui| ui.poster().ok()) {
            send(&mut s, Job::Give(poster));
        }
        leave(&mut s)
    });
    drop(gone);
    sync();
    edit(false);
}

/// What showed the bars, taken out to go once the state is let go:
/// closing windows lets Windows' messages in, and their handlers read it.
fn leave(s: &mut State) -> (Vec<Screen>, Option<Watcher>) {
    (std::mem::take(&mut s.screens), s.tasks.take())
}

/// What the bars show ends, the menu and the popover of theirs close. Not
/// with [`STATE`] held: while a window goes, Windows may call this thread.
fn stop_parts() {
    super::bar_apps::stop();
    super::bar_system::stop();
    super::bar_menu::end();
    super::weather_pop::end();
    // Every window gets Windows' transitions back.
    super::bar_flight::stop();
}

/// VANTA quits: the bars go and the taskbar comes back before it ends,
/// here, once the thread has done what it was given (a hiding not yet
/// begun is not begun).
pub fn end() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.wanted = false;
        s.taken = false;
    });
    stop_parts();
    let (thread, gone, ui) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.jobs = None;
        (s.thread.take(), leave(&mut s), s.ui.take())
    });
    drop(gone);
    drop(ui);
    // Never asked: Windows' taskbar was never touched.
    let Some(thread) = thread else {
        return;
    };
    ENDING.store(true, Ordering::Relaxed);
    let _ = thread.join();
    ENDING.store(false, Ordering::Relaxed);
    if let Some(dir) = data_dir() {
        if !taskbar::give_back(&dir) {
            crate::log::error("bar", &"Windows' taskbar was not given back whole");
        }
    }
    if let Some(g) = crate::guarded::get() {
        if let Err(why) = g.release(&Held::Taskbar) {
            crate::log::error("bar", &why);
        }
    }
}

/// The bar in the Overview's strip, "What VANTA is doing" (`03` F2.3).
pub struct Feature;

impl super::overview::Feature for Feature {
    fn is_on(&self) -> bool {
        on()
    }

    fn state(&self) -> String {
        crate::i18n::tr(if on() { "On" } else { "Off" }).to_owned()
    }

    fn set_on(&self, on: bool) {
        let turned = super::App::running().map_or(Ok(()), |app| app.set_bar(on));
        if let Err(e) = turned {
            crate::log::error("bar", &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows lists a PC's screens in an order of its own: the one under
    /// the main one came first on a PC with three.
    #[test]
    fn the_main_screen_is_the_first_whatever_windows_lists_first() {
        let at = |left: i32, top: i32| RECT {
            left,
            top,
            right: left + 1920,
            bottom: top + 1080,
        };
        let mut screens = [
            ("below", at(0, 1080)),
            ("left", at(-1920, 0)),
            ("main", at(0, 0)),
            ("right", at(1920, 0)),
        ];
        main_first(&mut screens);
        assert_eq!(screens.map(|s| s.0), ["main", "below", "left", "right"]);
        // And on this PC.
        assert!(monitors().first().is_none_or(|(_, r)| is_main(*r)));
    }

    /// VANTA starts at sign-in before Explorer has its taskbar.
    #[test]
    fn a_taskbar_that_is_not_there_yet_is_waited_for() {
        let run = |ways: &[Take], wanted: usize| {
            let (mut tries, mut waits) = (0, 0);
            let taken = take_patiently(
                || {
                    tries += 1;
                    ways[(tries - 1).min(ways.len() - 1)]
                },
                || {
                    waits += 1;
                    waits <= wanted
                },
            );
            (taken, tries)
        };
        use Take::{NoGuard, NoTaskbar, Refused, Taken};
        assert_eq!(run(&[Taken], 9), (true, 1));
        assert_eq!(run(&[NoTaskbar, NoTaskbar, NoGuard, Taken], 9), (true, 4));
        assert_eq!(run(&[Refused], 9), (false, 1));
        // Turned off while it waits.
        assert_eq!(run(&[NoTaskbar], 2), (false, 3));
        // And not for ever.
        assert_eq!(run(&[NoTaskbar], 999), (false, usize::from(TAKE_TRIES)));
        assert_eq!(run(&[NoGuard], 999), (false, usize::from(GUARD_TRIES)));
    }

    /// Windows' height is taken at the scale it was seen at: pixels of
    /// another scale cut the icons or leave a gap.
    #[test]
    fn a_taskbar_s_height_counts_only_at_its_own_scale() {
        let screen = rect(0, 0, 1920, 1080);
        let places = [
            (rect(0, 1032, 1920, 1080), 96),
            (rect(1920, 1368, 4480, 1440), 144),
        ];
        assert_eq!(taskbar_depth(screen, 96, &places), Some(48));
        assert_eq!(taskbar_depth(screen, 144, &places), None);
        let second = rect(1920, 0, 4480, 1440);
        assert_eq!(taskbar_depth(second, 144, &places), Some(72));
        // A hidden one lies past the screen's edge.
        let hidden = [(rect(0, 1078, 1920, 1126), 96)];
        assert_eq!(taskbar_depth(screen, 96, &hidden), Some(48));
        assert_eq!(taskbar_depth(screen, 96, &[]), None);
    }

    /// Turned off and on again while the first try still ran: that one
    /// neither goes on nor says that the bar failed.
    #[test]
    fn only_the_newest_ask_for_the_bar_counts() {
        WANTED.store(true, Ordering::Relaxed);
        let first = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        assert!(still_wanted(first));
        let second = ASKED.fetch_add(1, Ordering::Relaxed) + 1;
        assert!(!still_wanted(first) && still_wanted(second));
        STATE.with(|s| s.borrow_mut().wanted = true);
        told(false, Some(first), Instant::now(), None);
        assert!(STATE.with(|s| s.borrow().wanted), "the newer one goes on");
        told(false, Some(second), Instant::now(), None);
        assert!(!STATE.with(|s| s.borrow().wanted));
        assert!(!still_wanted(second));
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Three screens side by side, as Windows lists them: the main one at
    /// the origin at 125 %, one to its left at 100 %, one to its right at
    /// 150 % and lower.
    fn three() -> [(RECT, i32); 3] {
        [
            (rect(0, 0, 1920, 1080), 60),
            (rect(-1920, 0, 0, 1080), 48),
            (rect(1920, 200, 4480, 1640), 72),
        ]
    }

    #[test]
    fn on_one_two_or_three_screens_each_bar_keeps_its_own_screen_s_edge() {
        for count in 1..=3 {
            let screens = &three()[..count];
            assert_eq!(screens.iter().filter(|(s, _)| is_main(*s)).count(), 1);
            for &(screen, deep) in screens {
                for (edge, floating) in [
                    (Edge::Bottom, false),
                    (Edge::Bottom, true),
                    (Edge::Top, false),
                    (Edge::Top, true),
                ] {
                    let inset = if floating { deep / 6 } else { 0 };
                    let kept = strip(edge, screen, deep + inset);
                    let window = bar_window(edge, kept, inset);
                    // Inside its own screen, `deep` deep, `inset` from its
                    // edge and sides.
                    assert_eq!(window.bottom - window.top, deep);
                    assert_eq!(window.left, screen.left + inset);
                    assert_eq!(window.right, screen.right - inset);
                    match edge {
                        Edge::Top => {
                            assert_eq!(kept.top, screen.top);
                            assert_eq!(window.top, screen.top + inset);
                            assert_eq!(kept.bottom, window.bottom);
                        }
                        _ => {
                            assert_eq!(kept.bottom, screen.bottom);
                            assert_eq!(window.bottom, screen.bottom - inset);
                            assert_eq!(kept.top, window.top);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_screen_at_the_origin_is_the_main_one() {
        let [(main, _), (left, _), (right, _)] = three();
        assert!(is_main(main));
        assert!(!is_main(left));
        assert!(!is_main(right));
    }
}
