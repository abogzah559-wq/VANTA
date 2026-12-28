//! The windows of an app on the VANTA bar, over its button (`04` S1.5;
//! `_dev/research/taskbar-parity.md` rows 21 and 28), ported from Muelle's
//! window picker (`apps/dock/src/multi_window_view.rs`, MIT): a card for
//! each window with its title, a close button and its live picture
//! ([`vanta_shell::thumbnails`]: DWM draws it, nothing is captured), in one
//! frosted plate centred over the button, its foot [`ABOVE_BAR`] over the
//! bar, as Windows 11 puts its own.
//!
//! - It shows 350 ms after the pointer comes to rest on an app that has
//!   windows (`04` S1.5), and at once when an app with several windows is
//!   clicked (row 21).
//! - While it shows, the pointer going to another app takes it there at
//!   once: the one plate travels and changes size (`m.move`) and its cards
//!   come when it arrives. A window that closes takes its card with it the
//!   same way.
//! - It stays while the pointer is on the button, on it, or on the way from
//!   one to the other (Muelle's hand-off: the band from the button widening
//!   to the plate). 400 ms after the pointer left them, and at once after
//!   Escape, a press elsewhere or another window coming forward, it goes;
//!   not when the window in front went, by its card's button perhaps, and
//!   another came forward in its place (as Windows').
//! - A card brings its window forward; its close button asks the window to
//!   close. Resting 250 ms on a card shows its window where it is, over the
//!   others ([`vanta_shell::peek`]).
//! - Five cards a page at most, fewer on a narrow screen (Muelle's): more
//!   windows are paged, never shrunk.
//!
//! It is in the bar's tree, shown apart in a window of its own
//! ([`PopupWindow`]) that covers the band over the bar the plate travels
//! in; only the plate takes the pointer. The pictures, which DWM draws
//! over the plate, follow it as it comes and fade in with its cards.
//!
//! `#![allow(unsafe_code)]`: the pointer, the keys and the work area are
//! asked of Win32.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use vanta_shell::peek;
use vanta_shell::thumbnails::Thumbnails;
use vanta_shell::tracker;
use vanta_ui::glass::{Backdrop, Kind as GlassKind, Material, Plate as GlassPlate};
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::popup::{self, Anchor, Band, Pass, PopupWindow};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::motion::{ENTER_DISTANCE, LEAVE_SHARE, MOVE, POP, REDUCED_FADE, SNAP};
use vanta_ui::tokens::widget::{MENU_ITEM, MENU_PAD};
use vanta_ui::tokens::{radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::{line, Access, Base, Context, Drawing, Look, Plate, Role, Widget, CLEAR};
use vanta_ui::{WeakWindow, Window};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, IsWindowVisible, SM_SWAPBUTTON,
};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::bar_menu::ABOVE_BAR;
use crate::i18n::{tr, trf};

/// Muelle's card, DIPs.
const CARD: Size = Size::new(216.0, 152.0);
/// The most cards a page (Muelle's).
const PER_PAGE: usize = 5;
/// A card's title row: its close button, a step in from the card's edge.
const CAPTION: f32 = MENU_ITEM + 2.0 * space::SCALE[0];
/// Between a card's edge and its window's picture, as far in as its
/// title (Windows', 8 px at 100 %; Muelle's picture is 4 in, its title 8).
const PICTURE_INSET: f32 = space::SCALE[2];
/// The row over the cards when they are paged.
const HEADER: f32 = MENU_ITEM;
/// After the pointer comes to rest on an app (`04` S1.5).
pub const DELAY: Duration = Duration::from_millis(350);
/// After the pointer left the button and the plate (Muelle's).
pub const LEAVE: Duration = Duration::from_millis(400);
/// How often the pointer is looked at while it shows.
const TICK: Duration = Duration::from_millis(50);
/// The share of its way within which the plate no longer visibly moves
/// (vanta-ui's own tests of the tokens).
const STILL: f32 = 0.02;
/// How often the pictures follow the plate while it moves.
const FRAME: Duration = Duration::from_millis(16);
/// A spring is taken as arrived this close to its end.
const SETTLED: f32 = 0.002;

/// An app as the previews show it.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    /// Its windows, in the bar's order.
    pub windows: Vec<isize>,
    /// Its button in the bar's window, DIPs.
    pub button: Rect,
}

/// Where an app's things are found: given its id.
pub type Lookup = Rc<dyn Fn(&str) -> Option<App>>;

/// The previews of one bar (see the module). Cloning gives another handle.
#[derive(Clone)]
pub struct Previews(Rc<Inner>);

struct Card {
    /// The card with the gap before it (none before the first); takes no
    /// room when unused.
    slot: NodeId,
    base: Base,
    caption: NodeId,
    /// Where its close button is, at the end of its title row.
    corner: NodeId,
    close: Button,
    window: Cell<Option<isize>>,
    title: RefCell<String>,
    /// Where its title starts: where its picture starts.
    start: Cell<f32>,
    shown: RefCell<Option<CardShown>>,
}

struct CardShown {
    hover: Plate,
    title: Drawing,
    /// Its close button's corner: shows while the card is hovered.
    corner: Animated,
}

struct PanelShown {
    /// Moves as the plate comes, goes and travels.
    moves: Animated,
    plate: GlassPlate,
    /// The plate's size, which travels with it.
    sizes: Animated,
    /// The cards and the page row: fade in when the plate arrives.
    content: Animated,
    page: Drawing,
    /// The plate's frame when it last showed.
    last: Cell<Option<Rect>>,
}

/// How the pictures follow the plate.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Follow {
    /// Hidden: the plate travels, or goes.
    Hidden,
    /// Coming (from `ENTER_DISTANCE` lower with the plate, or where they
    /// are when it arrived from elsewhere) since then.
    Coming {
        since: Instant,
        rising: bool,
    },
    Still,
}

struct Open {
    id: String,
    name: String,
    windows: Vec<isize>,
    page: usize,
    per_page: usize,
    button: Rect,
    /// The window in front when it opened: another one there closes it.
    foreground: isize,
}

struct State {
    /// The app whose button the pointer is on.
    hovered: Option<String>,
    open: Option<Open>,
    /// When the pointer left the button and the plate.
    left_at: Option<Instant>,
    /// The primary button was down at the last look.
    was_down: bool,
    /// The card the pointer is on.
    on_card: Option<usize>,
    dwell: peek::Dwell,
    peek: Option<peek::Preview>,
    follow: Follow,
    /// The plate travels: its pictures come when it arrives.
    travelling: bool,
    /// It goes: nothing more is shown until it has.
    leaving: bool,
}

struct Inner {
    me: Weak<Inner>,
    cx: Rc<Context>,
    window: WeakWindow,
    holder: NodeId,
    panel: NodeId,
    frame: NodeId,
    column: NodeId,
    /// The cards' row.
    row: NodeId,
    header: NodeId,
    page_text: NodeId,
    previous: Button,
    next: Button,
    cards: Vec<Card>,
    apart: ContainerVisual,
    shown: RefCell<Option<PanelShown>>,
    float: RefCell<Option<PopupWindow>>,
    thumbnails: RefCell<Option<Thumbnails>>,
    lookup: RefCell<Option<Lookup>>,
    state: RefCell<State>,
    /// Counts what the pointer did: a timer of an earlier hover does
    /// nothing.
    hovers: Cell<u64>,
    /// The pointer is looked at (a timer is set).
    ticking: Cell<bool>,
    /// The pictures follow the plate (a timer is set).
    following: Cell<bool>,
    /// The page buttons' frames at the last layout.
    page_frames: Cell<(Rect, Rect)>,
    /// Counts what the plate set out to do: a journey from app to app or
    /// leaving. Only the last one's end counts.
    journeys: Cell<u64>,
}

impl Previews {
    /// The previews of the bar in `window`, over every popup of `layer`.
    pub fn new(cx: &Rc<Context>, layer: &Layer, tree: &mut Tree, window: &Window) -> Result<Self> {
        let pad = MENU_PAD;
        let row = tree.add(Kind::Stack(Stack::row()), Props::default());
        let mut cards = Vec::new();
        for i in 0..PER_PAGE {
            let node = tree.add(Kind::Overlay, Props::fixed(CARD.w, CARD.h));
            let caption = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(CARD.w - CAPTION, CAPTION))),
                Props::aligned(Align::Start, Align::Start),
            );
            let close = IconButton::new(cx, tree, Icon::X, tr("Close window"), Variant::Ghost)?;
            let corner = tree.add(
                Kind::Padding(Insets::all(space::SCALE[0])),
                Props::aligned(Align::End, Align::Start),
            );
            tree.append(corner, close.node());
            tree.append(node, caption);
            tree.append(node, corner);
            let slot = tree.add(
                Kind::Padding(Insets {
                    start: if i == 0 { 0.0 } else { pad },
                    top: 0.0,
                    end: 0.0,
                    bottom: 0.0,
                }),
                Props::default(),
            );
            // In the row while it has a window (see `put`).
            tree.append(slot, node);
            let base = Base::new(cx, node, radius::SM)?;
            // Its picture is DWM's and does not shrink with it.
            base.without_shrink();
            cards.push(Card {
                slot,
                base,
                caption,
                corner,
                close,
                window: Cell::new(None),
                title: RefCell::default(),
                start: Cell::new(PICTURE_INSET),
                shown: RefCell::default(),
            });
        }
        let page_text = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
        let previous = IconButton::new(
            cx,
            tree,
            Icon::ChevronLeft,
            tr("Previous page"),
            Variant::Ghost,
        )?;
        let next = IconButton::new(
            cx,
            tree,
            Icon::ChevronRight,
            tr("Next page"),
            Variant::Ghost,
        )?;
        let line = tree.add(
            Kind::Stack(Stack::row().align(Align::Center)),
            Props::default(),
        );
        tree.append(line, page_text);
        tree.append(line, previous.node());
        tree.append(line, next.node());
        let header = tree.add(
            Kind::Padding(Insets {
                start: 0.0,
                top: 0.0,
                end: 0.0,
                bottom: pad,
            }),
            Props::default(),
        );
        tree.append(header, line);
        // The header is in the column while the windows are paged.
        let column = tree.add(Kind::Stack(Stack::column()), Props::default());
        tree.append(column, row);
        let frame = tree.add(Kind::Padding(Insets::all(pad)), Props::default());
        tree.append(frame, column);
        let panel = tree.add(Kind::Overlay, Props::default());
        tree.append(panel, frame);
        let holder = tree.add(
            Kind::Padding(Insets::all(0.0)),
            Props::aligned(Align::Start, Align::Start),
        );
        tree.append(holder, panel);
        tree.insert(layer.node(), 0, holder);
        let apart = cx.ui.compositor().CreateContainerVisual()?;
        let inner = Rc::new_cyclic(|me| Inner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            window: window.downgrade(),
            holder,
            panel,
            frame,
            column,
            row,
            header,
            page_text,
            previous,
            next,
            cards,
            apart,
            shown: RefCell::default(),
            float: RefCell::default(),
            thumbnails: RefCell::default(),
            lookup: RefCell::default(),
            state: RefCell::new(State {
                hovered: None,
                open: None,
                left_at: None,
                was_down: false,
                on_card: None,
                dwell: peek::Dwell::default(),
                peek: None,
                follow: Follow::Hidden,
                travelling: false,
                leaving: false,
            }),
            hovers: Cell::new(0),
            ticking: Cell::new(false),
            following: Cell::new(false),
            page_frames: Cell::new((Rect::default(), Rect::default())),
            journeys: Cell::new(0),
        });
        for (i, card) in inner.cards.iter().enumerate() {
            let weak = Weak::clone(&inner.me);
            card.close.on_invoke(move || {
                if let Some(me) = weak.upgrade() {
                    me.close_window(i);
                }
            });
        }
        let weak = Weak::clone(&inner.me);
        inner.previous.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                me.turn(false);
            }
        });
        let weak = Weak::clone(&inner.me);
        inner.next.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                me.turn(true);
            }
        });
        let weak = Weak::clone(&inner.me);
        tree.set_kind(
            page_text,
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                weak.upgrade().map_or(Size::ZERO, |me| me.page_size())
            }))),
        );
        Ok(Self(inner))
    }

    /// Where it finds an app's windows and button.
    pub fn set_lookup(&self, lookup: Lookup) {
        *self.0.lookup.borrow_mut() = Some(lookup);
    }

    /// The pointer came to the button of the app `id` (`true`) or left it.
    pub fn hover(&self, id: &str, on: bool) {
        self.0.hover(id, on);
    }

    /// Shows the app `id`'s windows now (it was clicked: row 21).
    pub fn show_now(&self, id: &str) {
        self.0.hovers.set(self.0.hovers.get() + 1);
        self.0.open(id);
    }

    /// Goes, if it shows; what waits to show does not.
    pub fn close(&self) {
        self.0.hovers.set(self.0.hovers.get() + 1);
        self.0.close();
    }

    /// The apps changed: what shows follows its app's windows, once the
    /// bar laid out the change. What waits holds it weakly: built again
    /// meanwhile, the bar lets go of it.
    pub fn refresh(&self) {
        let weak = Weak::clone(&self.0.me);
        self.0.cx.when_laid_out(move || {
            if let Some(me) = weak.upgrade() {
                me.refresh();
            }
        });
    }

    /// The app whose windows show, and those on the page (tests).
    pub fn showing(&self) -> Option<(String, Vec<isize>)> {
        let state = self.0.state.borrow();
        let open = state.open.as_ref().filter(|_| !state.leaving)?;
        Some((open.id.clone(), page_of(open).to_vec()))
    }

    /// The plate's frame in the bar's window (DIPs) and the cards' (tests).
    pub fn frames(&self) -> Option<(Rect, Vec<Rect>)> {
        let shown = self.0.shown.borrow();
        let plate = shown.as_ref()?.last.get()?;
        let cards = self
            .0
            .cards
            .iter()
            .filter(|c| c.window.get().is_some())
            .map(|c| c.base.frame())
            .collect();
        Some((plate, cards))
    }

    /// The windows whose pictures show, and how opaque each is (tests).
    pub fn pictures(&self) -> Vec<(isize, u8)> {
        let thumbnails = self.0.thumbnails.borrow();
        let Some(t) = thumbnails.as_ref() else {
            return Vec::new();
        };
        self.0
            .cards
            .iter()
            .filter_map(|c| c.window.get())
            .filter_map(|h| t.placed(h).map(|(_, a)| (h, a)))
            .collect()
    }

    /// The page buttons' frames, while the windows are paged (tests).
    pub fn page_buttons(&self) -> Option<(Rect, Rect)> {
        let state = self.0.state.borrow();
        let paged = state
            .open
            .as_ref()
            .is_some_and(|o| o.windows.len() > o.per_page);
        paged.then(|| self.0.page_frames.get())
    }

    /// Its own window, once made (tests).
    pub fn popup(&self) -> Option<PopupWindow> {
        self.0.float.borrow().clone()
    }
}

/// Takes no room.
/// The windows on `open`'s page.
/// Where a card of `card`'s size shows its window's picture, from its
/// corner: under its title, a step in from its other edges.
fn picture_slot(card: Size) -> Rect {
    Rect::new(
        PICTURE_INSET,
        CAPTION,
        card.w - 2.0 * PICTURE_INSET,
        card.h - CAPTION - PICTURE_INSET,
    )
}

fn page_of(open: &Open) -> &[isize] {
    let from = open.page.min(open.windows.len());
    let to = (from + open.per_page).min(open.windows.len());
    &open.windows[from..to]
}

/// Where `open`'s last page starts.
fn last_page(open: &Open) -> usize {
    open.windows.len().saturating_sub(1) / open.per_page * open.per_page
}

/// How many cards fit across a screen `room` DIPs wide (Muelle's: at least
/// one, at most [`PER_PAGE`]).
pub fn per_page(room: f32) -> usize {
    let pad = MENU_PAD;
    (((room - 2.0 * pad + pad) / (CARD.w + pad)).max(1.0) as usize).clamp(1, PER_PAGE)
}

/// The plate's size for `count` cards, with the page row or not, DIPs.
pub fn plate_size(count: usize, paged: bool) -> Size {
    let pad = MENU_PAD;
    let n = count.max(1) as f32;
    let header = if paged { HEADER + pad } else { 0.0 };
    Size::new(
        2.0 * pad + n * CARD.w + (n - 1.0) * pad,
        2.0 * pad + header + CARD.h,
    )
}

/// Whether `point` keeps the previews open: on the button, on the plate,
/// or on the way between them, the band from the button's width widening
/// to the plate's (Muelle's hand-off). DIPs, the plate over the button.
pub fn keeps_open(button: Rect, plate: Rect, point: (f32, f32)) -> bool {
    let inside =
        |r: Rect| point.0 >= r.x && point.0 < r.x + r.w && point.1 >= r.y && point.1 < r.y + r.h;
    if inside(button) || inside(plate) {
        return true;
    }
    // From the button's top to the plate's foot.
    let (from, to) = (button.y, plate.y + plate.h);
    let distance = to - from;
    if distance == 0.0 {
        return false;
    }
    let t = (point.1 - from) / distance;
    if !(0.0..=1.0).contains(&t) {
        return false;
    }
    let left = button.x + (plate.x - button.x) * t;
    let right = button.x + button.w + (plate.x + plate.w - button.x - button.w) * t;
    point.0 >= left && point.0 < right
}

/// The window that counts as the one in front while the previews show,
/// when it was `was` and Windows says `now`; none: another came forward,
/// and the previews go. One that comes in the place of a window that
/// `went` is nobody's press elsewhere, and while a window goes there may
/// be none in front.
fn in_front(was: isize, now: isize, went: impl Fn(isize) -> bool) -> Option<isize> {
    if now == was || (now == 0 && went(was)) {
        return Some(was);
    }
    (was != 0 && went(was)).then_some(now)
}

/// Whether the window `hwnd` is gone, or on its way.
fn went(hwnd: isize) -> bool {
    // SAFETY: a read-only query; a window that is no more is not visible.
    !unsafe { IsWindowVisible(HWND(hwnd as *mut _)) }.as_bool()
}

impl Inner {
    fn rtl(&self) -> bool {
        self.cx.rtl()
    }

    fn app(&self, id: &str) -> Option<App> {
        let lookup = self.lookup.borrow().clone()?;
        lookup(id)
    }

    fn hover(&self, id: &str, on: bool) {
        let n = self.hovers.get() + 1;
        self.hovers.set(n);
        {
            let mut state = self.state.borrow_mut();
            if !on {
                if state.hovered.as_deref() == Some(id) {
                    state.hovered = None;
                }
                return;
            }
            state.hovered = Some(id.to_owned());
        }
        let showing = {
            let state = self.state.borrow();
            state
                .open
                .as_ref()
                .filter(|_| !state.leaving)
                .map(|o| o.id.clone())
        };
        match showing {
            // Already there.
            Some(shown) if shown == id => {}
            // It goes there at once, if the app has windows; else the
            // pointer has left what shows.
            Some(_) => {
                if self.app(id).is_some_and(|a| !a.windows.is_empty()) {
                    self.open(id);
                }
            }
            None => {
                let weak = Weak::clone(&self.me);
                let id = id.to_owned();
                let timed = self.cx.ui.after(DELAY, move || {
                    let Some(me) = weak.upgrade() else {
                        return;
                    };
                    let still = me.hovers.get() == n
                        && me.state.borrow().hovered.as_deref() == Some(id.as_str());
                    // Not over an app's menu, as Windows' taskbar.
                    let menu = super::bar_menu::current().is_some_and(|m| m.is_open());
                    if still && !menu {
                        me.open(&id);
                    }
                });
                if let Err(e) = timed {
                    crate::log::error("bar", &e);
                }
            }
        }
    }

    /// Shows the app `id`'s windows, or takes the plate there.
    fn open(&self, id: &str) {
        let Some(app) = self.app(id).filter(|a| !a.windows.is_empty()) else {
            return;
        };
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.float(&window).is_none() {
            return;
        }
        let room = popup::monitor_of(&window).map_or(f32::INFINITY, |m| m.room.w);
        if self.state.borrow().leaving {
            // The plate that is going has faded: it comes in anew.
            if let Some(s) = self.shown.borrow().as_ref() {
                s.last.set(None);
            }
        }
        {
            let mut state = self.state.borrow_mut();
            let travelling = state.open.is_some() && !state.leaving;
            let same = state.open.as_ref().is_some_and(|o| o.id == id) && !state.leaving;
            if same {
                return;
            }
            state.open = Some(Open {
                id: id.to_owned(),
                name: app.name,
                windows: app.windows,
                page: 0,
                per_page: per_page(room),
                button: app.button,
                foreground: tracker::foreground_window(),
            });
            state.travelling = travelling;
            state.leaving = false;
            state.left_at = None;
            state.on_card = None;
            state.dwell = peek::Dwell::default();
            state.peek = None;
            state.follow = Follow::Hidden;
        }
        if let Some(t) = self.thumbnails.borrow_mut().as_mut() {
            t.hide();
        }
        self.lay_out();
        self.tick_soon();
    }

    /// Lays it out for what shows now.
    fn lay_out(&self) {
        let weak = Weak::clone(&self.me);
        self.cx.change_tree(move |tree| {
            if let Some(me) = weak.upgrade() {
                me.put(tree);
            }
        });
    }

    /// Its own window, made the first time it shows.
    fn float(&self, window: &Window) -> Option<PopupWindow> {
        if let Some(f) = self.float.borrow().as_ref() {
            return Some(f.clone());
        }
        let made = PopupWindow::new(window, Band::Menu, Pass::Takes).and_then(|f| {
            f.set_part(self.panel);
            if let Ok(parent) = self.apart.Parent() {
                parent.Children()?.Remove(&self.apart)?;
            }
            f.host().Children()?.InsertAtTop(&self.apart)?;
            Ok(f)
        });
        match made {
            Ok(f) => {
                if let Some(v) = f.visual_hwnd() {
                    *self.thumbnails.borrow_mut() = Some(Thumbnails::new(v));
                }
                *self.float.borrow_mut() = Some(f.clone());
                Some(f)
            }
            Err(e) => {
                crate::log::error("bar", &e);
                None
            }
        }
    }

    /// Sizes and places the plate and its cards for what shows.
    fn put(&self, tree: &mut Tree) {
        let state = self.state.borrow();
        let Some(open) = state.open.as_ref() else {
            return;
        };
        let Some(window) = self.window.upgrade() else {
            return;
        };
        tree.set_apart(self.panel, true);
        let page = page_of(open);
        let paged = open.windows.len() > open.per_page;
        // The pictures' sizes are known before they show: each title
        // starts where its picture will.
        let mut thumbnails = self.thumbnails.borrow_mut();
        if let Some(t) = thumbnails.as_mut() {
            t.sync(page);
        }
        let slot = picture_slot(CARD);
        for (i, card) in self.cards.iter().enumerate() {
            let hwnd = page.get(i).copied();
            card.window.set(hwnd);
            let fitted = hwnd.and_then(|h| thumbnails.as_ref()?.fitted(h, slot.w, slot.h));
            card.start
                .set(PICTURE_INSET + fitted.map_or(0.0, |(w, _)| ((slot.w - w) / 2.0).max(0.0)));
            if let Some(h) = hwnd {
                let title = tracker::title(h);
                *card.title.borrow_mut() = if title.trim().is_empty() {
                    open.name.clone()
                } else {
                    title
                };
            }
        }
        drop(thumbnails);
        // What is not shown is out of the tree: nothing of it draws.
        let used = |i: usize| i < page.len();
        if self
            .cards
            .iter()
            .enumerate()
            .any(|(i, c)| tree.parent(c.slot).is_some() != used(i))
        {
            for card in &self.cards {
                tree.detach(card.slot);
            }
            for card in &self.cards[..page.len()] {
                tree.append(self.row, card.slot);
            }
        }
        if paged != tree.parent(self.header).is_some() {
            if paged {
                tree.insert(self.column, 0, self.header);
            } else {
                tree.detach(self.header);
            }
        }
        let props = tree.props(self.page_text);
        tree.set_props(self.page_text, props);
        // As wide as a full page on every page (Muelle's): the page
        // buttons stay under the pointer.
        let size = plate_size(open.windows.len().min(open.per_page), paged);
        let b = open.button;
        let height = window.size().1;
        // Over the bar: its foot `ABOVE_BAR` over the bar's top; under a
        // bar at the screen's top, its head `ABOVE_BAR` under its foot.
        let anchor = if super::bar::at_top() {
            Rect::new(b.x, 0.0, b.w, height + ABOVE_BAR)
        } else {
            Rect::new(b.x, -ABOVE_BAR, b.w, height + ABOVE_BAR)
        };
        let Some(placed) = popup::place(&window, Anchor::Centred(anchor), size, 0.0, self.rtl())
        else {
            return;
        };
        let f = placed.frame;
        tree.set_props(
            self.panel,
            Props {
                min: size,
                max: size,
                ..Props::default()
            },
        );
        let view = tree.viewport();
        let start = if self.rtl() { view.w - f.x - f.w } else { f.x };
        tree.set_kind(
            self.holder,
            Kind::Padding(Insets {
                start,
                top: f.y,
                end: 0.0,
                bottom: 0.0,
            }),
        );
        // It reaches the plate, so the plate keeps its size.
        tree.set_props(
            self.holder,
            Props {
                min: Size::new((start + f.w).max(0.0), (f.y + f.h).max(0.0)),
                ..Props::aligned(Align::Start, Align::Start)
            },
        );
        drop(state);
        // The band it travels in: the screen's width, as high as it gets.
        if let (Some(float), Some(band)) = (self.float.borrow().as_ref(), self.band(&window, f)) {
            if let Err(e) = float.reach(Some(band)) {
                crate::log::error("bar", &e);
            }
        }
    }

    /// The band over the bar the plate travels in: the work area's width,
    /// from the highest plate to the bar, or from a bar at the screen's top
    /// to the lowest (DIPs in the bar's window).
    fn band(&self, window: &Window, plate: Rect) -> Option<Rect> {
        let hwnd = window.hwnd()?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a live window; a valid structure with its size set.
        let work = unsafe {
            GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info)
                .as_bool()
                .then_some(info.rcWork)?
        };
        let (left, _) = window.from_screen(work.left, work.top)?;
        let (right, _) = window.from_screen(work.right, work.top)?;
        let high = plate_size(1, true).h;
        if super::bar::at_top() {
            return Some(Rect::new(left, plate.y, right - left, high));
        }
        let foot = plate.y + plate.h;
        Some(Rect::new(left, foot - high, right - left, high))
    }

    /// After a layout: the plate comes, travels or stays.
    fn arrive(&self, tree: &Tree) -> Result<()> {
        let frame = tree.absolute(self.panel);
        let (open, travelling, leaving) = {
            let s = self.state.borrow();
            (s.open.is_some(), s.travelling, s.leaving)
        };
        let float = self.float.borrow().clone();
        let shown = self.shown.borrow();
        let (Some(s), Some(float)) = (shown.as_ref(), float) else {
            return Ok(());
        };
        if !open || leaving || frame.w <= 0.0 {
            return Ok(());
        }
        float.place(frame)?;
        let ui = &self.cx.ui;
        let was = s.last.replace(Some(frame));
        s.plate.set_size(ui, frame.w, frame.h)?;
        let size = |r: Rect| Vector2 { X: r.w, Y: r.h };
        match was.filter(|_| float.shown()) {
            Some(old) if old != frame || travelling => {
                // One plate goes from where it was to where it is now.
                s.moves.offset(v3(old.x - frame.x, old.y - frame.y), None)?;
                s.moves.offset(v3(0.0, 0.0), Some(MOVE))?;
                s.sizes.size(size(old), None)?;
                s.sizes.size(size(frame), Some(MOVE))?;
                s.content.opacity(0.0, None)?;
                self.state.borrow_mut().follow = Follow::Hidden;
                if let Some(t) = self.thumbnails.borrow_mut().as_mut() {
                    t.hide();
                }
                // It has arrived once the spring is within 2 % of its end:
                // Composition says so only long after (measured).
                let n = self.journeys.get() + 1;
                self.journeys.set(n);
                let settles = if self.cx.motion().reduced() {
                    REDUCED_FADE
                } else {
                    MOVE.settles(STILL)
                };
                let weak = Weak::clone(&self.me);
                self.cx
                    .ui
                    .after(Duration::from_secs_f32(settles), move || {
                        if let Some(me) = weak.upgrade() {
                            if me.journeys.get() == n {
                                me.arrived();
                            }
                        }
                    })?;
            }
            Some(_) => {}
            None => {
                s.sizes.size(size(frame), None)?;
                s.content.opacity(1.0, None)?;
                float.show();
                s.moves.enter(Vector2 { X: 0.0, Y: 1.0 }, 0)?;
                let rising = !self.cx.motion().reduced();
                self.state.borrow_mut().follow = Follow::Coming {
                    since: Instant::now(),
                    rising,
                };
                self.follow_soon();
            }
        }
        self.state.borrow_mut().travelling = false;
        Ok(())
    }

    /// The plate arrived: its cards and pictures come.
    fn arrived(&self) {
        {
            let s = self.state.borrow();
            if s.open.is_none() || s.leaving {
                return;
            }
        }
        if let Some(s) = self.shown.borrow().as_ref() {
            if let Err(e) = s.content.opacity(1.0, Some(POP)) {
                crate::log::error("bar", &e);
            }
        }
        self.state.borrow_mut().follow = Follow::Coming {
            since: Instant::now(),
            rising: false,
        };
        self.follow_soon();
    }

    /// The pictures follow the plate, each frame while it comes.
    fn follow_soon(&self) {
        if self.following.replace(true) {
            return;
        }
        self.follow_frame();
    }

    fn follow_frame(&self) {
        let follow = self.state.borrow().follow;
        let (opacity, dy, more) = match follow {
            Follow::Hidden => {
                self.following.set(false);
                return;
            }
            Follow::Still => (1.0, 0.0, false),
            Follow::Coming { since, rising } => {
                let t = since.elapsed().as_secs_f32();
                let p = POP.progress(t);
                let done = (1.0 - p).abs() < SETTLED && t > POP.settles(SETTLED);
                let dy = if rising {
                    ENTER_DISTANCE * (1.0 - p)
                } else {
                    0.0
                };
                (p.clamp(0.0, 1.0), if done { 0.0 } else { dy }, !done)
            }
        };
        self.place_pictures(dy, if more { opacity } else { 1.0 });
        if !more {
            self.state.borrow_mut().follow = Follow::Still;
            self.following.set(false);
            return;
        }
        let weak = Weak::clone(&self.me);
        let timed = self.cx.ui.after(FRAME, move || {
            if let Some(me) = weak.upgrade() {
                me.follow_frame();
            }
        });
        if timed.is_err() {
            self.following.set(false);
        }
    }

    /// Puts each card's window's picture in it, `dy` DIPs lower.
    fn place_pictures(&self, dy: f32, opacity: f32) {
        let float = self.float.borrow().clone();
        let Some(float) = float else {
            return;
        };
        let mut thumbnails = self.thumbnails.borrow_mut();
        let Some(t) = thumbnails.as_mut() else {
            return;
        };
        let windows: Vec<isize> = self.cards.iter().filter_map(|c| c.window.get()).collect();
        t.sync(&windows);
        for card in &self.cards {
            let Some(hwnd) = card.window.get() else {
                continue;
            };
            let r = card.base.frame();
            let s = picture_slot(Size::new(r.w, r.h));
            let slot = Rect::new(r.x + s.x, r.y + s.y + dy, s.w, s.h);
            if let Some(slot) = float.in_visual(slot) {
                t.place_preview(hwnd, slot, (255.0 * opacity).round() as u8);
            }
        }
    }

    /// Looks at the pointer and the keys soon, and on while it shows.
    fn tick_soon(&self) {
        if self.ticking.replace(true) {
            return;
        }
        self.schedule_tick();
    }

    fn schedule_tick(&self) {
        let weak = Weak::clone(&self.me);
        let timed = self.cx.ui.after(TICK, move || {
            if let Some(me) = weak.upgrade() {
                me.tick();
            }
        });
        if timed.is_err() {
            self.ticking.set(false);
        }
    }

    fn tick(&self) {
        let open = {
            let s = self.state.borrow();
            s.open.is_some() && !s.leaving
        };
        if !open {
            self.ticking.set(false);
            return;
        }
        if !self.look() {
            self.ticking.set(false);
            self.close();
            return;
        }
        self.schedule_tick();
    }

    /// Whether it stays (see the module); shows a card's window as it is
    /// after the pointer rested on it.
    fn look(&self) -> bool {
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        let mut p = POINT::default();
        // SAFETY: read-only queries of the pointer and the keys.
        let (escape, down) = unsafe {
            if GetCursorPos(&mut p).is_err() {
                return false;
            }
            let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            (
                GetAsyncKeyState(i32::from(VK_ESCAPE.0)) < 0,
                GetAsyncKeyState(i32::from(primary.0)) < 0,
            )
        };
        let Some(at) = window.from_screen(p.x, p.y) else {
            return false;
        };
        let plate = self.shown.borrow().as_ref().and_then(|s| s.last.get());
        let now = Instant::now();
        let mut state = self.state.borrow_mut();
        let Some(open) = state.open.as_mut() else {
            return false;
        };
        let Some(front) = in_front(open.foreground, tracker::foreground_window(), went) else {
            return false;
        };
        open.foreground = front;
        if escape {
            return false;
        }
        let inside = plate.is_none_or(|plate| keeps_open(open.button, plate, at));
        let pressed = down && !state.was_down;
        state.was_down = down;
        if pressed && !inside {
            return false;
        }
        if inside {
            state.left_at = None;
        } else if now.saturating_duration_since(*state.left_at.get_or_insert(now)) >= LEAVE {
            return false;
        }
        // Its window where it is, after the pointer rested on its card.
        let settled = state.follow == Follow::Still;
        let target = state
            .on_card
            .filter(|_| settled && !down)
            .and_then(|i| self.cards.get(i))
            .and_then(|c| c.window.get());
        if state.dwell.target(target, now) {
            state.peek = None;
        }
        if let Some(source) = state.dwell.due(now) {
            let picker = self.float.borrow().as_ref().and_then(|f| f.visual_hwnd());
            if let Some(picker) = picker {
                // A window that cannot be shown so is not tried again
                // until the pointer comes back to it.
                state.peek = peek::Preview::show(source, picker, None)
                    .map_err(|e| crate::log::error("bar", &e))
                    .ok();
            }
        }
        true
    }

    /// It goes (see the module): its pictures at once, the plate as
    /// things leave (`02` §8).
    fn close(&self) {
        {
            let mut state = self.state.borrow_mut();
            if state.open.is_none() || state.leaving {
                return;
            }
            state.leaving = true;
            state.peek = None;
            state.dwell = peek::Dwell::default();
            state.on_card = None;
            state.follow = Follow::Hidden;
        }
        if let Some(t) = self.thumbnails.borrow_mut().as_mut() {
            t.hide();
        }
        let n = self.journeys.get() + 1;
        self.journeys.set(n);
        let weak = Weak::clone(&self.me);
        let done = move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            {
                let mut state = me.state.borrow_mut();
                if !state.leaving || me.journeys.get() != n {
                    return;
                }
                state.leaving = false;
                state.open = None;
            }
            if let Some(f) = me.float.borrow().as_ref() {
                f.hide();
            }
            if let Some(s) = me.shown.borrow().as_ref() {
                s.last.set(None);
            }
            for card in &me.cards {
                card.window.set(None);
            }
            if let Some(t) = me.thumbnails.borrow_mut().as_mut() {
                t.sync(&[]);
            }
            drop(me);
        };
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return done();
        };
        if let Err(e) = s.moves.leave(Vector2 { X: 0.0, Y: 1.0 }, 0, || {}) {
            crate::log::error("bar", &e);
        }
        // Gone once the spring is: Composition says so only long after,
        // and its window would take the pointer till then.
        let gone = if self.cx.motion().reduced() {
            REDUCED_FADE
        } else {
            POP.scaled(LEAVE_SHARE).settles(STILL)
        };
        if let Err(e) = self.cx.ui.after(Duration::from_secs_f32(gone), done) {
            crate::log::error("bar", &e);
        }
    }

    /// The apps changed: the windows that show follow them.
    fn refresh(&self) {
        let id = {
            let s = self.state.borrow();
            match s.open.as_ref().filter(|_| !s.leaving) {
                Some(o) => o.id.clone(),
                None => return,
            }
        };
        let Some(app) = self.app(&id).filter(|a| !a.windows.is_empty()) else {
            self.close();
            return;
        };
        let changed = {
            let mut s = self.state.borrow_mut();
            let Some(open) = s.open.as_mut() else {
                return;
            };
            let changed = open.windows != app.windows || open.button != app.button;
            open.windows = app.windows;
            open.button = app.button;
            open.name = app.name;
            if open.page >= open.windows.len() {
                open.page = last_page(open);
            }
            changed
        };
        if changed {
            self.lay_out();
        }
    }

    /// The next page, or the one before.
    fn turn(&self, forward: bool) {
        {
            let mut s = self.state.borrow_mut();
            let Some(open) = s.open.as_mut() else {
                return;
            };
            let last = last_page(open);
            let page = if forward {
                (open.page + open.per_page).min(last)
            } else {
                open.page.saturating_sub(open.per_page)
            };
            if page == open.page {
                return;
            }
            open.page = page;
            s.follow = Follow::Hidden;
            s.on_card = None;
            s.peek = None;
        }
        if let Some(t) = self.thumbnails.borrow_mut().as_mut() {
            t.hide();
        }
        let journeys = self.journeys.get();
        self.lay_out();
        let weak = Weak::clone(&self.me);
        self.cx.when_laid_out(move || {
            // The plate stayed: the new page's pictures come at once (when
            // it moved, they come as it arrives).
            if let Some(me) = weak.upgrade().filter(|me| me.journeys.get() == journeys) {
                me.state.borrow_mut().follow = Follow::Coming {
                    since: Instant::now(),
                    rising: false,
                };
                me.follow_soon();
            }
        });
    }

    /// Card `i`'s window comes forward, and the previews go.
    fn choose(&self, i: usize) {
        let Some(hwnd) = self.cards.get(i).and_then(|c| c.window.get()) else {
            return;
        };
        self.close();
        super::bar_apps::bring(hwnd);
    }

    /// Card `i`'s window is asked to close; its card goes when it has.
    fn close_window(&self, i: usize) {
        if let Some(hwnd) = self.cards.get(i).and_then(|c| c.window.get()) {
            tracker::request_close_window(hwnd);
        }
    }

    fn page_line(&self) -> String {
        let s = self.state.borrow();
        let Some(open) = s.open.as_ref() else {
            return String::new();
        };
        let shown = page_of(open).len();
        trf(
            "{}–{} of {}",
            &[&(open.page + 1), &(open.page + shown), &open.windows.len()],
        )
    }

    fn page_size(&self) -> Size {
        let text = self.page_line();
        let w = self.cx.measure(&text, Style::CAPTION);
        Size::new(w + space::SCALE[2], HEADER)
    }

    fn paint_title(&self, i: usize, dc: &ID2D1DeviceContext, w: f32, h: f32) -> Result<()> {
        let Some(card) = self.cards.get(i) else {
            return Ok(());
        };
        let title = card.title.borrow();
        // It starts where its picture starts (Windows').
        let start = card.start.get();
        line(
            &self.cx,
            dc,
            &title,
            Style::BODY,
            self.cx.colour(TEXT_PRIMARY),
            start,
            h / 2.0,
            (w - start).max(0.0),
            w,
        )
    }

    fn paint_page(&self, dc: &ID2D1DeviceContext, w: f32, h: f32) -> Result<()> {
        let text = self.page_line();
        // Over the first title.
        let start = self.cards.first().map_or(PICTURE_INSET, |c| c.start.get());
        line(
            &self.cx,
            dc,
            &text,
            Style::CAPTION,
            self.cx.colour(TEXT_SECONDARY),
            start,
            h / 2.0,
            (w - start).max(0.0),
            w,
        )
    }

    /// Card `i` hovered or not: its plate, its close button, its window.
    /// Leaving it for its close button is not leaving it: that is known
    /// once the pointer's events are all in.
    fn hover_card(&self, i: usize, on: bool) -> Result<()> {
        {
            let mut s = self.state.borrow_mut();
            if on {
                s.on_card = Some(i);
            } else if s.on_card == Some(i) {
                s.on_card = None;
            }
        }
        if on {
            return self.show_corner(i);
        }
        let card = &self.cards[i];
        if let Some(s) = card.shown.borrow().as_ref() {
            s.hover.hover(false, true)?;
        }
        let weak = Weak::clone(&self.me);
        self.cx.ui.after(Duration::ZERO, move || {
            if let Some(me) = weak.upgrade() {
                if let Err(e) = me.show_corner(i) {
                    crate::log::error("bar", &e);
                }
            }
        })
    }

    /// Card `i`'s close button shows while the card or the button is
    /// hovered.
    fn show_corner(&self, i: usize) -> Result<()> {
        let card = &self.cards[i];
        let on = card.base.hovered() || card.close.shows_hover();
        if let Some(s) = card.shown.borrow().as_ref() {
            s.hover.hover(card.base.hovered(), true)?;
            s.corner.opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))?;
        }
        Ok(())
    }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

impl Widget for Previews {
    fn node(&self) -> NodeId {
        self.0.holder
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let c = cx.ui.compositor();
        let root = c.CreateContainerVisual()?;
        scene.show_apart(tree, me.panel, &root, &me.apart)?;
        let frame_root = c.CreateContainerVisual()?;
        let body = c.CreateContainerVisual()?;
        body.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        frame_root.Children()?.InsertAtTop(&body)?;
        scene.show_holding(tree, me.frame, &frame_root, &body)?;
        let plate = GlassPlate::new(
            &cx.ui,
            Material::new(GlassKind::Frosted),
            Backdrop::Host,
            radius::MD,
            cx.theme,
            cx.scale,
        )?;
        body.Children()?.InsertAtBottom(plate.visual())?;
        plate.follow_size(&cx.ui)?;
        let sizes = Animated::new(cx.motion(), &plate.visual().cast()?)?;
        let moves = Animated::new(cx.motion(), &body.cast()?)?;
        let column_root = c.CreateContainerVisual()?;
        let column_body = c.CreateContainerVisual()?;
        column_body.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        column_root.Children()?.InsertAtTop(&column_body)?;
        scene.show_holding(tree, me.column, &column_root, &column_body)?;
        let content = Animated::new(cx.motion(), &column_body.cast()?)?;
        let page_visual = c.CreateContainerVisual()?;
        scene.show(tree, me.page_text, &page_visual)?;
        let weak = Weak::clone(&me.me);
        let p = tree.frame(me.page_text);
        let page = Drawing::new(
            cx,
            &page_visual,
            (p.w, p.h),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => me.paint_page(dc, size.Width, size.Height),
                None => Ok(()),
            }),
        )?;
        me.previous.show(tree, scene)?;
        me.next.show(tree, scene)?;
        for (i, card) in me.cards.iter().enumerate() {
            card.base.show(tree, scene)?;
            let hover = Plate::new(cx, &card.base.root, Look::new(radius::SM, CLEAR, None))?;
            let caption = c.CreateContainerVisual()?;
            scene.show(tree, card.caption, &caption)?;
            let weak = Weak::clone(&me.me);
            let t = tree.frame(card.caption);
            let title = Drawing::new(
                cx,
                &caption,
                (t.w, t.h),
                Box::new(move |dc, size| match weak.upgrade() {
                    Some(me) => me.paint_title(i, dc, size.Width, size.Height),
                    None => Ok(()),
                }),
            )?;
            let corner_root = c.CreateContainerVisual()?;
            let corner_body = c.CreateContainerVisual()?;
            corner_body.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            corner_root.Children()?.InsertAtTop(&corner_body)?;
            scene.show_holding(tree, card.corner, &corner_root, &corner_body)?;
            let corner = Animated::new(cx.motion(), &corner_body.cast()?)?;
            corner.opacity(0.0, None)?;
            card.close.show(tree, scene)?;
            *card.shown.borrow_mut() = Some(CardShown {
                hover,
                title,
                corner,
            });
        }
        *me.shown.borrow_mut() = Some(PanelShown {
            moves,
            plate,
            sizes,
            content,
            page,
            last: Cell::new(None),
        });
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.previous.place(tree)?;
        me.next.place(tree)?;
        me.page_frames.set((
            tree.absolute(me.previous.node()),
            tree.absolute(me.next.node()),
        ));
        if let Some(s) = me.shown.borrow().as_ref() {
            let p = tree.frame(me.page_text);
            s.page.resize(&me.cx, (p.w, p.h))?;
            s.page.repaint()?;
        }
        for card in &me.cards {
            card.base.place(tree)?;
            card.close.place(tree)?;
            if let Some(s) = card.shown.borrow().as_ref() {
                let t = tree.frame(card.caption);
                s.title.resize(&me.cx, (t.w, t.h))?;
                s.title.repaint()?;
            }
        }
        let pages = {
            let s = me.state.borrow();
            s.open
                .as_ref()
                .filter(|o| o.windows.len() > o.per_page)
                .map(|o| (o.page, last_page(o)))
        };
        if let Some((page, last)) = pages {
            me.previous.set_enabled(page > 0)?;
            me.next.set_enabled(page < last)?;
        }
        me.arrive(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        let state = me.state.borrow();
        let Some(open) = state.open.as_ref().filter(|_| !state.leaving) else {
            return;
        };
        if open.windows.len() > open.per_page {
            me.previous.interactive(map);
            me.next.interactive(map);
        }
        for card in me.cards.iter().filter(|c| c.window.get().is_some()) {
            map.insert(card.base.node, card.base.interactive());
            card.close.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        for (i, card) in me.cards.iter().enumerate() {
            if card.window.get().is_none() {
                continue;
            }
            if card.close.input(window, event)? {
                if matches!(event, Event::Hover(..)) {
                    me.show_corner(i)?;
                }
                return Ok(true);
            }
            let hovered = |on: bool| me.hover_card(i, on);
            if card.base.pointer(event, hovered)? {
                return Ok(true);
            }
            if let Event::Invoke(n, _) = *event {
                if n == card.base.node {
                    me.choose(i);
                    return Ok(true);
                }
            }
        }
        if me.previous.input(window, event)? || me.next.input(window, event)? {
            return Ok(true);
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let state = me.state.borrow();
        let Some(open) = state.open.as_ref().filter(|_| !state.leaving) else {
            return;
        };
        out.push(Access::new(me.panel, Role::Group, open.name.clone()));
        if open.windows.len() > open.per_page {
            me.previous.access(out);
            me.next.access(out);
        }
        for card in me.cards.iter().filter(|c| c.window.get().is_some()) {
            out.push(Access::new(
                card.base.node,
                Role::Button,
                card.title.borrow().clone(),
            ));
            card.close.access(out);
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = self.thumbnails.get_mut().as_mut() {
            t.sync(&[]);
        }
        if let Some(f) = self.float.get_mut().take() {
            f.hide();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Muelle's: as many cards as fit across, one at least, five at most.
    #[test]
    fn a_page_holds_what_fits_across_the_screen() {
        assert_eq!(per_page(100.0), 1);
        assert_eq!(per_page(2.0 * MENU_PAD + 2.0 * CARD.w + MENU_PAD), 2);
        assert_eq!(per_page(1536.0), PER_PAGE);
        let one = plate_size(1, false);
        assert_eq!(
            one,
            Size::new(CARD.w + 2.0 * MENU_PAD, CARD.h + 2.0 * MENU_PAD)
        );
        let three = plate_size(3, true);
        assert_eq!(three.w, 3.0 * CARD.w + 4.0 * MENU_PAD);
        assert_eq!(three.h, CARD.h + HEADER + 3.0 * MENU_PAD);
    }

    /// Closed by its card, the window in front takes the next one forward:
    /// the previews went with it, before its card had left.
    #[test]
    fn the_window_in_front_may_go_while_they_show() {
        let there = |_: isize| false;
        let gone = |h: isize| h == 7;
        assert_eq!(in_front(7, 7, there), Some(7), "nothing changed");
        assert_eq!(in_front(7, 8, there), None, "another came forward");
        assert_eq!(in_front(7, 0, there), None, "nobody's any more");
        assert_eq!(in_front(7, 0, gone), Some(7), "none for a moment");
        assert_eq!(in_front(7, 8, gone), Some(8), "the next in its place");
        assert_eq!(in_front(8, 9, gone), None, "and then another");
        assert_eq!(in_front(0, 9, |_| true), None, "there was none");
        assert!(went(0));
    }

    /// Muelle's hand-off: the way from the button up to the plate keeps
    /// it, widening from the button to the plate; beside it does not.
    #[test]
    fn the_way_from_the_button_to_the_plate_keeps_it_open() {
        let button = Rect::new(500.0, 0.0, 44.0, 48.0);
        let plate = Rect::new(300.0, -200.0, 440.0, 187.0);
        let keeps = |x, y| keeps_open(button, plate, (x, y));
        assert!(keeps(520.0, 20.0), "on the button");
        assert!(keeps(320.0, -100.0), "on the plate");
        assert!(keeps(520.0, -6.0), "straight up from the button");
        // Just under the plate the band is almost the plate's width.
        assert!(keeps(310.0, -14.0));
        // Beside the button, at its height, it is not.
        assert!(!keeps(480.0, 2.0));
        assert!(!keeps(560.0, -1.0));
        assert!(!keeps(900.0, -100.0), "past the plate");
    }
}
