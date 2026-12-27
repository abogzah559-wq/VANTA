//! Scroll views (`02` §7): content longer than its frame, moved by the
//! wheel, a precision touchpad, the keyboard and an overlay bar.
//!
//! - The bar is a thumb [`SCROLLBAR`] wide at the end edge, over the
//!   content: `text.tertiary`, `text.secondary` under the pointer. It shows
//!   while the content moves and while the pointer is on the strip along
//!   that edge, and fades [`SCROLLBAR_LINGER`] after both have left.
//!   Dragging the thumb moves the content with it; pressing the strip above
//!   or below it moves a page that way.
//! - A notch of the wheel and the keys move the content with `m.move`; a
//!   precision touchpad's scrolling and a drag of the thumb are shown as
//!   they come, smooth already.
//! - Pushed on at an end, the content stretches up to [`RUBBER_BAND`] and
//!   springs back (`m.snap` out, `m.move` back).
//! - With reduced motion the content moves at once and does not stretch.
//! - The keys the focused element in it did not use: Up and Down move a
//!   line, Page Up and Page Down a page less a line, Home and End (with
//!   Ctrl or not) to the ends.
//!
//! It scrolls up and down. Its node is an overlay of the scroll node, which
//! holds the content the app gives it, and the bar's strip; it scrolls
//! through [`Context::change_tree`].

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::{v2, v3, Access, Context, Handler, Look, Range, Role, Widget};
use crate::input::{Chord, Event, Interactive, Key, Mods, WHEEL_LINE};
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Rect, ScrollAxis, ScrollState, Size, Tree};
use crate::motion::{Animated, Prop, MOVE, SNAP};
use crate::scene::Scene;
use crate::tokens::widget::{
    RUBBER_BAND, SCROLLBAR, SCROLLBAR_INSET, SCROLLBAR_LINGER, SCROLLBAR_MIN, SCROLLBAR_STRIP,
};
use crate::tokens::{focus, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::tell;
use crate::window::Window;

/// How much of a push past an end the content follows, before the band's
/// limit.
const GIVE: f32 = 0.5;

/// A scroll view (see the module). Cloning gives another handle to the
/// same one.
#[derive(Clone)]
pub struct ScrollView(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    scroll: NodeId,
    strip: NodeId,
    name: String,
    root: ContainerVisual,
    viewport: ContainerVisual,
    /// What the content's visuals go in: moved by the offset and the band.
    pane: ContainerVisual,
    pane_moves: Animated,
    bar: ContainerVisual,
    bar_fades: Animated,
    thumb_moves: Animated,
    hot_fades: Animated,
    frame: Cell<Rect>,
    state: Cell<ScrollState>,
    /// The strip, in the view.
    strip_rect: Cell<Rect>,
    /// Where the content shows, as [`Tree::scroll_shift`].
    shift: Cell<(f32, f32)>,
    /// The next placing moves the content with a spring.
    smooth: Cell<bool>,
    /// How far the content is stretched past an end (down: positive).
    band: Cell<f32>,
    returning: Cell<bool>,
    hovered: Cell<bool>,
    /// A drag of the thumb: the offset it started from.
    dragged: Cell<Option<f32>>,
    /// Tells a timer that still holds from one that was overtaken.
    generation: Cell<u64>,
    inside: RefCell<HashSet<NodeId>>,
    window_keys: Cell<bool>,
    on_scroll: Handler<f32>,
}

impl ScrollView {
    /// A scroll view of `content` (a node not in the tree yet); `name` says
    /// what it holds, for assistive technology. Give its node its place.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, content: NodeId, name: &str) -> Result<Self> {
        let scroll = tree.add(
            Kind::Scroll(ScrollAxis::Vertical),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(scroll, content);
        let strip = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(SCROLLBAR_STRIP, 0.0))),
            Props::aligned(Align::End, Align::Stretch),
        );
        let node = tree.add(Kind::Overlay, Props::default());
        tree.append(node, scroll);
        tree.append(node, strip);

        let c = cx.ui.compositor();
        let root = c.CreateContainerVisual()?;
        let viewport = c.CreateContainerVisual()?;
        viewport.SetClip(&c.CreateInsetClip()?)?;
        let pane = cx.container(&viewport)?;
        let bar = c.CreateContainerVisual()?;
        bar.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        bar.SetOpacity(0.0)?;
        let thumb = c.CreateContainerVisual()?;
        bar.Children()?.InsertAtTop(&thumb)?;
        let pill = |token| Look::new(SCROLLBAR / 2.0, cx.colour(token), None).flat();
        cx.layer(&thumb, &cx.plate(pill(TEXT_TERTIARY), false)?)?;
        let hot: SpriteVisual = cx.layer(&thumb, &cx.plate(pill(TEXT_SECONDARY), false)?)?;
        hot.SetOpacity(0.0)?;
        let motion = cx.motion();
        Ok(Self(Rc::new(Inner {
            pane_moves: Animated::new(motion, &pane.cast()?)?,
            bar_fades: Animated::new(motion, &bar.cast()?)?,
            thumb_moves: Animated::new(motion, &thumb.cast()?)?,
            hot_fades: Animated::new(motion, &hot.cast()?)?,
            cx: Rc::clone(cx),
            node,
            scroll,
            strip,
            name: name.to_owned(),
            root,
            viewport,
            pane,
            bar,
            frame: Cell::new(Rect::default()),
            state: Cell::new(ScrollState::default()),
            strip_rect: Cell::new(Rect::default()),
            shift: Cell::new((0.0, 0.0)),
            smooth: Cell::new(false),
            band: Cell::new(0.0),
            returning: Cell::new(false),
            hovered: Cell::new(false),
            dragged: Cell::new(None),
            generation: Cell::new(0),
            inside: RefCell::default(),
            window_keys: Cell::new(false),
            on_scroll: Handler::default(),
        })))
    }

    /// The scroll node, which holds the content.
    pub fn scroll_node(&self) -> NodeId {
        self.0.scroll
    }

    /// Scrolls to `offset` (from the start edge and the top), with
    /// `m.move` when `smooth`.
    pub fn scroll_to(&self, offset: (f32, f32), smooth: bool) {
        self.0.go(offset, smooth);
    }

    /// Scrolls the least that brings `node`, in its content, wholly into
    /// view with room for its focus ring (its top, when it is taller than
    /// the view), with `m.move` when `smooth`; as it is, when it shows
    /// already (WinUI's `StartBringIntoView`).
    pub fn bring_into_view(&self, tree: &Tree, node: NodeId, smooth: bool) {
        let scroll = self.0.scroll;
        if !tree.contains(node) {
            return;
        }
        // The ring's reach in pixels, as DIPs: as much or more at any scale.
        let reach = focus::GAP_PX + focus::RING_PX;
        let s = tree.scroll(scroll);
        let top = tree.absolute(node).y - tree.absolute(scroll).y + s.offset.1 - reach;
        let h = tree.frame(node).h + 2.0 * reach;
        let y = if top < s.offset.1 {
            top
        } else if top + h > s.offset.1 + s.viewport.h {
            (top + h - s.viewport.h).min(top)
        } else {
            return;
        };
        self.0.go((s.offset.0, y), smooth);
    }

    /// `f` is told the content's offset from the top whenever a layout
    /// moves it (where it is going: a smooth move is told once, as it
    /// starts).
    pub fn on_scroll(&self, f: impl Fn(f32) + 'static) {
        self.0.on_scroll.set(f);
    }

    /// It also takes the keys when nothing has the focus: the view of a
    /// whole page.
    pub fn take_window_keys(&self) {
        self.0.window_keys.set(true);
    }

    /// Its offset, content and viewport as last laid out.
    pub fn state(&self) -> ScrollState {
        self.0.state.get()
    }

    /// Where the thumb is going (DIPs, in the window); none when all the
    /// content shows.
    pub fn thumb(&self) -> Option<Rect> {
        let f = self.0.frame.get();
        self.0
            .thumb_rect()
            .map(|t| Rect::new(f.x + t.x, f.y + t.y, t.w, t.h))
    }

    /// Whether the bar shows or is coming.
    pub fn bar_shown(&self) -> bool {
        self.0.bar_fades.target(Prop::Opacity)[0] > 0.5
    }

    /// How far the content is stretched past an end now (down: positive).
    pub fn stretched(&self) -> f32 {
        self.0.band.get()
    }

    /// Whether the content is still moving (a spring or the band).
    pub fn moving(&self) -> bool {
        self.0.pane_moves.moving()
    }
}

impl Inner {
    fn rtl(&self) -> bool {
        self.cx.rtl()
    }

    fn reduced(&self) -> bool {
        self.cx.motion().reduced()
    }

    /// How far it can scroll.
    fn room(&self) -> f32 {
        let s = self.state.get();
        (s.extent.h - s.viewport.h).max(0.0)
    }

    /// The thumb's frame in the view; none when all the content shows.
    fn thumb_rect(&self) -> Option<Rect> {
        let room = self.room();
        if room < 0.5 {
            return None;
        }
        let s = self.state.get();
        let strip = self.strip_rect.get();
        let track = strip.h - 2.0 * SCROLLBAR_INSET;
        if track <= 0.0 {
            return None;
        }
        let h = (track * s.viewport.h / s.extent.h)
            .max(SCROLLBAR_MIN)
            .min(track);
        let y = strip.y + SCROLLBAR_INSET + (track - h) * (s.offset.1 / room).clamp(0.0, 1.0);
        let x = if self.rtl() {
            strip.x + SCROLLBAR_INSET
        } else {
            strip.x + strip.w - SCROLLBAR_INSET - SCROLLBAR
        };
        Some(Rect::new(x, y, SCROLLBAR, h))
    }

    /// Content DIPs a DIP of the thumb's travel moves.
    fn ratio(&self) -> f32 {
        let (Some(t), room) = (self.thumb_rect(), self.room()) else {
            return 0.0;
        };
        let track = self.strip_rect.get().h - 2.0 * SCROLLBAR_INSET;
        let travel = track - t.h;
        if travel > 0.0 {
            room / travel
        } else {
            0.0
        }
    }

    /// Asks for `y`, with a spring when `smooth`.
    fn ask(&self, y: f32, smooth: bool) {
        let s = self.state.get();
        let y = y.clamp(0.0, self.room());
        if y != s.offset.1 {
            self.go((s.offset.0, y), smooth);
        }
    }

    fn go(&self, offset: (f32, f32), smooth: bool) {
        self.smooth.set(smooth);
        let scroll = self.scroll;
        self.cx
            .change_tree(move |tree| tree.scroll_to(scroll, offset));
    }

    /// Where the content goes: its offset and the band.
    fn pane_to(&self, spring: Option<crate::motion::Spring>) -> Result<()> {
        let (x, y) = self.shift.get();
        let to = v3(x, y + self.band.get());
        let now = self.pane_moves.target(Prop::Offset);
        if now[..2] != [to.X, to.Y] {
            self.pane_moves.offset(to, spring)?;
        }
        Ok(())
    }

    /// Shows the bar and starts its stay.
    fn reveal(self: &Rc<Self>) -> Result<()> {
        if self.thumb_rect().is_none() {
            return Ok(());
        }
        if self.bar_fades.target(Prop::Opacity)[0] < 1.0 {
            self.bar_fades.opacity(1.0, Some(SNAP))?;
        }
        self.linger();
        Ok(())
    }

    /// Hides the bar [`SCROLLBAR_LINGER`] from now, unless the pointer is
    /// on it or drags it then.
    fn linger(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let me: Weak<Self> = Rc::downgrade(self);
        let asked = self
            .cx
            .ui
            .after(Duration::from_secs_f32(SCROLLBAR_LINGER), move || {
                let Some(me) = me.upgrade() else {
                    return;
                };
                if me.generation.get() == generation
                    && !me.hovered.get()
                    && me.dragged.get().is_none()
                {
                    tell(me.bar_fades.opacity(0.0, Some(SNAP)));
                }
            });
        tell(asked);
    }

    /// The wheel pushed on past an end by `dy`: the content stretches the
    /// other way, and springs back once the pushing stops.
    fn stretch(self: &Rc<Self>, dy: f32) -> Result<()> {
        if self.reduced() || dy == 0.0 || self.room() < 0.5 {
            return Ok(());
        }
        let band = (self.band.get() - dy * GIVE).clamp(-RUBBER_BAND, RUBBER_BAND);
        self.band.set(band);
        self.pane_to(Some(SNAP))?;
        self.reveal()?;
        if !self.returning.replace(true) {
            let me: Weak<Self> = Rc::downgrade(self);
            self.pane_moves.when_still(move || {
                if let Some(me) = me.upgrade() {
                    me.returning.set(false);
                    me.band.set(0.0);
                    tell(me.pane_to(Some(MOVE)));
                }
            });
        }
        Ok(())
    }

    /// Where `chord` moves the content to, if it is a scrolling key.
    fn key(&self, chord: Chord) -> Option<f32> {
        let room = self.room();
        if room < 0.5 {
            return None;
        }
        let s = self.state.get();
        let y = s.offset.1;
        let page = (s.viewport.h - WHEEL_LINE).max(WHEEL_LINE);
        let plain = chord.mods == Mods::NONE;
        let ends = plain || chord.mods == Mods::CTRL;
        let to = match chord.key {
            Key::UP if plain => y - WHEEL_LINE,
            Key::DOWN if plain => y + WHEEL_LINE,
            Key::PAGE_UP if plain => y - page,
            Key::PAGE_DOWN if plain => y + page,
            Key::HOME if ends => 0.0,
            Key::END if ends => room,
            _ => return None,
        };
        let to = to.clamp(0.0, room);
        (to != y).then_some(to)
    }
}

impl Widget for ScrollView {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        scene.show_holding(tree, me.scroll, &me.viewport, &me.pane)?;
        me.root.Children()?.InsertAtTop(&me.bar)?;
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.frame.set(tree.absolute(me.node));
        let before = me.state.replace(tree.scroll(me.scroll));
        me.strip_rect.set(tree.frame(me.strip));
        let mut inside = me.inside.borrow_mut();
        inside.clear();
        let mut stack = vec![me.scroll];
        while let Some(n) = stack.pop() {
            for &c in tree.children(n) {
                inside.insert(c);
                stack.push(c);
            }
        }
        drop(inside);
        me.shift.set(tree.scroll_shift(me.scroll));
        let moved = me.state.get().offset != before.offset;
        let smooth = me.smooth.replace(false) && !me.reduced();
        let spring = smooth.then_some(MOVE);
        me.pane_to(spring)?;
        if let Some(t) = me.thumb_rect() {
            let at = me.thumb_moves.target(Prop::Offset);
            if at[..2] != [t.x, t.y] {
                me.thumb_moves.offset(v3(t.x, t.y), spring)?;
            }
            let size = me.thumb_moves.target(Prop::Size);
            if size[..2] != [t.w, t.h] {
                me.thumb_moves.size(v2(t.w, t.h), None)?;
            }
            if me.state.get().offset != before.offset {
                self.0.reveal()?;
            }
        } else if self.bar_shown() {
            me.bar_fades.opacity(0.0, None)?;
        }
        if moved {
            me.on_scroll.call(me.state.get().offset.1);
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        if self.0.thumb_rect().is_some() {
            map.insert(
                self.0.strip,
                Interactive {
                    focusable: false,
                    draggable: true,
                    ..Interactive::default()
                },
            );
        }
    }

    fn keys_last(&self) -> bool {
        true
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let strip = me.strip;
        match *event {
            Event::Scroll(n, to) if n == me.scroll => me.go(to, !window.scrolled_finely()),
            Event::Overscroll(n, (_, dy)) if n == me.scroll => me.stretch(dy)?,
            Event::Hover(n, on) if n == strip => {
                me.hovered.set(on);
                me.hot_fades
                    .opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))?;
                if on {
                    me.reveal()?;
                } else {
                    me.linger();
                }
            }
            Event::Down(n, (_, y), _) if n == strip => {
                let Some(t) = me.thumb_rect() else {
                    return Ok(true);
                };
                let y = y - me.frame.get().y;
                let s = me.state.get();
                if y < t.y {
                    me.ask(s.offset.1 - s.viewport.h, true);
                } else if y > t.y + t.h {
                    me.ask(s.offset.1 + s.viewport.h, true);
                } else {
                    me.dragged.set(Some(s.offset.1));
                }
            }
            Event::Drag(n, (_, dy)) if n == strip => {
                if let Some(from) = me.dragged.get() {
                    me.ask(from + dy * me.ratio(), false);
                }
            }
            Event::DragEnd(n, cancelled) if n == strip => {
                if let Some(from) = me.dragged.take() {
                    if cancelled {
                        me.ask(from, false);
                    }
                }
                me.linger();
            }
            Event::Invoke(n, _) if n == strip => {
                me.dragged.set(None);
                me.linger();
            }
            Event::Press(n, _) | Event::DragStart(n) if n == strip => {}
            Event::Key(Some(n), chord) if me.inside.borrow().contains(&n) => {
                let Some(y) = me.key(chord) else {
                    return Ok(false);
                };
                me.ask(y, true);
            }
            Event::Key(None, chord) if me.window_keys.get() => {
                let Some(y) = me.key(chord) else {
                    return Ok(false);
                };
                me.ask(y, true);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.scroll, Role::Pane, me.name.clone());
        let s = me.state.get();
        a.range = Some(Range {
            min: 0.0,
            max: f64::from(me.room()),
            value: f64::from(s.offset.1),
            step: f64::from(WHEEL_LINE),
        });
        out.push(a);
    }
}
