//! The island (`04` S4): the overlay's plate at rest opens into a panel of
//! pages, and closes back into it.
//!
//! The panel is a topmost window of its own (`Window::island`), shown
//! under the plate's window; its plate starts where the overlay's plate
//! is, as large, and grows into the panel with `m.pop` while the overlay's
//! plate fades out; the pages fade in once 60 % of the growth is done.
//! Closing runs the same way back, and the overlay's plate comes back as
//! the panel reaches it. It grows from the plate's anchored side (down
//! from a plate at the top, to both sides from one in the middle), and is
//! kept on the plate's screen.
//!
//! It opens when the pointer rests on the plate for 150 ms (`04`'s
//! intent), when the plate is clicked, or with the shortcut, as the
//! settings say. Opened by the pointer it closes once the pointer has
//! been away from it a moment (the reference's 420 ms); clicked in, or
//! opened by a click or the shortcut, it has the keys and closes when the
//! user goes elsewhere or presses Escape. The plate's window takes the
//! pointer only while the plate may open by it: not while a game plays
//! in front (the frame service reads one, or a window fills the plate's
//! screen), unless the settings let it open in games, and never when
//! only the shortcut opens it. In a game only the shortcut opens it
//! (`08` §5: no hook, `RegisterHotKey`).
//!
//! While the island is on it follows the microphone's mute (Windows'
//! endpoint events, no polling): the overlay's plate and the tray's icon
//! show a muted microphone. What its pages read (the media sessions, the
//! apps' sound, the accessories) is watched only while the panel is open.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use vanta_core::island::{Island, Page, Timer, Todos, Trigger, HOVER_INTENT};
use vanta_core::overlay::{Metric, Template};
use vanta_shell::{accessories, audio, media};
use vanta_ui::glass::{self, Backdrop, Material};
use vanta_ui::input::{Event, Key};
use vanta_ui::layout::{Insets, Rect};
use vanta_ui::motion::Animated;
use vanta_ui::tokens::motion::{LEAVE_SHARE, POP, SNAP};
use vanta_ui::tokens::Theme;
use vanta_ui::view::{Build, View};
use vanta_ui::{Ui, WeakWindow, Window};
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_ACTIVATE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
};
use windows::UI::Composition::{
    CompositionObject, ContainerVisual, ExpressionAnimation, InsetClip, Visual,
};
use windows_numerics::{Vector2, Vector3};

use super::island_pages::{self as pages, Changed, Pages};
use super::overlay::{self, Resting};
use super::overlay_face as face;
use super::tokens::island as t;

/// The pointer left a window (winuser.h's `WM_MOUSELEAVE`).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// The island's shortcut, as the tray's window holds it.
pub const SHORTCUT: i32 = 2;

/// How the panel was opened: by the pointer resting on the plate, it
/// closes when the pointer leaves; otherwise it has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Pointer,
    Keys,
}

/// What the pages show, kept while the island is on.
#[derive(Default)]
pub struct Shared {
    /// Made up, for a preview ([`super::island_stage`]): all the pages show
    /// is in here, nothing is read from the PC.
    pub sample: bool,
    pub config: RefCell<Island>,
    /// The pages shown, in order, and the one in front.
    pub pages: RefCell<Vec<Page>>,
    pub current: Cell<usize>,
    pub track: RefCell<Option<media::Track>>,
    pub media: RefCell<Option<media::Watch>>,
    pub sound: RefCell<audio::State>,
    pub apps: RefCell<Vec<audio::AppAudio>>,
    pub accessories: RefCell<accessories::Snapshot>,
    pub todos: RefCell<Option<Todos>>,
    pub timer: RefCell<Option<Timer>>,
    /// The overlay's readings, a minute of each (the System page).
    pub history: RefCell<Vec<(Metric, VecDeque<f64>)>>,
    /// A sample's readings, as the overlay's plate writes them.
    pub rows: RefCell<Option<Vec<(Metric, face::Cell)>>>,
    /// The pages as built, which hear what changed.
    pub built: RefCell<Option<Pages>>,
    /// The panel's place in its window.
    pub area: Cell<Insets>,
}

impl Shared {
    /// The to-do list, read from its file the first time.
    pub fn todos(&self) -> std::cell::RefMut<'_, Todos> {
        std::cell::RefMut::map(self.todos.borrow_mut(), |t| {
            t.get_or_insert_with(|| {
                vanta_core::paths::data_dir()
                    .map(|dir| Todos::load(&dir))
                    .unwrap_or_default()
            })
        })
    }

    /// Keeps the to-do list in its file.
    pub fn save_todos(&self) {
        if let (Some(dir), Some(todos)) =
            (vanta_core::paths::data_dir(), self.todos.borrow().as_ref())
        {
            if let Err(e) = todos.save(&dir) {
                crate::log::info(&format!("island: saving the to-do list: {e}"));
            }
        }
    }

    /// The focus timer, as the settings set its phases.
    pub fn timer(&self) -> std::cell::RefMut<'_, Timer> {
        let times = self.config.borrow().focus;
        std::cell::RefMut::map(self.timer.borrow_mut(), |t| {
            let t = t.get_or_insert_with(|| Timer::new(times));
            t.retime(times, now());
            t
        })
    }

    /// The readings the System page shows: a sample's own, or the
    /// overlay's as they are now.
    pub fn rows(&self) -> Vec<(Metric, face::Cell)> {
        self.rows.borrow().clone().unwrap_or_else(overlay::rows)
    }

    /// Tells the built pages what changed.
    pub fn changed(&self, what: Changed) {
        let built = self.built.borrow().clone();
        if let Some(p) = built {
            if let Err(e) = p.changed(what) {
                crate::log::error("island", &e);
            }
        }
    }
}

/// The panel's window and what moves in it.
struct Panel {
    /// What it was made for: made again when any of it changes.
    key: PanelKey,
    window: Window,
    view: View,
    geo: Geo,
    holder: ContainerVisual,
    moving: Animated,
    _glass: glass::Plate,
    _follow: ExpressionAnimation,
    /// The theme behind its pages (`04` S6).
    backing: Rc<super::theme::Backing>,
    /// How far its glass runs past the screen's edge (fused to it).
    dy: f32,
    /// The pages' visual, faded in and out.
    fade: Animated,
    _clip: InsetClip,
    _clip_follow: Vec<ExpressionAnimation>,
}

#[derive(Clone, Debug, PartialEq)]
struct PanelKey {
    /// Its window and the panel in it, on the plate's screen as the
    /// overlay sizes it. Not the plate's own size, which follows its
    /// numbers: the panel only grows from it (`Panel::geo`).
    window: RECT,
    panel: Rect,
    scale: f32,
    template: Template,
    radius: f32,
    island: Island,
    pages: Vec<Page>,
    arabic: bool,
}

/// Where the panel is, in its window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geo {
    /// The window, physical pixels, and its size in DIPs.
    window: RECT,
    size: (f32, f32),
    /// Physical pixels a DIP.
    scale: f32,
    /// The plate at rest, in the window's DIPs.
    plate: Rect,
    /// The side it grows from: 0 start, 0.5 middle, 1 end.
    anchor: (f32, f32),
    rest: RECT,
    screen: RECT,
}

impl Geo {
    /// The panel showing a page `h` DIPs high, physical pixels on the
    /// screen: fixed to the plate's anchored side, kept on its screen.
    fn panel_px(rest: RECT, screen: RECT, anchor: (f32, f32), scale: f32, h: f32) -> RECT {
        let w = (t::WIDTH * scale).round() as i32;
        let hh = (h * scale).round() as i32;
        let ax = rest.left as f32 + anchor.0 * (rest.right - rest.left) as f32;
        let ay = rest.top as f32 + anchor.1 * (rest.bottom - rest.top) as f32;
        let left = ((ax - anchor.0 * w as f32).round() as i32)
            .clamp(screen.left, (screen.right - w).max(screen.left));
        let top = ((ay - anchor.1 * hh as f32).round() as i32)
            .clamp(screen.top, (screen.bottom - hh).max(screen.top));
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + hh,
        }
    }

    fn new(rest: &Resting, scale: f32, tallest: f32) -> Self {
        let anchor = overlay::grows_from(rest.place);
        let tall = Self::panel_px(rest.rect, rest.screen, anchor, scale, tallest);
        let m = (t::MARGIN * scale).round() as i32;
        let s = rest.screen;
        let r = rest.rect;
        let window = RECT {
            left: (tall.left.min(r.left) - m).max(s.left),
            top: (tall.top.min(r.top) - m).max(s.top),
            right: (tall.right.max(r.right) + m).min(s.right),
            bottom: (tall.bottom.max(r.bottom) + m).min(s.bottom),
        };
        let dips = |px: RECT| {
            Rect::new(
                (px.left - window.left) as f32 / scale,
                (px.top - window.top) as f32 / scale,
                (px.right - px.left) as f32 / scale,
                (px.bottom - px.top) as f32 / scale,
            )
        };
        Self {
            window,
            size: (
                (window.right - window.left) as f32 / scale,
                (window.bottom - window.top) as f32 / scale,
            ),
            scale,
            plate: dips(r),
            anchor,
            rest: r,
            screen: s,
        }
    }

    /// The panel for a page `h` DIPs high, in the window's DIPs.
    fn panel(&self, h: f32) -> Rect {
        let px = Self::panel_px(self.rest, self.screen, self.anchor, self.scale, h);
        Rect::new(
            (px.left - self.window.left) as f32 / self.scale,
            (px.top - self.window.top) as f32 / self.scale,
            (px.right - px.left) as f32 / self.scale,
            (px.bottom - px.top) as f32 / self.scale,
        )
    }

    /// `r`'s anchored point (where the holder is placed).
    fn at(&self, r: Rect) -> Vector3 {
        Vector3 {
            X: r.x + self.anchor.0 * r.w,
            Y: r.y + self.anchor.1 * r.h,
            Z: 0.0,
        }
    }

    /// The panel for `h` on the screen, physical pixels.
    fn on_screen(&self, h: f32) -> RECT {
        Self::panel_px(self.rest, self.screen, self.anchor, self.scale, h)
    }
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    on: bool,
    shared: Rc<Shared>,
    /// The overlay's window, whose messages it hears.
    plate: Option<WeakWindow>,
    /// The pointer is on the plate; the hover's count (a later one
    /// cancels an earlier wait).
    over_plate: bool,
    hover: u64,
    /// A game plays in front.
    game: bool,
    panel: Option<Panel>,
    /// Open, and how; closing.
    open: Option<How>,
    closing: bool,
    /// The motions' count: a close ends only if no motion came after it.
    motions: u64,
    /// The leave's count (a later move cancels an earlier wait).
    leave: u64,
    /// The microphone's mute, followed while the island is on.
    sound: Option<audio::Watch>,
    apps: Option<audio::Watch>,
    accessories: Option<accessories::Watch>,
    mic_muted: Option<bool>,
    /// The theme chosen in the settings.
    themes: vanta_core::theme::Themes,
    /// The focus timer's next phase end, as asked of the UI's timer.
    timer_due: u64,
    /// The page-visible second tick's count.
    tick: u64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static EPOCH: Instant = Instant::now();
}

/// The time the focus timer counts in.
pub fn now() -> Duration {
    EPOCH.with(Instant::elapsed)
}

/// The pages' data.
pub fn shared() -> Rc<Shared> {
    STATE.with(|s| Rc::clone(&s.borrow().shared))
}

/// Whether the island is on now.
pub fn on() -> bool {
    STATE.with(|s| s.borrow().on)
}

/// Whether the panel is open (or opening).
pub fn is_open() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.open.is_some() && !s.closing
    })
}

/// Closes the panel and opens the island's page in the settings window
/// (the panel's settings button).
pub fn settings() -> Result<()> {
    close();
    let Some(app) = super::App::running() else {
        return Ok(());
    };
    app.open_settings()?;
    match app.settings() {
        Some(window) => window.choose(super::pages::island()),
        None => Ok(()),
    }
}

/// The page in front (tests).
pub fn current() -> Option<Page> {
    let shared = self::shared();
    let pages = shared.pages.borrow();
    pages.get(shared.current.get()).copied()
}

/// The panel's window (tests).
pub fn panel_window() -> Option<Window> {
    STATE.with(|s| s.borrow().panel.as_ref().map(|p| p.window.clone()))
}

/// Starts it as the settings say (read again), or takes it away. The
/// overlay follows its own settings first.
pub fn follow(ui: &Rc<Ui>) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let s = vanta_core::settings::load_settings(&dir);
    if !(s.overlay_enabled && s.island_enabled) {
        stop();
        return;
    }
    let shared = self::shared();
    let config_changed = *shared.config.borrow() != s.island;
    *shared.config.borrow_mut() = s.island.clone();
    *shared.pages.borrow_mut() = s.island.shown();
    let start = STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.themes = s.themes.clone();
        st.ui = Rc::downgrade(ui);
        let start = !st.on;
        st.on = true;
        start
    });
    if start {
        super::shortcuts::follow();
        let poster = ui.poster().ok();
        let watch = poster.map(|poster| {
            audio::watch(move |state: &audio::State| {
                let state = state.clone();
                poster.post_quiet(move || sound_changed(state));
            })
        });
        STATE.with(|st| st.borrow_mut().sound = watch);
    }
    if config_changed {
        // A panel made for the old settings goes; the next opening makes
        // its own.
        drop_panel();
    }
    if let Err(e) = super::theme::follow(ui, &s.themes) {
        crate::log::error("theme", &e);
    }
    hold_shortcut(s.shortcuts.island);
    take_pointer();
}

/// The theme's video plays behind the panel while it is open and no game
/// is in front; it goes when the panel hides (`04` S6, `08` §1).
fn play_theme() {
    let (ui, backing, on) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.ui.upgrade(),
            s.panel.as_ref().map(|p| Rc::clone(&p.backing)),
            s.open.is_some() && !s.game,
        )
    });
    if let (Some(ui), Some(backing)) = (ui, backing) {
        if let Err(e) = backing.play(&ui, on) {
            crate::log::error("theme", &e);
        }
    }
}

/// The theme behind the panel gave it new colours (none: no theme): its
/// widgets are built again with its accent, their micro-plates and their
/// text's shadow.
fn themed(look: Option<&vanta_core::theme::Look>) {
    // While the panel is being made it takes them itself.
    let view = STATE
        .try_with(|s| s.try_borrow().ok()?.panel.as_ref().map(|p| p.view.clone()))
        .ok()
        .flatten();
    if let Some(view) = view {
        if let Err(e) = view.set_themed(look.map(|l| accent_of(l.accent))) {
            crate::log::error("island", &e);
        }
    }
}

fn accent_of(rgb: [u8; 3]) -> vanta_ui::tokens::Color {
    vanta_ui::tokens::Color::rgb(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}

/// Takes it away.
pub fn stop() {
    let was = STATE.with(|s| s.borrow().on);
    if !was {
        return;
    }
    super::shortcuts::follow();
    close_now();
    let gone = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on = false;
        s.over_plate = false;
        s.hover += 1;
        s.leave += 1;
        s.timer_due += 1;
        s.tick += 1;
        let muted = std::mem::take(&mut s.mic_muted);
        (
            s.panel.take(),
            s.sound.take(),
            s.apps.take(),
            s.accessories.take(),
            muted,
        )
    });
    let (panel, sound, apps, acc, muted) = gone;
    if let Some(p) = panel {
        p.window.close();
    }
    drop((sound, apps, acc));
    let shared = self::shared();
    shared.media.borrow_mut().take();
    shared.built.borrow_mut().take();
    if muted.is_some() {
        super::microphone_mute::island_gone();
    }
    hold_shortcut(None);
    take_pointer();
}

fn hold_shortcut(chord: Option<vanta_core::shortcut::Shortcut>) {
    if super::App::running().is_some_and(|app| !app.hold(SHORTCUT, chord)) {
        crate::log::info("the island's shortcut is held by another program");
    }
}

/// The shortcut was pressed: opens the panel with the keys, or closes it.
pub fn shortcut() {
    if !on() {
        return;
    }
    if is_open() {
        close();
    } else {
        open(How::Keys);
    }
}

/// The overlay made its plate's window: the island hears the pointer on
/// it.
pub fn plate_made(window: &Window) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.plate = Some(window.downgrade());
        s.over_plate = false;
    });
    window.on_message(WM_MOUSEMOVE, |_, _| pointer_on_plate());
    window.on_message(WM_MOUSELEAVE, |_, _| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.over_plate = false;
            s.hover += 1;
        });
    });
    window.on_message(WM_LBUTTONUP, |_, _| {
        let opens = STATE.with(|s| {
            let s = s.borrow();
            s.on && s.open.is_none() && s.shared.config.borrow().trigger != Trigger::Shortcut
        });
        if opens && !in_game() {
            open(How::Keys);
        }
    });
    take_pointer();
}

/// The overlay took its plate away (made another, or stopped).
pub fn plate_gone() {
    drop_panel();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.plate = None;
        s.over_plate = false;
    });
}

/// The panel goes, its window with it; the next opening makes its own. Its
/// window tells it so while it goes: nothing of the state is held then.
pub fn drop_panel() {
    close_now();
    let gone = STATE.with(|s| s.borrow_mut().panel.take());
    if let Some(p) = gone {
        p.window.close();
    }
}

/// The overlay hid its plate (nothing to show, or a game it hides in).
pub fn plate_hidden() {
    if STATE.with(|s| s.borrow().open.is_some()) {
        close_now();
    }
}

/// The overlay's reading of the second came: the game in front, the
/// System page's minute.
pub fn reading() {
    if !on() {
        return;
    }
    let game = overlay::playing() || covered();
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        std::mem::replace(&mut s.game, game) != game
    });
    if changed {
        take_pointer();
        play_theme();
    }
    if let Some(r) = overlay::readings() {
        let shared = self::shared();
        {
            let mut h = shared.history.borrow_mut();
            for (m, v) in pages::system_values(&r) {
                match h.iter_mut().find(|(k, _)| *k == m) {
                    Some((_, q)) => {
                        q.push_back(v);
                        while q.len() > t::HISTORY {
                            q.pop_front();
                        }
                    }
                    None => h.push((m, VecDeque::from([v]))),
                }
            }
        }
        if is_open() {
            shared.changed(Changed::Readings);
        }
    }
}

/// A window fills the plate's screen (a game, a video).
fn covered() -> bool {
    let plate = STATE.with(|s| s.borrow().plate.as_ref().and_then(WeakWindow::upgrade));
    plate
        .and_then(|w| w.hwnd())
        .is_some_and(|hwnd| super::bar_full::covers(hwnd.0 as isize, super::bar_full::filled()))
}

/// A game plays in front, and the settings keep the island shut in games.
fn in_game() -> bool {
    let (game, in_games) = STATE.with(|s| {
        let s = s.borrow();
        let in_games = s.shared.config.borrow().in_games;
        (s.game, in_games)
    });
    !in_games && (game || overlay::playing() || covered())
}

/// The plate's window takes the pointer only while the plate may open by
/// it, and never while the panel is open over it.
fn take_pointer() {
    let (plate, takes) = STATE.with(|s| {
        let s = s.borrow();
        let config = s.shared.config.borrow();
        let takes = s.on
            && config.trigger != Trigger::Shortcut
            && !(s.game && !config.in_games)
            && s.open.is_none();
        (s.plate.as_ref().and_then(WeakWindow::upgrade), takes)
    });
    if let Some(w) = plate {
        w.set_click_through(!takes);
    }
}

/// The pointer moved on the plate.
fn pointer_on_plate() {
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.over_plate || s.open.is_some() {
            return None;
        }
        s.over_plate = true;
        s.hover += 1;
        let hover = s.shared.config.borrow().trigger == Trigger::Hover;
        hover.then_some((s.hover, s.ui.upgrade()))
    });
    let Some((hover, Some(ui))) = start else {
        return;
    };
    // A game came to the front under the pointer: the plate lets the
    // pointer through at once.
    if in_game() {
        STATE.with(|s| s.borrow_mut().game = true);
        take_pointer();
        return;
    }
    let _ = ui.after(HOVER_INTENT, move || {
        let still = STATE.with(|s| {
            let s = s.borrow();
            s.hover == hover && s.over_plate && s.open.is_none()
        });
        if still {
            open(How::Pointer);
        }
    });
}

/// The microphone or the speakers changed (on the UI thread).
fn sound_changed(state: audio::State) {
    let muted = state.input.available && state.input.muted;
    let (changed, shared) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let changed = s.on && s.mic_muted.replace(muted) != Some(muted);
        (changed, Rc::clone(&s.shared))
    });
    *shared.sound.borrow_mut() = state;
    if changed {
        super::microphone_mute::told(muted);
    }
    if is_open() {
        shared.changed(Changed::Sound);
    }
}

/// How long `m.pop` takes to travel `share` of its way.
fn pop_reaches(share: f32) -> f32 {
    overlay::reaches(POP, share)
}

/// Opens the panel from the plate.
pub fn open(how: How) {
    if let Err(e) = open_now(how) {
        crate::log::error("island", &e);
        close_now();
    }
}

fn open_now(how: How) -> Result<()> {
    let (ui, on, already) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.upgrade(), s.on, s.open.is_some() && !s.closing)
    });
    let (Some(ui), true, false) = (ui, on, already) else {
        return Ok(());
    };
    let Some(rest) = overlay::resting() else {
        // Its key would seem to do nothing.
        if how == How::Keys {
            super::toasts::say(
                crate::i18n::tr("The island can't open now"),
                crate::i18n::tr("It opens from the overlay, which is hidden now."),
            );
        }
        return Ok(());
    };
    let shared = self::shared();
    if shared.pages.borrow().is_empty() {
        return Ok(());
    }
    // Still closing: it grows again from where it is, on the same page
    // (one motion, `02` §5).
    let resuming = STATE.with(|s| {
        let s = s.borrow();
        s.closing && s.open.is_some() && s.panel.as_ref().is_some_and(|p| p.key == rest_key(&rest))
    });
    if !resuming {
        // The page it opens on.
        let first = shared.config.borrow().opens_on();
        let i = shared
            .pages
            .borrow()
            .iter()
            .position(|p| *p == first)
            .unwrap_or(0);
        shared.current.set(i);
    }
    ensure_panel(&ui, &rest)?;
    start_watches(&ui);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = Some(how);
        s.closing = false;
        s.leave += 1;
        s.motions += 1;
    });
    take_pointer();
    play_theme();
    let made = STATE.with(|s| {
        s.borrow().panel.as_ref().map(|p| {
            (
                p.window.clone(),
                p.geo,
                p.moving.clone(),
                p.fade.clone(),
                p.holder.clone(),
            )
        })
    });
    let Some((window, geo, moving, fade, holder)) = made else {
        return Ok(());
    };
    if !resuming {
        // From the plate as it is: at once, faded.
        let from = geo.plate;
        holder.SetAnchorPoint(Vector2 {
            X: geo.anchor.0,
            Y: geo.anchor.1,
        })?;
        moving.offset(geo.at(from), None)?;
        moving.size(
            Vector2 {
                X: from.w,
                Y: from.h,
            },
            None,
        )?;
        fade.opacity(0.0, None)?;
    }
    let built = shared.built.borrow().clone();
    if let Some(p) = built {
        p.opened()?;
    }
    shared.changed(Changed::All);
    let h = t::HEIGHT;
    window.show(false);
    under_plate(&window);
    overlay::fade(false, 0.0);
    let to = geo.panel(h);
    let delay = pop_reaches(t::CONTENT_AT);
    ui.motion().batch(
        || {
            moving.offset(geo.at(to), Some(POP))?;
            moving.size(Vector2 { X: to.w, Y: to.h }, Some(POP))?;
            fade.opacity_after(1.0, POP, delay)
        },
        || {},
    )?;
    if how == How::Keys {
        window.take_foreground();
        let first = shared.built.borrow().as_ref().and_then(Pages::first);
        if let Some(n) = first {
            window.focus(Some(n), Some(true));
        }
    } else {
        check_pointer_later(&ui);
    }
    tick_page(&ui);
    Ok(())
}

/// The panel's window right under the plate's, so the plate fades over it.
fn under_plate(panel: &Window) {
    let plate = STATE.with(|s| s.borrow().plate.as_ref().and_then(WeakWindow::upgrade));
    let (Some(hwnd), Some(after)) = (panel.hwnd(), plate.and_then(|w| w.hwnd())) else {
        return;
    };
    // SAFETY: two windows of this thread; neither takes the activation.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        // Both stay topmost.
        let _ = SetWindowPos(
            after,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// The panel's place in its window, as the pages' padding.
fn area(geo: &Geo) -> Insets {
    let r = geo.panel(t::HEIGHT);
    let rtl = crate::i18n::is_arabic();
    let (start, end) = if rtl {
        (geo.size.0 - r.x - r.w, r.x)
    } else {
        (r.x, geo.size.0 - r.x - r.w)
    };
    Insets {
        start,
        top: r.y,
        end,
        bottom: (geo.size.1 - r.y - r.h).max(0.0),
    }
}

/// Builds the pages again, after their rows came or went (soon, out of
/// the input's way).
pub fn rebuild() {
    rebuild_then(false);
}

/// Builds them again, the to-do field keeping the keys.
pub fn rebuild_keeping_field() {
    rebuild_then(true);
}

fn rebuild_then(field: bool) {
    let Some(ui) = STATE.with(|s| s.borrow().ui.upgrade()) else {
        return;
    };
    let _ = ui.after(Duration::ZERO, move || {
        let view = STATE.with(|s| s.borrow().panel.as_ref().map(|p| p.view.clone()));
        let Some(view) = view else {
            return;
        };
        let focused = view.window().focused().is_some();
        if let Err(e) = view.restyle(view.theme(), view.direction(), super::menu::words()) {
            crate::log::error("island", &e);
            return;
        }
        let shared = self::shared();
        let built = shared.built.borrow().clone();
        if let Some(p) = built {
            if is_open() {
                if let Err(e) = p.opened() {
                    crate::log::error("island", &e);
                }
            }
            if field || focused {
                if let Some(n) = p.first() {
                    view.window().focus(Some(n), Some(false));
                }
            }
        }
    });
}

/// Closes the panel back into the plate.
pub fn close() {
    if let Err(e) = close_animated() {
        crate::log::error("island", &e);
        close_now();
    }
}

fn close_animated() -> Result<()> {
    let ready = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.open.is_none() || s.closing {
            return None;
        }
        s.closing = true;
        s.leave += 1;
        s.motions += 1;
        let p = s.panel.as_ref()?;
        Some((
            p.geo,
            p.moving.clone(),
            p.fade.clone(),
            s.ui.upgrade()?,
            s.motions,
        ))
    });
    let Some((geo, moving, fade, ui, motion)) = ready else {
        close_now();
        return Ok(());
    };
    let built = self::shared().built.borrow().clone();
    if let Some(p) = built {
        p.closing();
    }
    let to = geo.plate;
    // Its pages go at once; the plate comes back as the panel reaches it.
    fade.opacity(0.0, Some(SNAP.scaled(LEAVE_SHARE)))?;
    overlay::fade(true, pop_reaches(t::CONTENT_AT));
    ui.motion().batch(
        || {
            moving.offset(geo.at(to), Some(POP))?;
            moving.size(Vector2 { X: to.w, Y: to.h }, Some(POP))
        },
        || {},
    )?;
    moving.when_still(move || {
        let done = STATE.with(|s| {
            let s = s.borrow();
            s.closing && s.motions == motion
        });
        if done {
            close_now();
        }
    });
    Ok(())
}

/// Closes the panel at once: hidden, the plate back, the watches ended.
fn close_now() {
    let was = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let was = s.open.take().is_some();
        s.closing = false;
        s.leave += 1;
        s.tick += 1;
        was.then(|| s.panel.as_ref().map(|p| p.window.clone()))
            .flatten()
    });
    let Some(window) = was else {
        return;
    };
    // Its pages stop reading, however it closes.
    let built = self::shared().built.borrow().clone();
    if let Some(p) = built {
        p.closing();
    }
    window.hide();
    overlay::fade(true, 0.0);
    stop_watches();
    take_pointer();
    play_theme();
}

/// The watches the open panel's pages read.
fn start_watches(ui: &Rc<Ui>) {
    let shared = self::shared();
    let Ok(poster) = ui.poster() else {
        return;
    };
    if shared.media.borrow().is_none() {
        let p = poster.clone();
        let watch = media::Watch::start(move || {
            p.post_quiet(|| {
                let shared = self::shared();
                let track = shared
                    .media
                    .borrow()
                    .as_ref()
                    .and_then(media::Watch::snapshot);
                *shared.track.borrow_mut() = track;
                shared.changed(Changed::Media);
            });
        });
        if let Some(w) = &watch {
            w.show_progress(true);
        }
        *shared.media.borrow_mut() = watch;
    }
    // Opened again while closing, they still run.
    let (apps_on, accessories_on) = STATE.with(|s| {
        let s = s.borrow();
        (s.apps.is_some(), s.accessories.is_some())
    });
    if !apps_on {
        let p = poster.clone();
        let apps = audio::watch_apps(move |apps: &[audio::AppAudio]| {
            let apps = apps.to_vec();
            p.post_quiet(move || {
                let shared = self::shared();
                *shared.apps.borrow_mut() = apps;
                shared.changed(Changed::Apps);
            });
        });
        STATE.with(|s| s.borrow_mut().apps = Some(apps));
    }
    if !accessories_on {
        let p = poster;
        let acc = accessories::watch(move |snap: &accessories::Snapshot| {
            let snap = snap.clone();
            p.post_quiet(move || {
                let shared = self::shared();
                *shared.accessories.borrow_mut() = snap;
                shared.changed(Changed::Accessories);
            });
        });
        STATE.with(|s| s.borrow_mut().accessories = acc);
    }
}

fn stop_watches() {
    let gone = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.apps.take(), s.accessories.take())
    });
    drop(gone);
    self::shared().media.borrow_mut().take();
}

/// Opened by the pointer: closes once the pointer has been away from the
/// panel a moment.
fn check_pointer_later(ui: &Rc<Ui>) {
    let leave = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.leave += 1;
        s.leave
    });
    let _ = ui.after(t::LEAVE_AFTER, move || {
        let (same, how, rect) = STATE.with(|s| {
            let s = s.borrow();
            (
                s.leave == leave && !s.closing,
                s.open,
                s.panel.as_ref().map(|p| p.geo.on_screen(t::HEIGHT)),
            )
        });
        if !same || how != Some(How::Pointer) {
            return;
        }
        let mut p = POINT::default();
        // SAFETY: `p` is ours.
        let inside = unsafe { GetCursorPos(&mut p) }.is_ok()
            && rect
                .is_some_and(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom);
        if !inside {
            close();
        }
    });
}

/// A second's tick while a page that counts seconds is in front (the
/// track's time, the focus timer); the focus timer's phase end, whatever
/// is in front.
fn tick_page(ui: &Rc<Ui>) {
    let shared = self::shared();
    let counts = is_open() && {
        let page = shared.pages.borrow().get(shared.current.get()).copied();
        match page {
            Some(Page::NowPlaying) => shared.track.borrow().as_ref().is_some_and(|t| t.playing),
            Some(Page::Focus) => shared.timer().running(),
            _ => false,
        }
    };
    let tick = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.tick += 1;
        s.tick
    });
    if !counts {
        return;
    }
    let ui_weak = Rc::downgrade(ui);
    let _ = ui.after(t::TICK, move || {
        if STATE.with(|s| s.borrow().tick) != tick {
            return;
        }
        shared.changed(Changed::Second);
        if let Some(ui) = ui_weak.upgrade() {
            tick_page(&ui);
        }
    });
}

/// The focus timer started, paused, skipped or stopped: its phase end is
/// waited for (the only timer it has, while it runs). The widgets panel
/// runs it with the island off (`04` S7): then the UI is the panel's.
pub fn timer_changed() {
    let Some(ui) = STATE.with(|s| s.borrow().ui.upgrade()).or_else(Ui::current) else {
        return;
    };
    let shared = self::shared();
    let due = shared.timer().ends_at();
    let count = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.timer_due += 1;
        s.timer_due
    });
    shared.changed(Changed::Timer);
    tick_page(&ui);
    let Some(end) = due else {
        return;
    };
    let wait = end.saturating_sub(now());
    let _ = ui.after(wait, move || {
        if STATE.with(|s| s.borrow().timer_due) != count {
            return;
        }
        let ended = self::shared().timer().tick(now());
        if ended {
            overlay::pulse();
        }
        timer_changed();
    });
}

/// The panel's window and its moving parts, made for `rest` and the
/// settings now (again when they changed).
/// What the panel is made for: another key, another panel.
fn rest_key(rest: &Resting) -> PanelKey {
    rest_geo(rest).1
}

/// Where the panel goes for the plate at `rest`, and what it is made for.
fn rest_geo(rest: &Resting) -> (Geo, PanelKey) {
    let shared = self::shared();
    let island = shared.config.borrow().clone();
    let pages = shared.pages.borrow().clone();
    let scale = monitor_scale(rest.screen) * island.size.factor();
    let geo = Geo::new(rest, scale, t::HEIGHT);
    let key = PanelKey {
        window: geo.window,
        panel: geo.panel(t::HEIGHT),
        scale,
        template: rest.template,
        radius: rest.radius,
        island,
        pages,
        arabic: crate::i18n::is_arabic(),
    };
    (geo, key)
}

fn ensure_panel(ui: &Rc<Ui>, rest: &Resting) -> Result<()> {
    let (geo, key) = rest_geo(rest);
    // The same panel: it grows from the plate as it is now.
    let same = STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.panel.as_mut() {
            Some(p) if p.key == key => {
                let sizes = theme_sizes(&geo, p.dy);
                p.geo = geo;
                Some((Rc::clone(&p.backing), sizes))
            }
            _ => None,
        }
    });
    // The plate at rest has another size (its numbers): the theme's scrim
    // follows what the panel shows as it grows from it.
    if let Some((backing, sizes)) = same {
        backing.set_sizes(&sizes)?;
        return Ok(());
    }
    if let Some(old) = STATE.with(|s| s.borrow_mut().panel.take()) {
        old.window.close();
    }
    let panel = make_panel(ui, key, rest)?;
    STATE.with(|s| s.borrow_mut().panel = Some(panel));
    Ok(())
}

fn make_panel(ui: &Rc<Ui>, key: PanelKey, rest: &Resting) -> Result<Panel> {
    let shared = self::shared();
    let config = key.island.clone();
    let scale = key.scale;
    let geo = Geo::new(rest, scale, t::HEIGHT);
    shared.area.set(area(&geo));
    let window = Window::island(ui, geo.window, Theme::Dark, scale)?;
    window.set_title(crate::i18n::tr("VANTA island"))?;
    let solid = config.material == vanta_core::bar_look::Glass::Solid;
    if !solid {
        window.use_host_backdrop();
    }
    let c = ui.compositor();
    let holder = c.CreateContainerVisual()?;
    holder.SetAnchorPoint(Vector2 {
        X: geo.anchor.0,
        Y: geo.anchor.1,
    })?;
    holder.SetOffset(geo.at(geo.plate))?;
    holder.SetSize(Vector2 {
        X: geo.plate.w,
        Y: geo.plate.h,
    })?;
    window.root().Children()?.InsertAtBottom(&holder)?;
    let moving = Animated::new(ui.motion(), &holder.cast::<Visual>()?)?;
    // The glass, as large as the holder; fused to the screen's edge (a
    // notch's, a bar's) it runs past that edge by its corners.
    let r = config.radius();
    let fused = matches!(rest.template, Template::Notch | Template::Bar);
    let kind = super::bar_parts::kind(config.material);
    let glass = glass::Plate::new(
        ui,
        Material::new(kind),
        Backdrop::Host,
        r,
        Theme::Dark,
        scale,
    )?;
    glass.show_shadow(false)?;
    let (dy, oy) = match (fused, geo.anchor.1) {
        (true, a) if a < 0.25 => (r, -r),
        (true, a) if a > 0.75 => (r, 0.0),
        _ => (0.0, 0.0),
    };
    glass.set_size(ui, geo.plate.w, geo.plate.h + dy)?;
    glass.follow_size(ui)?;
    let gv = glass.visual();
    gv.SetOffset(Vector3 {
        X: 0.0,
        Y: oy,
        Z: 0.0,
    })?;
    let follow = ui.motion().expression(
        &format!("h.Size + Vector2(0, {dy:.3})"),
        &[("h", &holder.cast::<CompositionObject>()?)],
    )?;
    gv.StartAnimation(&HSTRING::from("Size"), &follow)?;
    holder.Children()?.InsertAtBottom(gv)?;
    // The theme behind it, its scrim for the plate at rest and the panel
    // open (the glass's sizes).
    let themes = STATE.with(|s| s.borrow().themes.clone());
    let backing = super::theme::Backing::new(
        ui,
        &themes,
        &glass,
        super::theme::Place::Island,
        &theme_sizes(&geo, dy),
        super::theme::dimmest(),
        themed,
    )?;

    let build: Build = {
        let shared = Rc::downgrade(&shared);
        Rc::new(move |b| {
            let Some(shared) = shared.upgrade() else {
                return Ok(());
            };
            let built = Pages::build(b, &shared)?;
            b.live(built.clone());
            *shared.built.borrow_mut() = Some(built);
            Ok(())
        })
    };
    let view = View::over(
        ui,
        &window,
        Theme::Dark,
        super::direction(),
        super::menu::words(),
        build,
        backing.look().map(|l| accent_of(l.accent)),
    )?;
    view.on_input(|_, event| {
        if let Event::Key(_, chord) = event {
            if chord.mods == vanta_ui::input::Mods::NONE {
                let rtl = crate::i18n::is_arabic();
                match chord.key {
                    Key::ESCAPE => close(),
                    Key::LEFT => turn(if rtl { 1 } else { -1 }),
                    Key::RIGHT => turn(if rtl { -1 } else { 1 }),
                    _ => {}
                }
            }
        }
        Ok(())
    });
    // The pages show only inside the growing plate.
    let content = view.content().clone();
    let clip = c.CreateInsetClip()?;
    let h: CompositionObject = holder.cast()?;
    let left = "(h.Offset.X - h.AnchorPoint.X * h.Size.X)";
    let top = "(h.Offset.Y - h.AnchorPoint.Y * h.Size.Y)";
    let (w, hh) = geo.size;
    let mut clip_follow = Vec::new();
    for (prop, text) in [
        ("LeftInset", left.to_owned()),
        ("TopInset", top.to_owned()),
        ("RightInset", format!("{w:.3} - {left} - h.Size.X")),
        ("BottomInset", format!("{hh:.3} - {top} - h.Size.Y")),
    ] {
        let e = ui.motion().expression(&text, &[("h", &h)])?;
        clip.StartAnimation(&HSTRING::from(prop), &e)?;
        clip_follow.push(e);
    }
    // An inset clip cuts from its visual's size: the content is the
    // window's.
    content.SetSize(Vector2 { X: w, Y: hh })?;
    content.SetClip(&clip)?;
    let fade = Animated::new(ui.motion(), &content.cast::<Visual>()?)?;
    fade.opacity(0.0, None)?;
    hear_panel(&window);
    Ok(Panel {
        key,
        window,
        view,
        geo,
        holder,
        moving,
        _glass: glass,
        _follow: follow,
        backing,
        dy,
        fade,
        _clip: clip,
        _clip_follow: clip_follow,
    })
}

/// The sizes the panel's glass takes, the theme's scrim made for them:
/// the plate at rest and the panel open, `dy` past the screen's edge.
fn theme_sizes(geo: &Geo, dy: f32) -> [(f32, f32); 2] {
    let open = geo.panel(t::HEIGHT);
    [(geo.plate.w, geo.plate.h + dy), (open.w, open.h + dy)]
}

/// The scale of the screen at `screen`.
fn monitor_scale(screen: RECT) -> f32 {
    super::bar::monitors()
        .into_iter()
        .find(|(_, r)| *r == screen)
        .map_or(1.0, |(m, _)| super::bar::monitor_scale(m))
}

/// What the panel's window hears beside its widgets: the pointer leaving
/// it, a click in it (it takes the keys), going elsewhere, the wheel.
fn hear_panel(window: &Window) {
    window.on_message(WM_MOUSEMOVE, |_, _| {
        STATE.with(|s| s.borrow_mut().leave += 1);
    });
    window.on_message(WM_MOUSELEAVE, |_, _| {
        let ui = STATE.with(|s| s.borrow().ui.upgrade());
        if let Some(ui) = ui {
            if STATE.with(|s| s.borrow().open) == Some(How::Pointer) {
                check_pointer_later(&ui);
            }
        }
    });
    let weak = window.downgrade();
    window.on_message(WM_LBUTTONDOWN, move |_, _| {
        let pointer = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let was = s.open == Some(How::Pointer);
            if was {
                s.open = Some(How::Keys);
            }
            was
        });
        if pointer {
            if let Some(w) = weak.upgrade() {
                w.take_foreground();
            }
        }
    });
    window.on_message(WM_ACTIVATE, |wparam, _| {
        // WA_INACTIVE: the user went elsewhere.
        if wparam & 0xFFFF == 0 && STATE.with(|s| s.borrow().open) == Some(How::Keys) {
            close();
        }
    });
    for msg in [WM_MOUSEWHEEL, WM_MOUSEHWHEEL] {
        window.on_message(msg, move |wparam, lparam| wheel(msg, wparam, lparam));
    }
}

/// The wheel over the panel turns its pages, but over a list that
/// scrolls (it scrolls).
fn wheel(msg: u32, wparam: usize, lparam: isize) {
    let x = (lparam & 0xFFFF) as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    let delta = ((wparam >> 16) & 0xFFFF) as i16;
    let view = STATE.with(|s| s.borrow().panel.as_ref().map(|p| p.view.clone()));
    let shared = self::shared();
    let area = shared.built.borrow().as_ref().and_then(Pages::scrolls);
    let scrolls = match (view, area) {
        (Some(view), Some(node)) => {
            let at = view.window().from_screen(x, y);
            let frame = view.with_tree(|tree| tree.frame(node));
            matches!((at, frame), (Some((px, py)), Some(f)) if px >= f.x && px < f.x + f.w && py >= f.y && py < f.y + f.h)
        }
        _ => false,
    };
    if scrolls && msg == WM_MOUSEWHEEL {
        return;
    }
    let step = WHEEL_TURN.with(|w| {
        let total = w.get() + i32::from(delta);
        let steps = total / 120;
        w.set(total - steps * 120);
        steps
    });
    if step != 0 {
        // Down and right: the next page (as a horizontal swipe to the left).
        let forward = if msg == WM_MOUSEWHEEL {
            step < 0
        } else {
            step > 0
        };
        turn(if forward { 1 } else { -1 });
    }
}

thread_local! {
    /// The wheel's turn not yet a whole notch.
    static WHEEL_TURN: Cell<i32> = const { Cell::new(0) };
}

/// The next (1) or the previous (-1) page, round from the ends.
pub fn turn(by: i32) {
    let shared = self::shared();
    let n = shared.pages.borrow().len();
    if n < 2 || !is_open() {
        return;
    }
    let i = (shared.current.get() as i32 + by).rem_euclid(n as i32) as usize;
    show_page(i);
}

/// Shows page `i` of the shown ones.
pub fn show_page(i: usize) {
    let shared = self::shared();
    let from = shared.current.get();
    if i == from || i >= shared.pages.borrow().len() {
        return;
    }
    shared.current.set(i);
    let built = shared.built.borrow().clone();
    if let Some(p) = built {
        if let Err(e) = p.switch(from, i) {
            crate::log::error("island", &e);
        }
    }
    if let Some(ui) = STATE.with(|s| s.borrow().ui.upgrade()) {
        tick_page(&ui);
    }
}

/// Plays, pauses or skips the track shown.
pub fn media_control(control: media::Control) {
    let shared = self::shared();
    let track = shared.track.borrow().clone();
    let media = shared.media.borrow();
    if let (Some(w), Some(t)) = (media.as_ref(), track) {
        w.send(&t, control);
    }
}

/// Seeks the track shown to `fraction` of it.
pub fn media_seek(fraction: f64) {
    let shared = self::shared();
    let track = shared.track.borrow().clone();
    let media = shared.media.borrow();
    if let (Some(w), Some(t)) = (media.as_ref(), track) {
        let _ = w.seek(&t, fraction);
    }
}
