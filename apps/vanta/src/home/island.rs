//! The island (`04` S4, the round of 2027-01): a slim pill of glass that
//! hangs from the top edge of the main screen and springs into a panel of
//! pages. It stands by itself, whether the overlay is on or off; where the
//! overlay stands at the same place, its readings sit in the same pill
//! ([`holds`], [`take_readings`]).
//!
//! It is one topmost window, as large as the largest panel, cut to what
//! shows: what is under the rest of it takes the pointer. The pill and the
//! panel are one plate whose size springs (`m.pop`) from one to the other,
//! fused to the edge; the pill's face ([`super::island_rest`]) fades out
//! and the pages ([`super::island_pages`]) fade in once the growth is well
//! on its way.
//!
//! It opens when the pointer rests on the pill for 150 ms (`04`'s intent),
//! when the pill is clicked, or with the shortcut, as the settings say.
//! Opened by the pointer it closes once the pointer has been away from it
//! a moment (the reference's 420 ms), whatever was clicked in it meanwhile;
//! opened by a click or the shortcut it has the keys and closes when the
//! user goes elsewhere or presses Escape. A direct message opens it by
//! itself for a few seconds.
//!
//! It is not there while a window fills the screen or a game is in front,
//! unless the settings keep it in games; the shortcut opens it there too
//! (`08` §5: no hook, `RegisterHotKey`). Idle, it shows the time, or is not
//! there, as the settings say.
//!
//! What it reads: the media sessions while the Music page is on, Discord
//! while its page is on and has an application ([`crate::discord`]), and
//! the microphone's mute for the overlay and the tray; Windows and Discord
//! tell it, nothing is polled. A timer runs while it shows the time (once
//! a minute) or something that counts seconds.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta_core::island::{Island, Page, Timer, Trigger, HOVER_INTENT};
use vanta_core::overlay::Place;
use vanta_shell::appbar::AppBar;
use vanta_shell::{audio, media};
use vanta_ui::glass::{self, Backdrop, Material};
use vanta_ui::input::{Event, Key};
use vanta_ui::layout::{Insets, NodeId};
use vanta_ui::motion::Animated;
use vanta_ui::tokens::motion::{LEAVE_SHARE, POP, SNAP};
use vanta_ui::tokens::Theme;
use vanta_ui::view::{Build, View};
use vanta_ui::{Ui, Window};
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::ABN_FULLSCREENAPP;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowDisplayAffinity, SetWindowPos, EVENT_SYSTEM_FOREGROUND, HWND_TOPMOST,
    SPI_SETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WINEVENT_OUTOFCONTEXT, WM_ACTIVATE, WM_APP, WM_DISPLAYCHANGE, WM_LBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETTINGCHANGE,
};
use windows::UI::Composition::{
    CompositionObject, ContainerVisual, ExpressionAnimation, InsetClip, Visual,
};
use windows_numerics::{Vector2, Vector3};

use super::island_pages::{self as pages, Changed, Front, Pages};
use super::island_parts::{self as parts, Image};
use super::island_rest::{Face, Glance, Readings, Rest, Shown};
use super::island_tint::{Field, Tint};
use super::island_words as words;
use super::overlay;
use super::tokens::island as t;
use crate::discord::call::{Message, Picture, Press};
use crate::discord::client::{self, Client, Seen, Setup};
use crate::discord::pictures::Pictures;
use crate::discord::vault::Kept;

/// The pointer left a window (winuser.h's `WM_MOUSELEAVE`).
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Windows' notices to the island's window as an AppBar.
const APPBAR: u32 = WM_APP + 0x51;

/// The island's shortcut, as the tray's window holds it.
pub const SHORTCUT: i32 = 2;

/// How the panel was opened: by the pointer, it closes when the pointer
/// leaves; otherwise it has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Pointer,
    Keys,
    /// A click: it takes the keys, and shows where they go from the first
    /// one on.
    Click,
    /// By itself, for a message.
    Message,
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
    /// The track's artwork as it is drawn, and the colour it gives.
    pub art: RefCell<Option<Image>>,
    pub discord: RefCell<Seen>,
    /// The message that shows, or showed last.
    pub message: RefCell<Option<Message>>,
    /// The people's pictures as they are drawn.
    pub faces: RefCell<HashMap<Picture, Image>>,
    /// The focus timer, which the widgets panel shows.
    pub timer: RefCell<Option<Timer>>,
    /// The pages as built, which hear what changed.
    pub built: RefCell<Option<Pages>>,
    /// The panel's place in its window.
    pub area: Cell<Insets>,
}

impl Shared {
    /// The focus timer, as the settings set its phases.
    pub fn timer(&self) -> std::cell::RefMut<'_, Timer> {
        let times = self.config.borrow().focus;
        std::cell::RefMut::map(self.timer.borrow_mut(), |t| {
            let t = t.get_or_insert_with(|| Timer::new(times));
            t.retime(times, now());
            t
        })
    }

    /// Someone's picture, once it is here; asked for when it is not.
    pub fn face(&self, of: &Picture) -> Option<Image> {
        if let Some(i) = self.faces.borrow().get(of) {
            return Some(Rc::clone(i));
        }
        if self.sample {
            return None;
        }
        let got = STATE.with(|s| s.borrow().pictures.as_ref().and_then(|p| p.get(of)))?;
        let image = parts::image(&got);
        let mut faces = self.faces.borrow_mut();
        // As many as the thread that loads them keeps.
        if faces.len() >= crate::discord::pictures::KEPT {
            faces.clear();
        }
        faces.insert(of.clone(), Rc::clone(&image));
        Some(image)
    }

    /// The colour of the message's sender, no darker than `least` in its
    /// strongest part.
    pub fn message_colour(&self, least: f32) -> Option<vanta_ui::tokens::Color> {
        let message = self.message.borrow();
        let picture = message.as_ref()?.picture.as_ref()?;
        let face = self.face(picture)?;
        let c = parts::colour_of(&face)?;
        let high = c.r.max(c.g).max(c.b).max(0.01);
        let k = (least / high).max(1.0);
        Some(vanta_ui::tokens::Color {
            r: (c.r * k).min(1.0),
            g: (c.g * k).min(1.0),
            b: (c.b * k).min(1.0),
            a: 1.0,
        })
    }

    /// Tells the built pages what changed.
    pub fn changed(&self, what: Changed) {
        let built = self.built.borrow().clone();
        if let Some(p) = built {
            log_if(p.changed(what));
        }
    }

    /// What is behind `front`.
    pub fn field(&self, front: Front) -> Field {
        let page = match front {
            Front::Message => {
                return Field::Message(self.message_colour(0.0).unwrap_or(t::CALL_START));
            }
            Front::Page(n) => self.pages.borrow().get(n).copied(),
        };
        match page {
            Some(Page::Music) => {
                let art = self.art.borrow();
                let colour = art.as_ref().and_then(|a| parts::colour_of(a));
                colour.map_or(Field::Nothing, Field::Music)
            }
            Some(Page::Discord) if self.discord.borrow().call.is_some() => Field::Call,
            _ => Field::Nothing,
        }
    }
}

fn log_if(done: Result<()>) {
    if let Err(e) = done {
        crate::log::error("island", &e);
    }
}

/// The window and what moves in it.
struct Body {
    /// What it was made for: made again when any of it changes.
    key: BodyKey,
    window: Window,
    view: View,
    /// The window, DIPs.
    size: (f32, f32),
    holder: ContainerVisual,
    moving: Animated,
    glass: glass::Plate,
    _follow: ExpressionAnimation,
    /// The theme behind its pages (`04` S6).
    backing: Rc<super::theme::Backing>,
    rest: Rest,
    /// What fades the pill's face, and the pages.
    rest_fade: Animated,
    fade: Animated,
    tints: [Tint; 3],
    _clip: InsetClip,
    _clip_follow: Vec<ExpressionAnimation>,
    _appbar: Option<AppBar>,
}

#[derive(Clone, Debug, PartialEq)]
struct BodyKey {
    /// Its window on the screen, and the screen.
    window: RECT,
    screen: RECT,
    /// Physical pixels a DIP: the screen's times the island's size.
    scale: f32,
    glass: vanta_core::bar_look::Glass,
    pages: Vec<Page>,
    language: vanta_core::island::Language,
    /// The pointer goes through the pill: only the shortcut opens it.
    through: bool,
}

/// What of the overlay sits in the pill.
#[derive(Clone, Debug, PartialEq)]
pub struct Guest {
    pub laid: super::overlay_face::Laid,
    /// The overlay's size, as [`vanta_core::island::Size::factor`].
    pub factor: f32,
    /// The time is among its readings.
    pub clock: bool,
    /// The overlay is kept out of captures.
    pub hidden: bool,
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    on: bool,
    shared: Rc<Shared>,
    body: Option<Body>,
    /// Open, and how; what is in front; closing.
    open: Option<How>,
    message: bool,
    closing: bool,
    /// The pill is there (or the panel).
    seen: bool,
    /// A window fills the screen, or a game is in front.
    away: bool,
    /// The pointer is on the pill; the hover's count (a later one cancels
    /// an earlier wait).
    over: bool,
    hover: u64,
    /// The motions' count: what waits for one ends only if none came after.
    motions: u64,
    /// The leave's count (a later move cancels an earlier wait).
    leave: u64,
    /// When the next second or minute is looked at, and its count.
    due: Option<Instant>,
    tick: u64,
    guest: Option<Guest>,
    media: Option<media::Watch>,
    /// The artwork that `Shared::art` was made from.
    artwork: Option<Arc<vanta_shell::icons::IconImage>>,
    discord: Option<(String, Client)>,
    pictures: Option<Pictures>,
    /// A message that waits for the open panel to close, and since when.
    waiting: Option<(Message, Instant)>,
    /// The message's count, for its end.
    messages: u64,
    /// The microphone's mute, followed while the island is on.
    sound: Option<audio::Watch>,
    mic_muted: Option<bool>,
    /// The theme chosen in the settings.
    themes: vanta_core::theme::Themes,
    /// The focus timer's next phase end, as asked of the UI's timer.
    timer_due: u64,
    hook: Option<HWINEVENTHOOK>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static EPOCH: Instant = Instant::now();
    /// What Discord is reached with in place of its own (tests).
    static DISCORD: RefCell<Option<Reach>> = RefCell::default();
}

/// What Discord's application of this id is reached with.
type Reach = Box<dyn Fn(&str) -> Setup>;

/// The time the focus timer counts in.
pub fn now() -> Duration {
    EPOCH.with(Instant::elapsed)
}

/// The pages' data.
pub fn shared() -> Rc<Shared> {
    STATE.with(|s| Rc::clone(&s.borrow().shared))
}

fn ui() -> Option<Rc<Ui>> {
    STATE.with(|s| s.borrow().ui.upgrade())
}

/// Whether the settings want it.
pub fn wanted() -> bool {
    vanta_core::paths::data_dir()
        .is_some_and(|dir| vanta_core::settings::load_settings(&dir).island_enabled)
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

/// Whether the pill or the panel shows.
pub fn shows() -> bool {
    STATE.with(|s| s.borrow().seen)
}

/// Whether the panel is closed, and was long enough to be still (tests).
pub fn rests() -> bool {
    STATE.with(|s| s.borrow().open.is_none())
}

/// What the panel in front shows, each with its place (tests).
pub fn elements() -> Vec<(vanta_ui::widgets::Access, vanta_ui::layout::Rect)> {
    let view = STATE.with(|s| s.borrow().body.as_ref().map(|b| b.view.clone()));
    let all = view.and_then(|v| v.snapshot());
    all.map(|s| s.elements.into_iter().map(|e| (e.access, e.rect)).collect())
        .unwrap_or_default()
}

/// What is in front in the panel, while it is open.
pub fn front() -> Option<Front> {
    STATE.with(|s| {
        let s = s.borrow();
        let open = s.open.is_some() && !s.closing;
        open.then(|| {
            if s.message {
                Front::Message
            } else {
                Front::Page(s.shared.current.get())
            }
        })
    })
}

/// The page in front (tests).
pub fn current() -> Option<Page> {
    let shared = self::shared();
    let pages = shared.pages.borrow();
    pages.get(shared.current.get()).copied()
}

/// What the pill shows (tests).
pub fn resting() -> Option<Shown> {
    STATE.with(|s| s.borrow().body.as_ref().map(|b| b.rest.shown()))
}

/// The island's window (tests).
pub fn window() -> Option<Window> {
    STATE.with(|s| s.borrow().body.as_ref().map(|b| b.window.clone()))
}

/// Where the pill or the panel goes now, physical pixels on the screen.
pub fn place() -> Option<RECT> {
    let front = front();
    let shared = self::shared();
    STATE.with(|s| {
        let s = s.borrow();
        let b = s.body.as_ref()?;
        let (w, h) = b.target(&shared, front);
        let k = &b.key;
        let middle = (k.window.left + k.window.right) / 2;
        let half = (w * k.scale / 2.0).round() as i32;
        Some(RECT {
            left: middle - half,
            top: k.window.top,
            right: middle + half,
            bottom: k.window.top + (h * k.scale).round() as i32,
        })
    })
}

/// What Discord is reached with from now on, in place of its own pipe, its
/// servers and Windows' Credential Manager (tests).
pub fn use_discord(setup: impl Fn(&str) -> Setup + 'static) {
    DISCORD.with(|d| *d.borrow_mut() = Some(Box::new(setup)));
}

/// Opens the island's page in the settings window (the panel's settings
/// button).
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

// ------------------------------------------------------- on and off

/// Starts it as the settings say (read again), or takes it away.
pub fn follow(ui: &Rc<Ui>) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let s = vanta_core::settings::load_settings(&dir);
    if !s.island_enabled {
        stop();
        return;
    }
    let shared = self::shared();
    *shared.config.borrow_mut() = s.island.clone();
    *shared.pages.borrow_mut() = s.island.shown();
    words::set(s.island.language);
    let start = STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.themes = s.themes.clone();
        st.ui = Rc::downgrade(ui);
        !std::mem::replace(&mut st.on, true)
    });
    if start {
        super::shortcuts::follow();
        hear_sound(ui);
        hook();
    }
    if let Err(e) = super::theme::follow(ui, &s.themes) {
        crate::log::error("theme", &e);
    }
    hear_media(ui);
    hear_discord(ui);
    if let Err(e) = ensure(ui) {
        crate::log::error("island", &e);
    }
    hold_shortcut(s.shortcuts.island);
    shared.changed(Changed::All);
    let moved = look_away();
    refresh();
    if moved {
        overlay::refresh();
    }
    super::island_page::discord_changed();
}

/// Takes it away.
pub fn stop() {
    if !on() {
        return;
    }
    let gone = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on = false;
        s.open = None;
        s.message = false;
        s.closing = false;
        s.seen = false;
        s.over = false;
        s.due = None;
        s.guest = None;
        s.waiting = None;
        s.artwork = None;
        // Whatever waits finds that it is too late.
        s.hover += 1;
        s.leave += 1;
        s.motions += 1;
        s.tick += 1;
        s.messages += 1;
        s.timer_due += 1;
        if let Some(h) = s.hook.take() {
            // SAFETY: the hook was set by this thread.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        let muted = s.mic_muted.take();
        (
            s.body.take(),
            (s.sound.take(), s.media.take()),
            (s.discord.take(), s.pictures.take()),
            muted,
        )
    });
    super::shortcuts::follow();
    let (body, watches, discord, muted) = gone;
    drop((watches, discord));
    if let Some(b) = body {
        b.window.close();
    }
    let shared = self::shared();
    shared.built.borrow_mut().take();
    shared.track.borrow_mut().take();
    shared.art.borrow_mut().take();
    shared.faces.borrow_mut().clear();
    *shared.discord.borrow_mut() = Seen::default();
    if muted.is_some() {
        super::microphone_mute::island_gone();
    }
    hold_shortcut(None);
    // Its readings show on a plate of its own again.
    overlay::refresh();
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
    if is_open() && !STATE.with(|s| s.borrow().message) {
        close();
    } else {
        open(How::Keys);
    }
}

/// Another window came to the front: one that fills the screen takes the
/// island's place.
unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    vanta_shell::tracker::came_to_front(hwnd.0 as isize);
    // It may come while VANTA is in one of its own calls to Windows.
    if let Some(ui) = Ui::current() {
        let _ = ui.after(Duration::ZERO, looked_away);
    }
}

fn hook() {
    // SAFETY: an out-of-context hook on this thread, which pumps messages;
    // undone in `stop`.
    let h = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if !h.is_invalid() {
        STATE.with(|s| s.borrow_mut().hook = Some(h));
    }
}

// -------------------------------------------------------- what it reads

/// The microphone's mute, for the overlay and the tray.
fn hear_sound(ui: &Rc<Ui>) {
    let watch = ui.poster().ok().map(|poster| {
        audio::watch(move |state: &audio::State| {
            let muted = state.input.available && state.input.muted;
            poster.post_quiet(move || sound_changed(muted));
        })
    });
    STATE.with(|st| st.borrow_mut().sound = watch);
}

fn sound_changed(muted: bool) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on && s.mic_muted.replace(muted) != Some(muted)
    });
    if changed {
        super::microphone_mute::told(muted);
    }
}

/// The media sessions, while the Music page is shown.
fn hear_media(ui: &Rc<Ui>) {
    let shared = self::shared();
    let wanted = shared.pages.borrow().contains(&Page::Music);
    let has = STATE.with(|s| s.borrow().media.is_some());
    if wanted == has {
        return;
    }
    if !wanted {
        drop(STATE.with(|s| s.borrow_mut().media.take()));
        shared.track.borrow_mut().take();
        shared.art.borrow_mut().take();
        return;
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    let watch = media::Watch::start(move || {
        poster.post_quiet(media_changed);
    });
    STATE.with(|s| s.borrow_mut().media = watch);
}

fn media_changed() {
    let shared = self::shared();
    let got = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let track = s.media.as_ref().and_then(media::Watch::snapshot);
        let artwork = track.as_ref().and_then(|t| t.artwork.clone());
        let same = match (&s.artwork, &artwork) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        s.artwork = artwork.clone();
        s.on.then_some((track, (!same).then_some(artwork)))
    });
    let Some((track, art)) = got else {
        return;
    };
    *shared.track.borrow_mut() = track;
    if let Some(art) = art {
        *shared.art.borrow_mut() = art.as_deref().map(parts::image);
    }
    shared.changed(Changed::Media);
    refresh();
    fit();
}

/// Discord, while its page is shown and has an application.
fn hear_discord(ui: &Rc<Ui>) {
    let shared = self::shared();
    let wanted = shared.config.borrow().discord_id().map(str::to_owned);
    let has = STATE.with(|s| s.borrow().discord.as_ref().map(|d| d.0.clone()));
    if wanted == has {
        return;
    }
    let old = STATE.with(|s| {
        let mut s = s.borrow_mut();
        (s.discord.take(), s.pictures.take())
    });
    // Its thread ends with it; nothing of the state is held meanwhile.
    drop(old);
    *shared.discord.borrow_mut() = Seen::default();
    shared.changed(Changed::Discord);
    let Some(id) = wanted else {
        return;
    };
    let setup = setup(&id);
    let web = Arc::clone(&setup.web);
    let (Ok(poster), Ok(other)) = (ui.poster(), ui.poster()) else {
        return;
    };
    let client = Client::start(setup, move || {
        poster.post_quiet(discord_changed);
    });
    let pictures = Pictures::new(web, move || {
        other.post_quiet(pictures_came);
    });
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.discord = client.map(|c| (id, c));
        s.pictures = Some(pictures);
    });
    discord_changed();
}

fn discord_changed() {
    let shared = self::shared();
    let got = STATE.with(|s| {
        let s = s.borrow();
        s.discord.as_ref().map(|(_, c)| (c.seen(), c.messages()))
    });
    let Some((seen, messages)) = got else {
        return;
    };
    let status = shared.discord.borrow().status != seen.status;
    if *shared.discord.borrow() != seen {
        *shared.discord.borrow_mut() = seen;
        shared.changed(Changed::Discord);
        refresh();
        fit();
    }
    if status {
        super::island_page::discord_changed();
    }
    if let Some(m) = messages.into_iter().next_back() {
        message_came(m);
    }
}

fn pictures_came() {
    let shared = self::shared();
    shared.changed(Changed::Discord);
    shared.changed(Changed::Message);
    refresh();
    tint(false);
}

/// Mutes, deafens or leaves.
pub fn press(what: Press) {
    STATE.with(|s| {
        if let Some((_, c)) = &s.borrow().discord {
            c.press(what);
        }
    });
}

/// What Discord's `id` is reached with.
fn setup(id: &str) -> Setup {
    DISCORD.with(|d| {
        let d = d.borrow();
        d.as_ref().map_or_else(|| Setup::new(id), |made| made(id))
    })
}

/// Keeps the secret of the user's application where its sign-in is kept.
pub fn keep_secret(text: &str) {
    if let Err(e) = setup("").vault.write(Kept::Secret, text) {
        crate::log::error("discord", &e);
    }
}

/// Whether one is kept.
pub fn has_secret() -> bool {
    setup("").vault.read(Kept::Secret).is_some()
}

/// Asks Discord to let VANTA in.
pub fn connect() {
    STATE.with(|s| {
        if let Some((_, c)) = &s.borrow().discord {
            c.connect();
        }
    });
}

/// Ends what [`connect`] began.
pub fn cancel() {
    STATE.with(|s| {
        if let Some((_, c)) = &s.borrow().discord {
            c.cancel();
        }
    });
}

/// Signs out of Discord and forgets what it signed in with, also while the
/// island or its page is off.
pub fn disconnect() {
    let asked = STATE.with(|s| {
        let s = s.borrow();
        let client = s.discord.as_ref().map(|(_, c)| c.disconnect());
        client.is_some()
    });
    if !asked {
        forget(&super::island_page::saved().island.discord.client_id);
    }
}

/// Signs out of the application `id`, which is not the user's any more.
pub fn forget(id: &str) {
    client::sign_out(setup(id));
}

/// Whether the user is signed in with the application `id`.
pub fn signed_in(id: &str) -> bool {
    client::signed_in(&setup(id))
}

/// Plays, pauses or skips the track shown.
pub fn media_control(control: media::Control) {
    let track = self::shared().track.borrow().clone();
    STATE.with(|s| {
        if let (Some(w), Some(t)) = (&s.borrow().media, track) {
            w.send(&t, control);
        }
    });
}

/// Seeks the track shown to `fraction` of it.
pub fn media_seek(fraction: f64) {
    let track = self::shared().track.borrow().clone();
    STATE.with(|s| {
        if let (Some(w), Some(t)) = (&s.borrow().media, track) {
            let _ = w.seek(&t, fraction);
        }
    });
}

// ------------------------------------------------- the overlay's readings

/// Whether an overlay at `place` of `screen` stands where the island is:
/// its readings are to sit in the pill.
pub fn holds(screen: RECT, place: Place) -> bool {
    let in_games = self::shared().config.borrow().in_games;
    STATE.with(|s| {
        let s = s.borrow();
        place.at() == (0, -1)
            && s.on
            && (!s.away || in_games)
            && s.body.as_ref().is_some_and(|b| b.key.screen == screen)
    })
}

/// The overlay's readings for the pill, or none any more.
pub fn take_readings(guest: Option<Guest>) {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let guest = guest.filter(|_| s.on);
        let changed = s.guest != guest;
        s.guest = guest;
        changed
    });
    if changed {
        refresh();
    }
}

/// Whether the overlay's readings sit in the pill now.
pub fn has_readings() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.guest.is_some() && s.seen
    })
}

/// The overlay's reading of the second came: the game in front.
pub fn reading() {
    if on() {
        looked_away();
    }
}

/// A phase of the focus timer ended: an outline round the pill or the
/// panel, as round the overlay's plate.
pub fn pulse() {
    if !shows() {
        return;
    }
    let front = front();
    let shared = self::shared();
    let what = STATE.with(|s| {
        let s = s.borrow();
        let b = s.body.as_ref()?;
        Some((s.ui.upgrade()?, b.holder.clone(), b.target(&shared, front)))
    });
    let radius = match front {
        Some(_) => t::RADIUS,
        None => t::PILL_RADIUS,
    };
    if let Some((ui, holder, size)) = what {
        log_if(overlay::outline(&ui, &holder, size, radius));
    }
}

// ------------------------------------------------------ there, or not

/// A window fills the island's screen (a game, a video).
fn covered() -> bool {
    window()
        .and_then(|w| w.hwnd())
        .is_some_and(|hwnd| super::bar_full::covers(hwnd.0 as isize, super::bar_full::filled()))
}

/// Reads whether something takes the island's place; whether that changed.
fn look_away() -> bool {
    let away = overlay::playing() || covered();
    STATE.with(|s| std::mem::replace(&mut s.borrow_mut().away, away) != away)
}

fn looked_away() {
    if on() && look_away() {
        play_theme();
        refresh();
        overlay::refresh();
    }
}

/// What the pill has to say.
fn glance(shared: &Shared, clock: bool) -> Glance {
    let config = shared.config.borrow();
    let discord = shared.discord.borrow();
    if let Some(call) = &discord.call {
        let n = call.people.len();
        let shown = if n > t::SMALL_FACES {
            t::SMALL_FACES - 1
        } else {
            n
        };
        return Glance::Call {
            faces: call.people[..shown]
                .iter()
                .map(|p| Face {
                    name: p.name.clone(),
                    picture: p.picture.as_ref().and_then(|p| shared.face(p)),
                    speaking: p.speaking,
                })
                .collect(),
            more: n - shown,
            time: pages::call_time(shared),
        };
    }
    if shared.track.borrow().as_ref().is_some_and(|t| t.playing) {
        return Glance::Music {
            art: shared.art.borrow().clone(),
        };
    }
    if config.hide_idle || clock {
        Glance::Nothing
    } else {
        Glance::Time(overlay::clock_now())
    }
}

/// Shows what there is to show: the pill as large as it has to be, or
/// nothing.
pub fn refresh() {
    log_if(refresh_now());
}

fn refresh_now() -> Result<()> {
    let shared = self::shared();
    let in_games = shared.config.borrow().in_games;
    let (guest, factor, open, away) = STATE.with(|s| {
        let s = s.borrow();
        let size = shared.config.borrow().size.factor();
        (s.guest.clone(), size, s.open.is_some(), s.away)
    });
    let shown = Shown {
        glance: glance(&shared, guest.as_ref().is_some_and(|g| g.clock)),
        readings: guest.as_ref().map(|g| Readings {
            laid: g.laid.clone(),
            k: g.factor / factor,
        }),
    };
    let there = open || ((!away || in_games) && !shown.is_empty());
    let empty = shown.is_empty();
    // Nothing of the state is held while the pill draws: a face it lacks is
    // asked of it.
    let Some(body) = STATE.with(|s| s.borrow_mut().body.take()) else {
        return Ok(());
    };
    // Empty, it keeps what it showed while it goes.
    let drawn = if empty { Ok(()) } else { body.rest.show(shown) };
    body.keep_from_captures(guest.as_ref().is_some_and(|g| g.hidden));
    STATE.with(|s| s.borrow_mut().body = Some(body));
    drawn?;
    let was = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().seen, there));
    if there != was {
        if there {
            appear()?;
        } else {
            disappear();
        }
    } else if there && !open && out_of_size() {
        // Also when what it shows changed while the panel closed into it.
        spring(false)?;
    }
    count_time();
    Ok(())
}

impl Body {
    /// How large the plate is with `front` in front; none: at rest.
    fn target(&self, shared: &Shared, front: Option<Front>) -> (f32, f32) {
        match front {
            Some(f) => (t::WIDTH, pages::height(shared, f)),
            None => self.rest.size(),
        }
    }

    /// Keeps it out of recordings and screenshots while the overlay's
    /// readings, which are to be, sit in it.
    fn keep_from_captures(&self, hidden: bool) {
        let Some(hwnd) = self.window.hwnd() else {
            return;
        };
        let affinity = if hidden {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        // SAFETY: a window of this thread.
        if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, affinity) } {
            crate::log::error("island", &e);
        }
    }

    /// The window is there only where a plate of `size` and its ears are.
    fn cut(&self, size: (f32, f32)) {
        let k = self.key.scale;
        let middle = self.size.0 / 2.0;
        let strip = |half: f32, h: f32| RECT {
            left: ((middle - half) * k).floor().max(0.0) as i32,
            top: 0,
            right: ((middle + half) * k).ceil() as i32,
            bottom: (h * k).ceil() as i32,
        };
        let half = size.0 / 2.0;
        self.window.show_parts(Some(vec![
            strip(half, size.1),
            strip(half + t::EAR, t::EAR),
        ]));
    }
}

/// The pill comes down from the screen's edge.
fn appear() -> Result<()> {
    let Some((window, moving, rest)) =
        with_body(|b| (b.window.clone(), b.moving.clone(), b.rest.size()))
    else {
        return Ok(());
    };
    if STATE.with(|s| s.borrow().open.is_none()) {
        moving.size(Vector2 { X: rest.0, Y: 0.0 }, None)?;
    }
    window.show(false);
    raise(&window);
    with_body(|b| b.rest.run(true)).unwrap_or(Ok(()))?;
    spring(true)
}

fn disappear() {
    log_if(with_body(|b| b.rest.run(false)).unwrap_or(Ok(())));
    if let Some(window) = window() {
        window.hide();
    }
}

fn with_body<T>(f: impl FnOnce(&Body) -> T) -> Option<T> {
    STATE.with(|s| s.borrow().body.as_ref().map(f))
}

/// The plate springs to what is in front now; once it is still the window
/// is cut to it. `from_edge`: it comes from nothing.
fn spring(from_edge: bool) -> Result<()> {
    let front = front();
    let shared = self::shared();
    let Some((window, moving, size, before)) = with_body(|b| {
        let size = b.target(&shared, front);
        (
            b.window.clone(),
            b.moving.clone(),
            size,
            b.moving.target(vanta_ui::motion::Prop::Size),
        )
    }) else {
        return Ok(());
    };
    let Some(ui) = ui() else {
        return Ok(());
    };
    let motion = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.motions += 1;
        s.motions
    });
    // All of it while the panel moves: it goes past its end and back. A
    // pill that only changes its size leaves the rest of the window to what
    // is under it, clicks too.
    if from_edge || before[0] != size.0 || before[1] != size.1 {
        if STATE.with(|s| s.borrow().open.is_none()) {
            let over = t::PILL_OVER;
            with_body(|b| b.cut((size.0.max(before[0]) + over, size.1.max(before[1]) + over)));
        } else {
            window.show_parts(None);
        }
    }
    ui.motion().batch(
        || {
            moving.size(
                Vector2 {
                    X: size.0,
                    Y: size.1,
                },
                Some(POP),
            )
        },
        || {},
    )?;
    let now = move || STATE.with(|s| s.borrow().motions) == motion;
    moving.when_still(move || {
        if now() {
            still(0.0);
        }
    });
    // What is under a panel gets its clicks again as soon as it looks
    // closed.
    if STATE.with(|s| s.borrow().closing) {
        ui.after(t::CLOSED_AFTER, move || {
            if now() && STATE.with(|s| s.borrow().closing) {
                still(t::PILL_OVER);
            }
        })?;
    }
    Ok(())
}

/// The plate stands: the window is as large as it and `over`, and a panel
/// that closed is closed.
fn still(over: f32) {
    let front = front();
    let shared = self::shared();
    with_body(|b| {
        let (w, h) = b.target(&shared, front);
        b.cut((w + over, h + over));
    });
    let (closed, how) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let closed = s.closing;
        if closed {
            s.open = None;
            s.message = false;
            s.closing = false;
        }
        (closed, s.open)
    });
    match how {
        // What was under the pointer a moment ago may be cut away now, and
        // Windows says nothing of that.
        Some(How::Pointer) => check_pointer_later(),
        Some(_) => {}
        None if !pointer_inside() => pointer_left(),
        None => {}
    }
    if front.is_some() {
        // The pill's face is under the panel's.
        log_if(with_body(|b| b.rest.run(false)).unwrap_or(Ok(())));
    }
    if closed {
        closed_now();
    }
}

fn raise(window: &Window) {
    let Some(hwnd) = window.hwnd() else {
        return;
    };
    // SAFETY: z-order of this thread's own window.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

// ------------------------------------------------------ open and close

/// Opens the panel from the pill.
pub fn open(how: How) {
    if let Err(e) = open_now(how) {
        crate::log::error("island", &e);
        close();
    }
}

fn open_now(how: How) -> Result<()> {
    let shared = self::shared();
    let Some((was_open, was_message, closing)) = STATE.with(|s| {
        let s = s.borrow();
        (s.on && s.body.is_some()).then(|| (s.open.is_some(), s.message, s.closing))
    }) else {
        return Ok(());
    };
    let message = how == How::Message;
    if was_open && !closing && !was_message {
        return Ok(());
    }
    if !message && !(closing && !was_message) {
        // The page it opens on.
        let has = |page| match page {
            Page::Music => shared.track.borrow().is_some(),
            Page::Discord => shared.discord.borrow().call.is_some(),
        };
        let first = shared.config.borrow().opens_on_what_has(has);
        let i = shared.pages.borrow().iter().position(|p| *p == first);
        shared.current.set(i.unwrap_or(0));
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = Some(how);
        s.message = message;
        s.closing = false;
        s.leave += 1;
        s.messages += 1;
        s.hover += 1;
        if let Some(w) = &s.media {
            w.show_progress(!message);
        }
    });
    let front = front().unwrap_or(Front::Page(0));
    shared.changed(Changed::All);
    if let Some(p) = shared.built.borrow().clone() {
        if was_open && !closing {
            // The page comes in the message's place.
            p.turn(front)?;
        } else {
            p.opened(front)?;
        }
    }
    // It is there, whatever hid it.
    refresh_now()?;
    play_theme();
    tint(false);
    let Some((window, rest_fade, fade, through)) = with_body(|b| {
        (
            b.window.clone(),
            b.rest_fade.clone(),
            b.fade.clone(),
            b.key.through,
        )
    }) else {
        return Ok(());
    };
    if through {
        window.set_click_through(false);
    }
    raise(&window);
    rest_fade.opacity(0.0, Some(SNAP.scaled(LEAVE_SHARE)))?;
    fade.opacity_after(1.0, POP, overlay::reaches(POP, t::CONTENT_AT))?;
    spring(false)?;
    match how {
        How::Keys | How::Click => {
            window.take_foreground();
            let first = shared.built.borrow().as_ref().and_then(Pages::first);
            if let Some(n) = first {
                window.focus(Some(n), Some(how == How::Keys));
            }
        }
        How::Pointer => check_pointer_later(),
        How::Message => end_message_later(t::MESSAGE_FOR),
    }
    count_time();
    Ok(())
}

/// Closes the panel back into the pill.
pub fn close() {
    log_if(close_now());
}

fn close_now() -> Result<()> {
    let ready = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.open.is_none() || s.closing {
            return false;
        }
        s.closing = true;
        s.leave += 1;
        s.messages += 1;
        true
    });
    if !ready {
        return Ok(());
    }
    // Who wrote somewhere before goes on writing there.
    if let Some(w) = window() {
        w.give_foreground_back();
    }
    let shared = self::shared();
    if let Some(p) = shared.built.borrow().clone() {
        p.closing();
    }
    with_body(|b| b.rest.run(true)).unwrap_or(Ok(()))?;
    let Some((rest_fade, fade)) = with_body(|b| (b.rest_fade.clone(), b.fade.clone())) else {
        return Ok(());
    };
    // Its pages go at once; the pill's face comes as the panel reaches it.
    fade.opacity(0.0, Some(SNAP.scaled(LEAVE_SHARE)))?;
    rest_fade.opacity_after(1.0, SNAP, overlay::reaches(POP, t::CONTENT_AT))?;
    tint(false);
    spring(false)
}

/// The panel is closed: what only it needed ends, and what waited comes.
fn closed_now() {
    STATE.with(|s| {
        if let Some(w) = &s.borrow().media {
            w.show_progress(false);
        }
    });
    if let Some(p) = self::shared().built.borrow().clone() {
        log_if(p.closed());
    }
    with_body(|b| b.window.set_click_through(b.key.through));
    play_theme();
    let moved = look_away();
    refresh();
    if moved {
        overlay::refresh();
    }
    let waiting = STATE.with(|s| s.borrow_mut().waiting.take());
    if let Some((m, since)) = waiting {
        if since.elapsed() < t::MESSAGE_OLD {
            message_came(m);
        }
    }
}

/// The panel fits what its page shows now (a track without a length, a
/// call that began).
fn fit() {
    if !is_open() {
        return;
    }
    tint(false);
    if out_of_size() {
        log_if(spring(false));
    }
}

/// Whether the plate is, or goes to, another size than what is in front
/// wants.
fn out_of_size() -> bool {
    let front = front();
    let shared = self::shared();
    with_body(|b| {
        let (w, h) = b.target(&shared, front);
        let at = b.moving.target(vanta_ui::motion::Prop::Size);
        at[0] != w || at[1] != h
    }) == Some(true)
}

/// Opened by the pointer: closes once the pointer has been away from the
/// panel a moment.
fn check_pointer_later() {
    let Some(ui) = ui() else {
        return;
    };
    let leave = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.leave += 1;
        s.leave
    });
    let _ = ui.after(t::LEAVE_AFTER, move || {
        let here = STATE.with(|s| {
            let s = s.borrow();
            s.leave == leave && !s.closing && s.open == Some(How::Pointer)
        });
        if !here {
            return;
        }
        // A bar is being dragged: it ends first.
        // SAFETY: a plain read of a key.
        let held = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0;
        if held {
            check_pointer_later();
        } else if !pointer_inside() {
            close();
        }
    });
}

/// The pointer is on the pill or the panel.
fn pointer_inside() -> bool {
    let mut p = POINT::default();
    // SAFETY: `p` is ours.
    let read = unsafe { GetCursorPos(&mut p) }.is_ok();
    read && place()
        .is_some_and(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
}

/// The theme's video plays behind the island while it is open and nothing
/// is in its place (`04` S6, `08` §1).
fn play_theme() {
    let what = STATE.with(|s| {
        let s = s.borrow();
        let b = s.body.as_ref()?;
        Some((
            s.ui.upgrade()?,
            Rc::clone(&b.backing),
            s.open.is_some() && !s.away,
        ))
    });
    if let Some((ui, backing, on)) = what {
        if let Err(e) = backing.play(&ui, on) {
            crate::log::error("theme", &e);
        }
    }
}

/// The colour of what is in front, behind it; none under a theme.
fn tint(at_once: bool) {
    let front = front();
    let shared = self::shared();
    let field = front.map_or(Field::Nothing, |f| shared.field(f));
    let themed = with_body(|b| b.backing.look().is_some()).unwrap_or(false);
    let which = match field {
        Field::Nothing => None,
        Field::Music(_) => Some(0),
        Field::Call => Some(1),
        Field::Message(_) => Some(2),
    };
    let done = with_body(|b| -> Result<()> {
        for (i, tint) in b.tints.iter().enumerate() {
            let on = which == Some(i) && !themed;
            if on {
                tint.set(field)?;
            }
            tint.show(on, at_once)?;
        }
        Ok(())
    });
    log_if(done.unwrap_or(Ok(())));
}

/// The next (1) or the previous (-1) page, round from the ends.
pub fn turn(by: i32) {
    let shared = self::shared();
    let n = shared.pages.borrow().len();
    if n < 2 || !matches!(front(), Some(Front::Page(_))) {
        return;
    }
    let i = (shared.current.get() as i32 + by).rem_euclid(n as i32) as usize;
    show_page(i);
}

/// Shows page `i` of the shown ones.
pub fn show_page(i: usize) {
    let shared = self::shared();
    if i == shared.current.get() || i >= shared.pages.borrow().len() {
        return;
    }
    shared.current.set(i);
    if let Some(p) = shared.built.borrow().clone() {
        log_if(p.turn(Front::Page(i)));
    }
    fit();
    count_time();
}

// ---------------------------------------------------------- a message

/// A direct message came: it drops from the island, unless the user has
/// the panel open (then once it closes) or wants none.
fn message_came(m: Message) {
    let shared = self::shared();
    let config = shared.config.borrow().clone();
    if !config.discord.messages || !on() {
        return;
    }
    let (open, message, away) = STATE.with(|s| {
        let s = s.borrow();
        (s.open.is_some(), s.message, s.away)
    });
    if away && !config.in_games {
        return;
    }
    if open && !message {
        STATE.with(|s| s.borrow_mut().waiting = Some((m, Instant::now())));
        return;
    }
    *shared.message.borrow_mut() = Some(m);
    if open && is_open() {
        // The next one, in the place of the one that shows.
        shared.changed(Changed::Message);
        tint(false);
        STATE.with(|s| s.borrow_mut().messages += 1);
        end_message_later(t::MESSAGE_FOR);
        return;
    }
    open_message();
}

fn open_message() {
    self::open(How::Message);
}

/// The message goes after `wait`, later while the pointer is on it.
fn end_message_later(wait: Duration) {
    let Some(ui) = ui() else {
        return;
    };
    let count = STATE.with(|s| s.borrow().messages);
    let _ = ui.after(wait, move || {
        let same = STATE.with(|s| {
            let s = s.borrow();
            s.messages == count && s.open == Some(How::Message)
        });
        if !same {
            return;
        }
        if pointer_inside() {
            end_message_later(t::TICK);
        } else {
            close();
        }
    });
}

// ------------------------------------------------------------- the time

/// How long until what shows the time is to be drawn again; none when
/// nothing does.
fn next_look(shared: &Shared) -> Option<Duration> {
    if !shows() {
        return None;
    }
    let of_second = |since: Duration| {
        Duration::from_secs(1).saturating_sub(Duration::from_nanos(u64::from(since.subsec_nanos())))
            + Duration::from_millis(5)
    };
    let call = shared.discord.borrow().call.as_ref().and_then(|c| c.since);
    if let Some(since) = call {
        return Some(of_second(since.elapsed()));
    }
    let music = matches!(front(), Some(Front::Page(n)) if shared.pages.borrow().get(n) == Some(&Page::Music));
    let track = shared.track.borrow();
    if music
        && track
            .as_ref()
            .is_some_and(|t| t.playing && t.timeline.is_some())
    {
        return Some(t::TICK);
    }
    let time = resting().is_some_and(|s| matches!(s.glance, Glance::Time(_)));
    time.then(|| {
        let seconds = u64::from(super::clock::now().second).min(59);
        Duration::from_secs(60 - seconds) + Duration::from_millis(50)
    })
}

/// Waits for the next second or minute that shows.
fn count_time() {
    let Some(ui) = ui() else {
        return;
    };
    let shared = self::shared();
    let wait = next_look(&shared);
    let armed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(wait) = wait else {
            s.due = None;
            s.tick += 1;
            return None;
        };
        let at = Instant::now() + wait;
        // One waits already, and no longer than this.
        if s.due.is_some_and(|due| due <= at) {
            return None;
        }
        s.due = Some(at);
        s.tick += 1;
        Some((wait, s.tick))
    });
    let Some((wait, count)) = armed else {
        return;
    };
    let _ = ui.after(wait, move || {
        let same = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let same = s.tick == count;
            if same {
                s.due = None;
            }
            same
        });
        if same {
            if is_open() {
                self::shared().changed(Changed::Second);
            }
            refresh();
        }
    });
}

/// The focus timer started, paused, skipped or stopped: its phase end is
/// waited for (the only timer it has, while it runs). The widgets panel
/// runs it with the island off (`04` S7): then the UI is the panel's.
pub fn timer_changed() {
    let Some(ui) = ui().or_else(Ui::current) else {
        return;
    };
    let shared = self::shared();
    let due = shared.timer().ends_at();
    let count = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.timer_due += 1;
        s.timer_due
    });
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

// ----------------------------------------------------------- the window

/// The main screen, its top as Windows' work area has it (a bar at the top
/// keeps its strip: the island hangs from the bar), and its scale.
fn screen() -> Option<(RECT, i32, f32)> {
    let (monitor, rect) = super::bar::monitors().into_iter().next()?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a plain query with a buffer of the right size.
    let read = unsafe { GetMonitorInfoW(HMONITOR(monitor.0), &mut info) }.as_bool();
    let top = if read { info.rcWork.top } else { rect.top };
    Some((rect, top, super::bar::monitor_scale(monitor)))
}

/// What the window is made for now.
fn key_now() -> Option<BodyKey> {
    let (screen, top, scale) = screen()?;
    let shared = self::shared();
    let config = shared.config.borrow();
    let scale = scale * config.size.factor();
    let half = ((t::WIDTH / 2.0 + t::EAR + t::MARGIN) * scale).ceil() as i32;
    let middle = (screen.left + screen.right) / 2;
    let pages = shared.pages.borrow().clone();
    Some(BodyKey {
        window: RECT {
            left: (middle - half).max(screen.left),
            top,
            right: (middle + half).min(screen.right),
            bottom: top + ((t::TALLEST + t::MARGIN) * scale).ceil() as i32,
        },
        screen,
        scale,
        glass: config.glass,
        pages,
        language: config.language,
        through: config.trigger == Trigger::Shortcut,
    })
}

/// The window as the settings and the screen are now, made again when they
/// changed.
fn ensure(ui: &Rc<Ui>) -> Result<()> {
    let Some(key) = key_now() else {
        return Ok(());
    };
    if with_body(|b| b.key == key) == Some(true) {
        return Ok(());
    }
    let old = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = None;
        s.message = false;
        s.closing = false;
        s.seen = false;
        s.over = false;
        s.motions += 1;
        s.leave += 1;
        s.messages += 1;
        if let Some(w) = &s.media {
            w.show_progress(false);
        }
        s.body.take()
    });
    if let Some(b) = old {
        b.window.close();
    }
    let body = make(ui, key)?;
    STATE.with(|s| s.borrow_mut().body = Some(body));
    Ok(())
}

/// The screen changed, or what is beside the island on it.
fn screen_changed() {
    let Some(ui) = ui() else {
        return;
    };
    let _ = ui.after(Duration::ZERO, || {
        let Some(ui) = self::ui() else {
            return;
        };
        if on() && with_body(|b| Some(&b.key) == key_now().as_ref()) != Some(true) {
            log_if(ensure(&ui));
            look_away();
            refresh();
            overlay::refresh();
        }
    });
}

fn make(ui: &Rc<Ui>, key: BodyKey) -> Result<Body> {
    let shared = self::shared();
    let scale = key.scale;
    let size = (
        (key.window.right - key.window.left) as f32 / scale,
        (key.window.bottom - key.window.top) as f32 / scale,
    );
    let side = (size.0 - t::WIDTH) / 2.0;
    shared.area.set(Insets {
        start: side,
        top: 0.0,
        end: side,
        bottom: 0.0,
    });
    // A window the pointer can go through is made another way.
    let window = if key.through {
        Window::overlay(ui, key.window, Theme::Dark, scale)?
    } else {
        Window::island(ui, key.window, Theme::Dark, scale)?
    };
    window.set_title(words::tr("VANTA island"))?;
    if key.glass != vanta_core::bar_look::Glass::Solid {
        window.use_host_backdrop();
    }
    let c = ui.compositor();
    let holder = c.CreateContainerVisual()?;
    holder.SetAnchorPoint(Vector2 { X: 0.5, Y: 0.0 })?;
    holder.SetOffset(Vector3 {
        X: size.0 / 2.0,
        Y: 0.0,
        Z: 0.0,
    })?;
    let rest_size = (t::PILL_MIN, t::PILL);
    holder.SetSize(Vector2 {
        X: rest_size.0,
        Y: rest_size.1,
    })?;
    window.root().Children()?.InsertAtBottom(&holder)?;
    let moving = Animated::new(ui.motion(), &holder.cast::<Visual>()?)?;

    // The glass runs past the screen's edge by its corners: it is fused to
    // it, and its corners are only at its foot.
    let run = t::RADIUS;
    let glass = glass::Plate::new(
        ui,
        Material::new(super::bar_parts::kind(key.glass)),
        Backdrop::Host,
        t::PILL_RADIUS,
        Theme::Dark,
        scale,
    )?;
    glass.show_shadow(false)?;
    glass.show_frame(ui, glass::contrast_theme().is_some())?;
    glass.set_size(ui, rest_size.0, rest_size.1 + run)?;
    glass.follow_size(ui)?;
    glass.follow_radius(
        ui,
        Some([
            (t::PILL + run, t::PILL_RADIUS),
            (t::MESSAGE + run, t::RADIUS),
        ]),
    )?;
    let gv = glass.visual();
    gv.SetOffset(Vector3 {
        X: 0.0,
        Y: -run,
        Z: 0.0,
    })?;
    let follow = ui.motion().expression(
        &format!("h.Size + Vector2(0, {run:.3})"),
        &[("h", &holder.cast::<CompositionObject>()?)],
    )?;
    gv.StartAnimation(&HSTRING::from("Size"), &follow)?;
    holder.Children()?.InsertAtBottom(gv)?;
    let themes = STATE.with(|s| s.borrow().themes.clone());
    let backing = super::theme::Backing::new(
        ui,
        &themes,
        &glass,
        super::theme::Place::Island,
        &[
            (rest_size.0, rest_size.1 + run),
            (t::WIDTH, t::TALLEST + run),
        ],
        super::theme::dimmest(),
        themed,
    )?;
    let themed = backing.look();
    glass.set_ears(ui, themed.is_none().then_some((t::EAR, run)))?;
    // Each page's colour, inside the plate's corners, under what it shows.
    let tints = {
        let layer = c.CreateContainerVisual()?;
        layer.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        glass.backing().Children()?.InsertAtTop(&layer)?;
        let one = || Tint::new(ui, &layer, words::is_arabic());
        [one()?, one()?, one()?]
    };

    // The pill's face, cut to the plate while it grows or shrinks.
    let face = c.CreateContainerVisual()?;
    face.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
    face.SetClip(&c.CreateInsetClip()?)?;
    holder.Children()?.InsertAtTop(&face)?;
    let rest = Rest::new(ui, scale, &face)?;
    let rest_fade = Animated::new(ui.motion(), &face.cast::<Visual>()?)?;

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
        words::direction(),
        super::menu::words(),
        build,
        themed.map(|l| accent_of(l.accent)),
    )?;
    view.on_input(|_, event| {
        if let Event::Key(_, chord) = event {
            if chord.mods == vanta_ui::input::Mods::NONE {
                let rtl = words::is_arabic();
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
    let (w, hh) = size;
    let beside = format!("({w:.3} - h.Size.X) / 2");
    let mut clip_follow = Vec::new();
    for (prop, text) in [
        ("LeftInset", beside.clone()),
        ("RightInset", beside),
        ("BottomInset", format!("{hh:.3} - h.Size.Y")),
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
    hear(&window);
    let appbar = window.hwnd().and_then(|h| AppBar::register(h, APPBAR));
    Ok(Body {
        key,
        window,
        view,
        size,
        holder,
        moving,
        glass,
        _follow: follow,
        backing,
        rest,
        rest_fade,
        fade,
        tints,
        _clip: clip,
        _clip_follow: clip_follow,
        _appbar: appbar,
    })
}

/// The theme behind the island gave it new colours (none: no theme): its
/// widgets are built again with its accent, their micro-plates and their
/// text's shadow.
fn themed(look: Option<&vanta_core::theme::Look>) {
    // While the window is being made it takes them itself.
    let what = STATE
        .try_with(|s| {
            let s = s.try_borrow().ok()?;
            let b = s.body.as_ref()?;
            Some((s.ui.upgrade()?, b.view.clone(), b.glass.clone()))
        })
        .ok()
        .flatten();
    if let Some((ui, view, glass)) = what {
        log_if(view.set_themed(look.map(|l| accent_of(l.accent))));
        opened_again();
        log_if(glass.set_ears(&ui, look.is_none().then_some((t::EAR, t::RADIUS))));
        tint(true);
    }
}

fn accent_of(rgb: [u8; 3]) -> vanta_ui::tokens::Color {
    vanta_ui::tokens::Color::rgb(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}

/// Pages built again while the panel is open are told that it is.
fn opened_again() {
    let built = self::shared().built.borrow().clone();
    if let (Some(p), Some(front)) = (built, front()) {
        log_if(p.opened(front));
    }
}

/// Builds the pages again, in other colours or fonts (soon, out of the
/// input's way).
pub fn rebuild() {
    let Some(ui) = ui() else {
        return;
    };
    let _ = ui.after(Duration::ZERO, move || {
        let Some((ui, view, glass)) = STATE.with(|s| {
            let s = s.borrow();
            let b = s.body.as_ref()?;
            Some((s.ui.upgrade()?, b.view.clone(), b.glass.clone()))
        }) else {
            return;
        };
        log_if(glass.show_frame(&ui, glass::contrast_theme().is_some()));
        let focused = view.window().focused().is_some();
        if let Err(e) = view.restyle(view.theme(), view.direction(), super::menu::words()) {
            crate::log::error("island", &e);
            return;
        }
        opened_again();
        let built = self::shared().built.borrow().clone();
        let first: Option<NodeId> = built.and_then(|p| p.first());
        if let (true, true, Some(n)) = (focused, is_open(), first) {
            view.window().focus(Some(n), Some(false));
        }
        // The pill too. Nothing of the state is held while it draws.
        if let Some(body) = STATE.with(|s| s.borrow_mut().body.take()) {
            let drawn = body.rest.again();
            STATE.with(|s| s.borrow_mut().body = Some(body));
            log_if(drawn);
        }
        refresh();
    });
}

/// What the window hears beside its widgets: the pointer on the pill and
/// leaving, going elsewhere, the wheel, and Windows' notices.
fn hear(window: &Window) {
    window.on_message(WM_MOUSEMOVE, |_, _| pointer_moved());
    window.on_message(WM_MOUSELEAVE, |_, _| {
        pointer_left();
        if STATE.with(|s| s.borrow().open) == Some(How::Pointer) {
            check_pointer_later();
        }
    });
    window.on_message(WM_LBUTTONUP, |_, _| clicked());
    window.on_message(WM_ACTIVATE, |wparam, _| {
        // WA_INACTIVE: the user went elsewhere.
        let held = matches!(
            STATE.with(|s| s.borrow().open),
            Some(How::Keys | How::Click)
        );
        if wparam & 0xFFFF == 0 && held {
            close();
        }
    });
    for msg in [WM_MOUSEWHEEL, WM_MOUSEHWHEEL] {
        window.on_message(msg, move |wparam, _| wheel(msg, wparam));
    }
    window.on_message(APPBAR, |code, _| {
        if code == ABN_FULLSCREENAPP as usize {
            if let Some(ui) = Ui::current() {
                let _ = ui.after(Duration::ZERO, looked_away);
            }
        }
    });
    window.on_message(WM_DISPLAYCHANGE, |_, _| screen_changed());
    window.on_message(WM_SETTINGCHANGE, |wparam, _| {
        if wparam == SPI_SETWORKAREA.0 as usize {
            screen_changed();
        }
    });
}

/// The pointer is not on the pill any more.
fn pointer_left() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.over = false;
        s.hover += 1;
    });
}

/// Whether the pointer is beside the closed pill: the window is a little
/// larger than it while it moves.
fn beside() -> bool {
    STATE.with(|s| s.borrow().open.is_none()) && !pointer_inside()
}

/// The pointer moved on the pill or the panel.
fn pointer_moved() {
    if beside() {
        pointer_left();
        return;
    }
    let start = STATE.with(|s| {
        let mut s = s.borrow_mut();
        // It came back before the panel closed.
        s.leave += 1;
        if s.over || s.open.is_some() {
            return None;
        }
        s.over = true;
        s.hover += 1;
        let hover = s.shared.config.borrow().trigger == Trigger::Hover;
        hover.then_some((s.hover, s.ui.upgrade()?))
    });
    let Some((hover, ui)) = start else {
        return;
    };
    let _ = ui.after(HOVER_INTENT, move || {
        let still = STATE.with(|s| {
            let s = s.borrow();
            s.hover == hover && s.over && s.open.is_none()
        });
        if still && pointer_inside() {
            open(How::Pointer);
        }
    });
}

/// A click: on the pill it opens it, on a message it sends it away.
fn clicked() {
    if beside() {
        return;
    }
    let (open, message, trigger) = STATE.with(|s| {
        let s = s.borrow();
        let trigger = s.shared.config.borrow().trigger;
        (s.open.is_some(), s.message, trigger)
    });
    if open {
        if message {
            close();
        }
        return;
    }
    match trigger {
        // The pointer is on it: it closes as it does when the pointer alone
        // opens it.
        Trigger::Hover => self::open(How::Pointer),
        Trigger::Click => self::open(How::Click),
        Trigger::Shortcut => {}
    }
}

/// The wheel over the panel turns its pages.
fn wheel(msg: u32, wparam: usize) {
    let delta = ((wparam >> 16) & 0xFFFF) as i16;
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
