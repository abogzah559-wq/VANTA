//! Inside the island's panel (`04` S4): a row of small tabs at its top, a
//! settings button at the other end, and under them the page in front:
//! what plays, or the voice channel the user is in. A direct message shows
//! in the same place, alone.
//!
//! Every page shown is built, each in a sheet of its own; the one in
//! front shows and takes input, the others are transparent and out of
//! the window's map. Turning goes as `02` §8's pages do: the page that
//! goes fades, the one that comes rises. What a page shows comes from
//! the [`Shared`] it was made with (the island's own, or the Island page's
//! sample), told by [`Pages::changed`].

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Instant;

use vanta_core::island::Page;
use vanta_shell::media;
use vanta_ui::icon::{self, Icon};
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Insets, Kind, NodeId, Props, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::text::{Para, Style, TextAlign};
use vanta_ui::tokens::{Color, WHITE};
use vanta_ui::view::Builder;
use vanta_ui::widgets::picture::draw_pixels_round;
use vanta_ui::widgets::{Access, Context, Widget, CLEAR};
use vanta_ui::window::Window;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{ContainerVisual, Visual};

use super::island::{self, Shared};
use super::island_parts::{self as parts, ink, Key, Paint, Painted, Running, Seek, Sign};
use super::island_words::{tr, trf};
use super::tokens::island as t;
use crate::discord::call::{Call, Person, Press};
use crate::discord::client::{Status, Trouble};

/// What changed, for the pages that show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    All,
    Media,
    Discord,
    Message,
    /// A second passed (the track's place, the call's clock).
    Second,
}

/// What is in front in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// The `n`th of the pages shown.
    Page(usize),
    Message,
}

/// A page's widgets, and how it hears what changed.
trait Sheet {
    /// Every widget, in the order they are shown.
    fn widgets(&self) -> Vec<Rc<dyn Widget>>;
    /// Those of them that take input now.
    fn live(&self) -> Vec<Rc<dyn Widget>> {
        self.widgets()
    }
    fn changed(&self, shared: &Shared, what: Changed) -> Result<()>;
    /// Its lines that run when they are long.
    fn lines(&self) -> Vec<&Running>;
    /// What takes the keys first when the panel opens with them.
    fn first(&self) -> Option<NodeId> {
        None
    }
}

/// How a part of a page is drawn from what the pages show.
fn paint(
    shared: &Rc<Shared>,
    f: impl Fn(&Shared, &Context, &ID2D1DeviceContext, (f32, f32)) -> Result<()> + 'static,
) -> Paint {
    let shared = Rc::downgrade(shared);
    Rc::new(move |cx, dc, w, h| match shared.upgrade() {
        Some(shared) => f(&shared, cx, dc, (w, h)),
        None => Ok(()),
    })
}

/// A widget as the pages keep it: typed, and as a widget.
fn keep<W: Widget + Clone + 'static>(w: &W, all: &mut Vec<Rc<dyn Widget>>) {
    all.push(Rc::new(w.clone()));
}

/// Puts `node` in `into`, `start` from its start and `top` from its top.
fn put(tree: &mut Tree, into: NodeId, (start, top): (f32, f32), node: NodeId) {
    let at = tree.add(
        Kind::Padding(Insets {
            start,
            top,
            ..Insets::all(0.0)
        }),
        Props::aligned(Align::Start, Align::Start),
    );
    tree.append(at, node);
    tree.append(into, at);
}

/// From the panel's start to something `w` wide that is `x` from its left
/// in both directions (a player's buttons and its bar do not turn round).
fn from_left(cx: &Context, x: f32, w: f32) -> f32 {
    if cx.rtl() {
        t::WIDTH - x - w
    } else {
        x
    }
}

/// An icon and its word in the middle of a button.
fn labelled(
    cx: &Context,
    dc: &ID2D1DeviceContext,
    icon: Option<Icon>,
    word: &str,
    (w, h): (f32, f32),
    colour: Color,
) -> Result<()> {
    let l = cx.text.layout(
        word,
        Style::BODY_STRONG,
        Para::new(cx.direction).single_line(),
        f32::INFINITY,
    )?;
    let (side, gap) = if icon.is_some() {
        (18.0, 9.0)
    } else {
        (0.0, 0.0)
    };
    let all = side + gap + l.size().w;
    let start = ((w - all) / 2.0).max(0.0);
    let (at, words) = if cx.rtl() {
        (w - start - side, start)
    } else {
        (start, start + side + gap)
    };
    if let Some(icon) = icon {
        icon::draw(
            dc,
            icon,
            (cx.snap(at), cx.snap((h - side) / 2.0)),
            side,
            colour,
            cx.direction,
        )?;
    }
    l.draw(
        dc,
        words,
        h / 2.0 + l.cap_height() / 2.0 - l.baseline(),
        colour,
    )
}

/// A page's own visual and, in it, what fades when it turns.
struct Holder {
    node: NodeId,
    visual: ContainerVisual,
    holds: ContainerVisual,
    moves: RefCell<Option<Animated>>,
}

impl Holder {
    fn new(cx: &Context, tree: &mut Tree, deck: NodeId) -> Result<Self> {
        let node = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(deck, node);
        let c = cx.ui.compositor();
        Ok(Self {
            node,
            visual: c.CreateContainerVisual()?,
            holds: c.CreateContainerVisual()?,
            moves: RefCell::default(),
        })
    }

    fn show(&self, cx: &Context, tree: &Tree, scene: &mut Scene, front: bool) -> Result<()> {
        self.visual.Children()?.InsertAtTop(&self.holds)?;
        scene.show_holding(tree, self.node, &self.visual, &self.holds)?;
        self.holds.SetOpacity(if front { 1.0 } else { 0.0 })?;
        let moves = Animated::new(cx.ui.motion(), &self.holds.cast::<Visual>()?)?;
        *self.moves.borrow_mut() = Some(moves);
        Ok(())
    }

    fn turn(&self, on: bool) -> Result<()> {
        match self.moves.borrow().as_ref() {
            Some(m) if on => m.page_in(),
            Some(m) => m.page_out(|| {}),
            None => Ok(()),
        }
    }

    fn set(&self, on: bool) -> Result<()> {
        if let Some(m) = self.moves.borrow().as_ref() {
            m.offset(windows_numerics::Vector3::default(), None)?;
            m.opacity(if on { 1.0 } else { 0.0 }, None)?;
        }
        Ok(())
    }
}

/// The panel's inside (see the module).
#[derive(Clone)]
pub struct Pages(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    /// The panel's place in the window: all of it is under it.
    area: NodeId,
    shared: Weak<Shared>,
    /// The pages shown, and the message after them.
    holders: Vec<Holder>,
    sheets: Vec<Box<dyn Sheet>>,
    /// The tabs and the settings button, over every page but the message.
    bar: Holder,
    tabs: Vec<Key>,
    settings: Key,
    front: Cell<Front>,
    /// The panel is open: its widgets take input.
    open: Cell<bool>,
}

/// A page's name.
pub fn page_name(page: Page) -> &'static str {
    match page {
        Page::Music => "Music",
        Page::Discord => "Discord",
    }
}

/// How high the panel is with `front` in front of what is known now.
pub fn height(shared: &Shared, front: Front) -> f32 {
    let page = match front {
        Front::Message => return t::MESSAGE,
        Front::Page(n) => shared.pages.borrow().get(n).copied(),
    };
    match page {
        Some(Page::Discord) if shared.discord.borrow().call.is_some() => t::CALL,
        Some(Page::Discord) => t::MUSIC_SHORT,
        _ if shared.track.borrow().as_ref().is_some_and(|t| t.lasts) => t::MUSIC,
        _ => t::MUSIC_SHORT,
    }
}

/// The track's place and length, seconds, and whether one may seek, of a
/// track that says how long it is.
fn length(shared: &Shared) -> Option<(f64, f64, bool)> {
    let track = shared.track.borrow();
    let line = track.as_ref()?.timeline?;
    let all = line.duration.as_secs_f64();
    (all >= 1.0).then(|| {
        let at = line.position_at(Instant::now()).as_secs_f64();
        (at, all, line.seekable())
    })
}

impl Pages {
    /// Builds the pages `shared` shows, in the panel's place in the
    /// window (`shared.area`).
    pub fn build(b: &mut Builder, shared: &Rc<Shared>) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let page = b.page();
        Self::make(&cx, b.tree(), page, shared)
    }

    /// The same in `page`, a node of `tree` (the Island page's stage has a
    /// tree of its own).
    pub fn make(
        cx: &Rc<Context>,
        tree: &mut Tree,
        page: NodeId,
        shared: &Rc<Shared>,
    ) -> Result<Self> {
        let cx = Rc::clone(cx);
        let fill = || Props::aligned(Align::Stretch, Align::Stretch);
        let area = tree.add(Kind::Padding(shared.area.get()), fill());
        tree.append(page, area);
        let deck = tree.add(Kind::Overlay, fill());
        tree.append(area, deck);
        let shown = shared.pages.borrow().clone();
        let mut holders = Vec::new();
        let mut sheets: Vec<Box<dyn Sheet>> = Vec::new();
        for p in &shown {
            let holder = Holder::new(&cx, tree, deck)?;
            let at = holder.node;
            holders.push(holder);
            sheets.push(match p {
                Page::Music => Box::new(Music::new(&cx, tree, at, shared)?),
                Page::Discord => Box::new(Discord::new(&cx, tree, at, shared)?),
            });
        }
        let holder = Holder::new(&cx, tree, deck)?;
        sheets.push(Box::new(Message::new(&cx, tree, holder.node, shared)?));
        holders.push(holder);

        let bar = Holder::new(&cx, tree, deck)?;
        let mut tabs = Vec::new();
        for (i, p) in shown.iter().enumerate() {
            let page = *p;
            let tab = Key::new(
                &cx,
                tree,
                t::TAB,
                tr(page_name(page)),
                true,
                paint(shared, move |shared, cx, dc, (w, h)| {
                    let front = shared.pages.borrow().get(shared.current.get()) == Some(&page);
                    let colour = ink(cx, if front { 1.0 } else { 0.55 });
                    let s = t::TAB_ICON;
                    let (x, y) = (cx.snap((w - s) / 2.0), cx.snap((h - s) / 2.0));
                    match page {
                        Page::Music => {
                            icon::draw(dc, Icon::EighthNotes, (x, y), s, colour, cx.direction)
                        }
                        Page::Discord => parts::draw_mark(dc, (x, y), s, cx.scale, colour.a),
                    }
                }),
            )?;
            tab.on_invoke(move || island::show_page(i));
            let x = t::TABS_SIDE + i as f32 * (t::TAB.0 + t::TAB_GAP);
            put(tree, bar.node, (x, t::TABS_TOP), tab.node());
            tabs.push(tab);
        }
        let settings = Key::new(
            &cx,
            tree,
            t::TAB,
            tr("Island settings"),
            true,
            Rc::new(|cx, dc, w, h| {
                let s = t::TAB_ICON;
                icon::draw(
                    dc,
                    Icon::Settings,
                    (cx.snap((w - s) / 2.0), cx.snap((h - s) / 2.0)),
                    s,
                    ink(cx, 0.55),
                    cx.direction,
                )
            }),
        )?;
        settings.on_invoke(|| {
            if let Err(e) = island::settings() {
                crate::log::error("island", &e);
            }
        });
        let x = t::WIDTH - t::TABS_SIDE - t::TAB.0;
        put(tree, bar.node, (x, t::TABS_TOP), settings.node());
        let pages = Self(Rc::new(Inner {
            cx,
            area,
            shared: Rc::downgrade(shared),
            holders,
            sheets,
            bar,
            tabs,
            settings,
            front: Cell::new(Front::Page(shared.current.get())),
            open: Cell::new(shared.sample),
        }));
        pages.run(shared.sample.then(|| pages.current()))?;
        Ok(pages)
    }

    /// The long lines of the sheet `seen` run, all others stand.
    fn run(&self, seen: Option<usize>) -> Result<()> {
        for (i, sheet) in self.0.sheets.iter().enumerate() {
            for line in sheet.lines() {
                line.hold(seen != Some(i))?;
            }
        }
        Ok(())
    }

    /// The sheet in front.
    fn current(&self) -> usize {
        let message = self.0.sheets.len() - 1;
        match self.0.front.get() {
            Front::Message => message,
            Front::Page(n) => n.min(message.saturating_sub(1)),
        }
    }

    /// Tells the pages what changed.
    pub fn changed(&self, what: Changed) -> Result<()> {
        let Some(shared) = self.0.shared.upgrade() else {
            return Ok(());
        };
        for sheet in &self.0.sheets {
            sheet.changed(&shared, what)?;
        }
        Ok(())
    }

    /// The panel opens on `front`.
    pub fn opened(&self, front: Front) -> Result<()> {
        self.0.front.set(front);
        self.0.open.set(true);
        let current = self.current();
        for (i, h) in self.0.holders.iter().enumerate() {
            h.set(i == current)?;
        }
        self.0.bar.set(front != Front::Message)?;
        self.marks()?;
        self.run(Some(current))?;
        self.0.cx.remap();
        Ok(())
    }

    /// It is closed: nothing in it moves any more.
    pub fn closed(&self) -> Result<()> {
        self.run(None)
    }

    /// The panel closes: nothing in it takes input any more.
    pub fn closing(&self) {
        if self.0.open.replace(false) {
            self.0.cx.remap();
        }
    }

    /// Turns to `front`.
    pub fn turn(&self, front: Front) -> Result<()> {
        let me = &self.0;
        let from = self.current();
        let was = me.front.replace(front);
        let to = self.current();
        if from == to {
            return Ok(());
        }
        if let Some(h) = me.holders.get(from) {
            h.turn(false)?;
        }
        if let Some(h) = me.holders.get(to) {
            h.turn(true)?;
        }
        self.run(Some(to))?;
        if (was == Front::Message) != (front == Front::Message) {
            me.bar.turn(front != Front::Message)?;
        }
        self.marks()?;
        me.cx.remap();
        Ok(())
    }

    /// The tab of the page in front has a plate.
    fn marks(&self) -> Result<()> {
        let current = self.current();
        for (i, tab) in self.0.tabs.iter().enumerate() {
            tab.set_fill(if i == current { t::TAB_FILL } else { CLEAR })?;
            tab.repaint()?;
        }
        Ok(())
    }

    /// What takes the keys first in the page in front.
    pub fn first(&self) -> Option<NodeId> {
        self.0.sheets.get(self.current()).and_then(|s| s.first())
    }

    /// Everything, in the order it is shown and read out.
    fn all(&self) -> Vec<Rc<dyn Widget>> {
        let mut out = self.frame();
        for s in &self.0.sheets {
            out.extend(s.widgets());
        }
        out
    }

    fn frame(&self) -> Vec<Rc<dyn Widget>> {
        let mut out = Vec::new();
        for tab in &self.0.tabs {
            keep(tab, &mut out);
        }
        keep(&self.0.settings, &mut out);
        out
    }

    /// What takes input now.
    fn live(&self) -> Vec<Rc<dyn Widget>> {
        if !self.0.open.get() {
            return Vec::new();
        }
        let mut out = if self.0.front.get() == Front::Message {
            Vec::new()
        } else {
            self.frame()
        };
        if let Some(s) = self.0.sheets.get(self.current()) {
            out.extend(s.live());
        }
        out
    }
}

impl Widget for Pages {
    fn node(&self) -> NodeId {
        self.0.area
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let current = self.current();
        for (i, h) in me.holders.iter().enumerate() {
            h.show(&me.cx, tree, scene, i == current)?;
        }
        me.bar
            .show(&me.cx, tree, scene, me.front.get() != Front::Message)?;
        for w in self.all() {
            w.show(tree, scene)?;
        }
        self.marks()?;
        self.changed(Changed::All)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        for w in self.all() {
            w.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for w in self.live() {
            w.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        for w in self.live() {
            if w.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        for w in self.live() {
            w.access(out);
        }
    }
}

/// What plays: its artwork, title and artist, the player's three buttons,
/// and the track's place where the player says it.
#[derive(Clone)]
struct Music(Rc<MusicInner>);

struct MusicInner {
    art: Painted,
    title: Running,
    artist: Running,
    previous: Key,
    toggle: Key,
    next: Key,
    seek: Seek,
}

impl Music {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let art = Painted::new(
            cx,
            tree,
            (t::ART, t::ART),
            paint(shared, |shared, cx, dc, (w, h)| {
                if let Some(a) = shared.art.borrow().as_ref() {
                    return draw_pixels_round(dc, a, (0.0, 0.0, w, h), t::ART_RADIUS);
                }
                parts::rounded(dc, (0.0, 0.0, w, h), t::ART_RADIUS, t::KEY_FILL)?;
                parts::note(dc, (w / 2.0, h / 2.0), w * 0.42, ink(cx, t::SOFT))
            }),
        )?;
        put(tree, at, (t::PAD, t::ART_TOP), art.node());

        let buttons = 3.0 * t::MEDIA;
        let left = t::WIDTH - t::PAD + 8.0 - buttons;
        let words = t::PAD + t::ART + 14.0;
        let wide = left - words - 12.0;
        // The buttons are in a player's order in both directions, at the
        // panel's end.
        let first = if cx.rtl() {
            t::WIDTH - left - buttons
        } else {
            left
        };
        let title = Running::new(cx, tree, (wide, 28.0), Style::TITLE, 1.0)?;
        put(tree, at, (words, t::ART_TOP + 6.0), title.node());
        let artist = Running::new(cx, tree, (wide, 23.0), Style::BODY, t::SOFT)?;
        put(tree, at, (words, t::ART_TOP + 34.0), artist.node());

        let key = |tree: &mut Tree, n: usize, name: &str, draw: Paint| -> Result<Key> {
            let key = Key::new(cx, tree, (t::MEDIA, t::MEDIA), name, true, draw)?;
            let x = first + n as f32 * t::MEDIA;
            let y = t::ART_TOP + (t::ART - t::MEDIA) / 2.0;
            put(tree, at, (from_left(cx, x, t::MEDIA), y), key.node());
            Ok(key)
        };
        let sign = |which: Sign, can: fn(&media::Track) -> bool| {
            paint(shared, move |shared, cx, dc, (w, h)| {
                let on = shared.track.borrow().as_ref().is_some_and(can);
                let colour = ink(cx, if on { 1.0 } else { t::FAINT });
                parts::sign(dc, which, (w / 2.0, h / 2.0), t::SIGN, colour)
            })
        };
        let previous = key(
            tree,
            0,
            tr("Previous track"),
            sign(Sign::Previous, |t| t.previous),
        )?;
        previous.on_invoke(|| island::media_control(media::Control::Previous));
        let toggle = key(
            tree,
            1,
            tr("Play"),
            paint(shared, |shared, cx, dc, (w, h)| {
                let track = shared.track.borrow();
                let on = track.as_ref().is_some_and(|t| t.toggle);
                let which = if track.as_ref().is_some_and(|t| t.playing) {
                    Sign::Pause
                } else {
                    Sign::Play
                };
                let colour = ink(cx, if on { 1.0 } else { t::FAINT });
                parts::sign(dc, which, (w / 2.0, h / 2.0), t::SIGN_MAIN, colour)
            }),
        )?;
        toggle.on_invoke(|| island::media_control(media::Control::PlayPause));
        let next = key(tree, 2, tr("Next track"), sign(Sign::Next, |t| t.next))?;
        next.on_invoke(|| island::media_control(media::Control::Next));

        let size = (t::WIDTH - 2.0 * t::PAD, t::SEEK_HIGH);
        let seek = Seek::new(cx, tree, size, tr("Position in the track"))?;
        seek.on_seek(island::media_seek);
        put(tree, at, (t::PAD, t::SEEK_TOP), seek.node());
        Ok(Self(Rc::new(MusicInner {
            art,
            title,
            artist,
            previous,
            toggle,
            next,
            seek,
        })))
    }
}

impl Sheet for Music {
    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.art, &mut all);
        keep(&me.title, &mut all);
        keep(&me.artist, &mut all);
        keep(&me.previous, &mut all);
        keep(&me.toggle, &mut all);
        keep(&me.next, &mut all);
        keep(&me.seek, &mut all);
        all
    }

    fn live(&self) -> Vec<Rc<dyn Widget>> {
        let mut all = self.widgets();
        if self.0.seek.at().1 <= 0.0 {
            all.pop();
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Media | Changed::Second) {
            return Ok(());
        }
        let me = &self.0;
        let (at, all, seeks) = length(shared).unwrap_or((0.0, 0.0, false));
        me.seek.set(at, all, seeks)?;
        me.seek.set_shown(all > 0.0)?;
        if what == Changed::Second {
            return Ok(());
        }
        let track = shared.track.borrow().clone();
        me.art.repaint()?;
        match &track {
            Some(t) => {
                me.title.set(&t.title)?;
                // Whose it is, or else what plays it.
                let player = t.players.iter().find(|p| p.id == t.player);
                let whose = match player {
                    Some(p) if t.artist.is_empty() => &p.name,
                    _ => &t.artist,
                };
                me.artist.set(whose)?;
            }
            None => {
                me.title.set(tr("Nothing is playing"))?;
                me.artist.set(tr("Play something and it shows here."))?;
            }
        }
        let can = |f: fn(&media::Track) -> bool| track.as_ref().is_some_and(f);
        me.toggle
            .set_name(tr(if can(|t| t.playing) { "Pause" } else { "Play" }));
        me.toggle.set_enabled(can(|t| t.toggle))?;
        me.previous.set_enabled(can(|t| t.previous))?;
        me.next.set_enabled(can(|t| t.next))?;
        me.toggle.repaint()?;
        me.previous.repaint()?;
        me.next.repaint()
    }

    fn lines(&self) -> Vec<&Running> {
        vec![&self.0.title, &self.0.artist]
    }

    fn first(&self) -> Option<NodeId> {
        Some(self.0.toggle.node())
    }
}

/// Discord: the people in the user's voice channel, the call's clock and
/// its three buttons; outside a call, what it waits for.
#[derive(Clone)]
struct Discord(Rc<DiscordInner>);

struct DiscordInner {
    cx: Rc<Context>,
    call: Holder,
    people: Painted,
    clock: Painted,
    channel: Running,
    mute: Key,
    deafen: Key,
    leave: Key,
    notice: Holder,
    badge: Painted,
    title: Running,
    line: Running,
    act: Key,
    in_call: Cell<bool>,
    does: Cell<Option<Does>>,
}

/// What the notice's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Settings,
    Connect,
}

/// What the page says outside a call: a title, a line, and a button's word
/// and deed.
fn notice(shared: &Shared) -> (&'static str, &'static str, Option<(&'static str, Does)>) {
    let set_up = Some(("Set up", Does::Settings));
    if shared.config.borrow().discord_id().is_none() {
        return (
            "Connect Discord",
            "Your calls and messages show here.",
            set_up,
        );
    }
    let fix = Some(("Settings", Does::Settings));
    match shared.discord.borrow().status {
        Status::Connected => (
            "No call now",
            "Join a voice channel and it shows here.",
            None,
        ),
        Status::SignedOut => (
            "Connect Discord",
            "Discord asks you once, in its own window.",
            Some(("Connect", Does::Connect)),
        ),
        Status::NoDiscord => (
            "Discord is closed",
            "It connects by itself once Discord is open.",
            None,
        ),
        Status::Connecting => ("Connecting…", "One moment.", None),
        Status::Asking => (
            "Discord is asking you",
            "Press Authorize in its window.",
            None,
        ),
        Status::Failed(why) => ("Discord did not connect", trouble(why), fix),
    }
}

/// What the user can do about `why`.
pub fn trouble(why: Trouble) -> &'static str {
    match why {
        Trouble::Application => "Discord knows no application with this Client ID.",
        Trouble::Secret => "It wants your application's Client Secret.",
        Trouble::Redirect => "Add http://localhost to your application's redirects.",
        Trouble::Refused => "It was not allowed in Discord's window.",
        Trouble::Account => "Discord is signed in with another account.",
        Trouble::Offline => "Discord's servers did not answer.",
    }
}

/// The people the page shows of `call`, and how many more there are.
fn seen(call: &Call) -> (&[Person], &[Person]) {
    let n = if call.people.len() > t::PEOPLE {
        t::PEOPLE - 1
    } else {
        call.people.len()
    };
    call.people.split_at(n)
}

impl Discord {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let call = Holder::new(cx, tree, at)?;
        let people = Painted::new(
            cx,
            tree,
            (t::PEOPLE as f32 * t::PERSON, t::PERSON_HIGH),
            paint(shared, paint_people),
        )?;
        put(
            tree,
            call.node,
            (t::PAD - 8.0, t::PERSON_TOP),
            people.node(),
        );
        let clock = Painted::new(
            cx,
            tree,
            t::CLOCK,
            paint(shared, |shared, cx, dc, (w, h)| {
                let Some(time) = call_time(shared) else {
                    return Ok(());
                };
                let pitch = (w / parts::dots_width(&time, 1.0)).min(t::DOT);
                let wide = parts::dots_width(&time, pitch);
                let x = if cx.rtl() { 0.0 } else { w - wide };
                let y = (h - 7.0 * pitch) / 2.0;
                parts::draw_dots(dc, &time, (x, y), pitch, ink(cx, 1.0))
            }),
        )?;
        let middle = t::PERSON_TOP + t::PERSON_MIDDLE;
        let end = t::WIDTH - t::PAD - 4.0 - t::CLOCK.0;
        put(
            tree,
            call.node,
            (end, middle - t::CLOCK.1 / 2.0),
            clock.node(),
        );
        let channel = Running::new(cx, tree, (t::CLOCK.0, 22.0), Style::BODY_STRONG, t::SOFT)?;
        put(tree, call.node, (end, middle - 11.0), channel.node());

        let wide = (t::WIDTH - 2.0 * t::PAD - 2.0 * t::CALL_GAP) / 3.0;
        let key = |tree: &mut Tree, n: usize, name: &str, draw: Paint| -> Result<Key> {
            let key = Key::new(cx, tree, (wide, t::CALL_KEY), name, false, draw)?;
            let x = t::PAD + n as f32 * (wide + t::CALL_GAP);
            put(tree, call.node, (x, t::CALL_TOP), key.node());
            Ok(key)
        };
        let voice = |on: fn(&Shared) -> bool, icons: [Icon; 2], words: [&'static str; 2]| {
            paint(shared, move |shared, cx, dc, size| {
                let i = usize::from(on(shared));
                let can = shared.discord.borrow().can.press;
                let colour = ink(cx, if can { 1.0 } else { t::FAINT });
                labelled(cx, dc, Some(icons[i]), tr(words[i]), size, colour)
            })
        };
        let mute = key(
            tree,
            0,
            tr("Mute"),
            voice(muted, [Icon::Mic, Icon::MicOff], ["Mute", "Unmute"]),
        )?;
        mute.on_invoke(|| {
            let on = muted(&island::shared());
            island::press(Press::Mute(!on));
        });
        let deafen = key(
            tree,
            1,
            tr("Deafen"),
            voice(
                deafened,
                [Icon::Headphones, Icon::HeadphoneOff],
                ["Deafen", "Undeafen"],
            ),
        )?;
        deafen.on_invoke(|| {
            let on = deafened(&island::shared());
            island::press(Press::Deafen(!on));
        });
        let leave = key(
            tree,
            2,
            tr("Leave"),
            paint(shared, |shared, cx, dc, size| {
                let can = shared.discord.borrow().can.press;
                let colour = WHITE.with_alpha(if can { 1.0 } else { t::FAINT });
                labelled(cx, dc, Some(Icon::PhoneOff), tr("Leave"), size, colour)
            }),
        )?;
        leave.on_invoke(|| island::press(Press::Leave));

        let notice = Holder::new(cx, tree, at)?;
        let badge = Painted::new(
            cx,
            tree,
            (t::ART, t::ART),
            Rc::new(|cx, dc, w, h| parts::badge(dc, (w / 2.0, h / 2.0), w * 0.42, cx.scale)),
        )?;
        put(tree, notice.node, (t::PAD - 5.0, t::ART_TOP), badge.node());
        let words = t::PAD + t::ART + 8.0;
        let wide = t::WIDTH - words - t::PAD;
        let title = Running::new(cx, tree, (wide - 108.0, 28.0), Style::TITLE, 1.0)?;
        put(tree, notice.node, (words, t::ART_TOP + 6.0), title.node());
        let line = Running::new(cx, tree, (wide - 108.0, 23.0), Style::BODY, t::SOFT)?;
        put(tree, notice.node, (words, t::ART_TOP + 34.0), line.node());
        let act = Key::new(
            cx,
            tree,
            (96.0, 36.0),
            tr("Set up"),
            false,
            paint(shared, |shared, cx, dc, size| {
                match self::notice(shared).2 {
                    Some((word, _)) => labelled(cx, dc, None, tr(word), size, ink(cx, 1.0)),
                    None => Ok(()),
                }
            }),
        )?;
        let x = t::WIDTH - t::PAD - 96.0;
        put(tree, notice.node, (x, t::ART_TOP + 13.0), act.node());
        let me = Self(Rc::new(DiscordInner {
            cx: Rc::clone(cx),
            call,
            people,
            clock,
            channel,
            mute,
            deafen,
            leave,
            notice,
            badge,
            title,
            line,
            act,
            in_call: Cell::new(shared.discord.borrow().call.is_some()),
            does: Cell::new(None),
        }));
        let weak = Rc::downgrade(&me.0);
        me.0.act
            .on_invoke(move || match weak.upgrade().and_then(|me| me.does.get()) {
                Some(Does::Connect) => island::connect(),
                Some(Does::Settings) => {
                    if let Err(e) = island::settings() {
                        crate::log::error("island", &e);
                    }
                }
                None => {}
            });
        Ok(me)
    }
}

fn muted(shared: &Shared) -> bool {
    let voice = shared.discord.borrow().voice;
    voice.mute || voice.deaf
}

fn deafened(shared: &Shared) -> bool {
    shared.discord.borrow().voice.deaf
}

/// How long the user has been in the call, as its clock shows it; none
/// when they were in it before the island knew.
pub fn call_time(shared: &Shared) -> Option<String> {
    let since = shared.discord.borrow().call.as_ref()?.since?;
    Some(parts::call_clock(since.elapsed()))
}

fn paint_people(
    shared: &Shared,
    cx: &Context,
    dc: &ID2D1DeviceContext,
    (w, _): (f32, f32),
) -> Result<()> {
    let discord = shared.discord.borrow();
    let Some(call) = discord.call.as_ref() else {
        return Ok(());
    };
    let (shown, more) = seen(call);
    let middle = |i: usize| {
        let x = (i as f32 + 0.5) * t::PERSON;
        (if cx.rtl() { w - x } else { x }, t::PERSON_MIDDLE)
    };
    let name = |words: &str, i: usize, much: f32| -> Result<()> {
        let para = Para::new(vanta_ui::text::content_direction(words, cx.direction))
            .single_line()
            .align(TextAlign::Center);
        let wide = t::PERSON - 6.0;
        let l = cx.text.layout(words, Style::BODY, para, wide)?;
        l.draw(dc, middle(i).0 - wide / 2.0, t::NAME_TOP, ink(cx, much))
    };
    for (i, p) in shown.iter().enumerate() {
        let at = middle(i);
        if p.speaking {
            parts::ring(dc, at, t::RING_OUT, t::RING, t::SPEAKS)?;
        }
        let picture = p.picture.as_ref().and_then(|p| shared.face(p));
        parts::face(
            dc,
            &cx.text,
            picture.as_ref(),
            &p.name,
            at,
            t::PERSON_RADIUS,
        )?;
        let off = if p.deafened {
            Some(Icon::HeadphoneOff)
        } else {
            p.muted.then_some(Icon::MicOff)
        };
        if let Some(icon) = off {
            let (x, y) = (at.0 + 16.0, at.1 + 16.0);
            parts::rounded(dc, (x - 9.0, y - 9.0, 18.0, 18.0), 9.0, t::NO_PICTURE)?;
            icon::draw(dc, icon, (x - 5.5, y - 5.5), 11.0, WHITE, cx.direction)?;
        }
        name(&p.name, i, if p.speaking { 1.0 } else { t::SOFT })?;
    }
    if !more.is_empty() {
        let i = shown.len();
        if more.iter().any(|p| p.speaking) {
            parts::ring(dc, middle(i), t::RING_OUT, t::RING, t::SPEAKS)?;
        }
        parts::count(dc, &cx.text, more.len(), middle(i), t::PERSON_RADIUS)?;
        name(tr("more"), i, t::SOFT)?;
    }
    Ok(())
}

impl Sheet for Discord {
    fn lines(&self) -> Vec<&Running> {
        vec![&self.0.channel, &self.0.title, &self.0.line]
    }

    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all: Vec<Rc<dyn Widget>> = vec![Rc::new(Halves(self.clone()))];
        keep(&me.people, &mut all);
        keep(&me.clock, &mut all);
        keep(&me.channel, &mut all);
        keep(&me.mute, &mut all);
        keep(&me.deafen, &mut all);
        keep(&me.leave, &mut all);
        keep(&me.badge, &mut all);
        keep(&me.title, &mut all);
        keep(&me.line, &mut all);
        keep(&me.act, &mut all);
        all
    }

    fn live(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        if me.in_call.get() {
            keep(&me.people, &mut all);
            keep(&me.clock, &mut all);
            keep(&me.channel, &mut all);
            keep(&me.mute, &mut all);
            keep(&me.deafen, &mut all);
            keep(&me.leave, &mut all);
        } else {
            keep(&me.title, &mut all);
            keep(&me.line, &mut all);
            if me.does.get().is_some() {
                keep(&me.act, &mut all);
            }
        }
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        let me = &self.0;
        match what {
            Changed::Second => return me.clock.repaint(),
            Changed::All | Changed::Discord => {}
            Changed::Media | Changed::Message => return Ok(()),
        }
        let discord = shared.discord.borrow().clone();
        let in_call = discord.call.is_some();
        if me.in_call.replace(in_call) != in_call {
            me.cx.remap();
        }
        me.call.set(in_call)?;
        me.notice.set(!in_call)?;
        if let Some(call) = &discord.call {
            me.people.name(&said(call));
            me.people.repaint()?;
            me.clock.repaint()?;
            // Without a time it says which channel.
            let name = if call.since.is_none() { &call.name } else { "" };
            me.channel.set(name)?;
            for (key, on, [off_word, on_word]) in [
                (&me.mute, muted(shared), ["Mute", "Unmute"]),
                (&me.deafen, deafened(shared), ["Deafen", "Undeafen"]),
            ] {
                key.set_name(tr(if on { on_word } else { off_word }));
                key.set_fill(if on {
                    t::KEY_FILL.with_alpha(0.30)
                } else {
                    t::KEY_FILL
                })?;
                key.set_enabled(discord.can.press)?;
                key.repaint()?;
            }
            me.leave.set_fill(t::LEAVE)?;
            me.leave.set_enabled(discord.can.press)?;
            me.leave.repaint()?;
        }
        let (title, line, act) = notice(shared);
        me.title.set(tr(title))?;
        me.line.set(tr(line))?;
        if let Some((word, _)) = act {
            me.act.set_name(tr(word));
        }
        if me.does.replace(act.map(|a| a.1)) != act.map(|a| a.1) {
            me.cx.remap();
        }
        me.act
            .set_fill(if act.is_some() { t::KEY_FILL } else { CLEAR })?;
        me.act.repaint()
    }

    fn first(&self) -> Option<NodeId> {
        let me = &self.0;
        if me.in_call.get() {
            Some(me.mute.node())
        } else {
            me.does.get().map(|_| me.act.node())
        }
    }
}

/// The people of a call, read out.
fn said(call: &Call) -> String {
    let mut words: Vec<String> = Vec::new();
    for p in &call.people {
        words.push(if p.speaking {
            trf("{} is speaking", &p.name)
        } else {
            p.name.clone()
        });
    }
    words.join(", ")
}

/// The Discord page's two halves: the call and the notice, one of them
/// seen at a time.
struct Halves(Discord);

impl Widget for Halves {
    fn node(&self) -> NodeId {
        self.0 .0.call.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0 .0;
        let in_call = me.in_call.get();
        me.call.show(&me.cx, tree, scene, in_call)?;
        me.notice.show(&me.cx, tree, scene, !in_call)
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }
}

/// A direct message: who from, what it says, and that it is Discord's.
#[derive(Clone)]
struct Message(Rc<MessageInner>);

struct MessageInner {
    picture: Painted,
    name: Running,
    text: Running,
    from: Painted,
}

impl Message {
    fn new(cx: &Rc<Context>, tree: &mut Tree, at: NodeId, shared: &Rc<Shared>) -> Result<Self> {
        let side = 2.0 * t::SENDER_RING + 6.0;
        let picture = Painted::new(
            cx,
            tree,
            (side, side),
            paint(shared, |shared, cx, dc, (w, h)| {
                let message = shared.message.borrow();
                let Some(m) = message.as_ref() else {
                    return Ok(());
                };
                let (x, y) = (w / 2.0, h / 2.0);
                let image = m.picture.as_ref().and_then(|p| shared.face(p));
                let ring = shared.message_colour(0.55).unwrap_or(t::BLURPLE);
                parts::ring(dc, (x, y), t::SENDER_RING - 1.0, 2.0, ring)?;
                parts::face(dc, &cx.text, image.as_ref(), &m.name, (x, y), t::SENDER)?;
                let way = if cx.rtl() { -1.0 } else { 1.0 };
                let at = (x + way * 19.0, y + 19.0);
                parts::badge(dc, at, t::BADGE, cx.scale)
            }),
        )?;
        put(
            tree,
            at,
            (t::PAD - 2.0, (t::MESSAGE - side) / 2.0),
            picture.node(),
        );
        let words = t::PAD + side + 12.0;
        let wide = t::WIDTH - words - t::PAD - 4.0;
        let name = Running::new(cx, tree, (wide - 76.0, 28.0), Style::TITLE, 1.0)?;
        put(tree, at, (words, 17.0), name.node());
        let text = Running::new(cx, tree, (wide, 23.0), Style::BODY, 0.9)?;
        put(tree, at, (words, 46.0), text.node());
        let from = Painted::new(
            cx,
            tree,
            (70.0, 20.0),
            Rc::new(|cx, dc, w, _| {
                let l = cx.text.layout(
                    "Discord",
                    Style::BODY,
                    Para::new(vanta_ui::layout::Direction::Ltr).single_line(),
                    f32::INFINITY,
                )?;
                let x = if cx.rtl() { 0.0 } else { w - l.size().w };
                l.draw(dc, x, 0.0, ink(cx, 0.6))
            }),
        )?;
        from.name("Discord");
        let end = t::WIDTH - t::PAD - 4.0 - 70.0;
        put(tree, at, (end, 20.0), from.node());
        Ok(Self(Rc::new(MessageInner {
            picture,
            name,
            text,
            from,
        })))
    }
}

impl Sheet for Message {
    fn lines(&self) -> Vec<&Running> {
        vec![&self.0.name, &self.0.text]
    }

    fn widgets(&self) -> Vec<Rc<dyn Widget>> {
        let me = &self.0;
        let mut all = Vec::new();
        keep(&me.picture, &mut all);
        keep(&me.name, &mut all);
        keep(&me.text, &mut all);
        keep(&me.from, &mut all);
        all
    }

    fn changed(&self, shared: &Shared, what: Changed) -> Result<()> {
        if !matches!(what, Changed::All | Changed::Message) {
            return Ok(());
        }
        let message = shared.message.borrow().clone();
        if let Some(m) = message {
            self.0.name.set(&m.name)?;
            self.0.text.set(&m.text)?;
            self.0.picture.repaint()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is drawn in a row of its own ends at the row's edges.
    #[test]
    fn the_rings_are_whole() {
        let reach = t::RING_OUT + t::RING / 2.0;
        assert!(reach < t::PERSON_MIDDLE, "cut at the top");
        assert!(reach < t::PERSON / 2.0, "cut at the sides");
        assert!(t::PERSON_MIDDLE + reach < t::NAME_TOP + 1.0, "on the name");
    }

    #[test]
    fn a_page_without_a_call_or_a_length_is_short() {
        let shared = Shared::default();
        *shared.pages.borrow_mut() = vec![Page::Music, Page::Discord];
        assert_eq!(height(&shared, Front::Page(0)), t::MUSIC_SHORT);
        assert_eq!(height(&shared, Front::Page(1)), t::MUSIC_SHORT);
        assert_eq!(height(&shared, Front::Message), t::MESSAGE);
        for h in [t::MUSIC, t::MUSIC_SHORT, t::CALL, t::MESSAGE] {
            assert!(h <= t::TALLEST);
        }
    }

    #[test]
    fn what_discord_waits_for_is_said() {
        let shared = Shared::default();
        // No application yet: it is set up in the settings.
        assert_eq!(notice(&shared).2, Some(("Set up", Does::Settings)));
        shared.config.borrow_mut().discord.client_id = "1".to_owned();
        assert_eq!(notice(&shared).2, Some(("Connect", Does::Connect)));
        shared.discord.borrow_mut().status = Status::Connected;
        assert_eq!(notice(&shared).2, None);
        shared.discord.borrow_mut().status = Status::Failed(Trouble::Secret);
        let (_, line, act) = notice(&shared);
        assert_eq!(line, trouble(Trouble::Secret));
        assert_eq!(act, Some(("Settings", Does::Settings)));
    }
}
