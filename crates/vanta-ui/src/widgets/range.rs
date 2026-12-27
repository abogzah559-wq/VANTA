//! Values (`02` §7): [`Slider`] (its thumb grows while dragged, its value
//! shows in a bubble above it, it snaps to its steps, a double click puts
//! it back to its default), [`RangeSlider`] (two thumbs) and [`Stepper`]
//! (a number with − and +, which rolls digit by digit, `02` §5:
//! [`Odometer`]).
//!
//! WAI-ARIA's slider: the arrows move a thumb a step (sideways the way
//! they point, right to left too), Page Up and Page Down a tenth of the
//! range, Home and End to the ends; each thumb is a tab stop and draws its
//! own focus ring. Its spin button: Up and Down a step, Page Up and Page
//! Down a tenth, Home and End to the ends; its − and + take no focus.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::UI::Composition::{
    CompositionEllipseGeometry, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::{
    centred, line_height, muted, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin, Plate,
    Range, Role, Widget, CLEAR,
};
use crate::icon::Icon;
use crate::input::{Event, Interactive, Key, Mods, Value};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::motion::{Animated, SNAP};
use crate::scene::Scene;
use crate::surface::{d2d, ui_color, Surface};
use crate::text::Style;
use crate::tokens::focus;
use crate::tokens::icon::BOX;
use crate::tokens::widget::{
    BUBBLE_GAP, BUBBLE_PAD, SLIDER, SLIDER_WIDTH, STEPPER, STEPPER_INSET, STEPPER_NUMBER, THUMB,
    THUMB_DOT, THUMB_DOT_HOVER, THUMB_DRAGGED, TICK, TRACK,
};
use crate::tokens::{
    radius, Color, BG_OVERLAY, LINE_STRONG, LINE_SUBTLE, TEXT_PRIMARY, TEXT_TERTIARY,
};
use crate::ui::tell;
use crate::window::Window;

/// How a value reads: the app's words for it ("40 %").
pub type Format = Rc<dyn Fn(f64) -> String>;

fn plain() -> Format {
    Rc::new(|v| format!("{}", v.round()))
}

/// The thumb's middle is this far from the slider's ends at the least and
/// the most: a dragged thumb stays inside.
const INSET: f32 = THUMB_DRAGGED / 2.0;

/// `v` on the range's steps, inside it.
pub fn snapped(r: &Range, v: f64) -> f64 {
    let v = v.clamp(r.min, r.max);
    if r.step > 0.0 {
        let n = ((v - r.min) / r.step).round();
        (r.min + n * r.step).clamp(r.min, r.max)
    } else {
        v
    }
}

/// Where `v` is from the least (0) to the most (1).
fn ratio(r: &Range, v: f64) -> f32 {
    if r.max > r.min {
        ((v - r.min) / (r.max - r.min)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// What a key does to a value: the new value, or none when it is not one
/// of the slider's keys. `rtl`: Left grows it, Right shrinks it.
pub fn keyed(r: &Range, v: f64, key: Key, rtl: bool, page: f64) -> Option<f64> {
    let step = if r.step > 0.0 {
        r.step
    } else {
        (r.max - r.min) / 100.0
    };
    let to = match key {
        Key::UP => v + step,
        Key::DOWN => v - step,
        Key::RIGHT => v + if rtl { -step } else { step },
        Key::LEFT => v + if rtl { step } else { -step },
        Key::PAGE_UP => v + page,
        Key::PAGE_DOWN => v - page,
        Key::HOME => r.min,
        Key::END => r.max,
        _ => return None,
    };
    Some(snapped(r, to))
}

/// A tenth of the range, on its steps: what Page Up and Page Down move a
/// slider by.
pub fn tenth(r: &Range) -> f64 {
    let t = (r.max - r.min) / 10.0;
    if r.step > 0.0 {
        ((t / r.step).round() * r.step).max(r.step)
    } else {
        t
    }
}

/// The track: its rail, the accent part, and its ticks.
struct Rail {
    rail: SpriteVisual,
    fill: SpriteVisual,
    ticks: Option<Drawing>,
    /// On or off: the ticks take the rail's colour when they paint.
    on: Rc<Cell<bool>>,
}

impl Rail {
    fn new(
        cx: &Rc<Context>,
        parent: &ContainerVisual,
        enabled: bool,
        ticks: Option<usize>,
    ) -> Result<Self> {
        let rail = cx.sprite(
            parent,
            &cx.plate(Self::look(cx, enabled).0, false)?,
            (0.0, TRACK),
        )?;
        let fill = cx.sprite(
            parent,
            &cx.plate(Self::look(cx, enabled).1, false)?,
            (0.0, TRACK),
        )?;
        let on = Rc::new(Cell::new(enabled));
        let ticks = match ticks {
            Some(n) if n > 0 => {
                let me = Rc::clone(cx);
                let on = Rc::clone(&on);
                Some(Drawing::new(
                    cx,
                    parent,
                    (1.0, 1.0),
                    Box::new(move |dc, s| {
                        let px = super::pixel(dc);
                        let snap = |v: f32| (v / px).round() * px;
                        // As strong as the rail (3:1): a step a user can
                        // snap to must show (Windows 11's tick bar takes the
                        // strong fill too).
                        let colour = Self::look(&me, on.get()).0.fill;
                        // SAFETY: drawing calls between BeginDraw and EndDraw.
                        unsafe {
                            let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
                            let y = s.Height / 2.0 + TRACK / 2.0 + TICK;
                            let span = s.Width - 2.0 * INSET;
                            for k in 0..=n {
                                let x = INSET + span * k as f32 / n as f32;
                                let x = me.x(x, 0.0, s.Width);
                                dc.FillEllipse(
                                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                        point: Vector2 {
                                            X: snap(x),
                                            Y: snap(y),
                                        },
                                        radiusX: TICK / 2.0,
                                        radiusY: TICK / 2.0,
                                    },
                                    &brush,
                                );
                            }
                        }
                        Ok(())
                    }),
                )?)
            }
            _ => None,
        };
        // The ticks go under the track.
        if let Some(t) = &ticks {
            parent.Children()?.Remove(t.visual())?;
            parent.Children()?.InsertAtBottom(t.visual())?;
        }
        Ok(Self {
            rail,
            fill,
            ticks,
            on,
        })
    }

    /// The rail's look and the accent part's. The rail is as strong as a
    /// caption (3:1 and more on every surface, as Windows 11 draws it), so
    /// that the slider's length shows; off, rail and part are one faint
    /// line under a muted thumb.
    fn look(cx: &Context, enabled: bool) -> (Look, Look) {
        let r = TRACK / 2.0;
        if enabled {
            (
                Look::new(r, cx.colour(TEXT_TERTIARY), None),
                Look::new(r, cx.accent, None),
            )
        } else {
            (
                Look::new(r, cx.colour(LINE_STRONG), None),
                Look::new(r, cx.colour(LINE_STRONG), None),
            )
        }
    }

    fn restyle(&self, cx: &Context, enabled: bool) -> Result<()> {
        let (rail, fill) = Self::look(cx, enabled);
        self.rail.SetBrush(&cx.plate(rail, false)?)?;
        self.fill.SetBrush(&cx.plate(fill, false)?)?;
        self.on.set(enabled);
        if let Some(t) = &self.ticks {
            t.repaint()?;
        }
        Ok(())
    }

    /// Lays it out in a slider `w` × `h`; the accent part from `a` to `b`
    /// (0 to 1 along the range, from the right edge if `rtl`).
    fn place(&self, cx: &Context, rtl: bool, w: f32, h: f32, a: f32, b: f32) -> Result<()> {
        let y = cx.snap(h / 2.0 - TRACK / 2.0);
        let span = (w - 2.0 * INSET).max(0.0);
        self.rail.SetOffset(v3(INSET, y))?;
        self.rail.SetSize(v2(span, TRACK))?;
        let from = INSET + span * a.min(b);
        let to = INSET + span * a.max(b);
        let fw = to - from;
        self.fill
            .SetOffset(v3(if rtl { w - from - fw } else { from }, y))?;
        self.fill.SetSize(v2(fw, TRACK))?;
        if let Some(t) = &self.ticks {
            t.resize(cx, (w, h))?;
        }
        Ok(())
    }
}

/// A thumb: a disc with an accent dot, which grows while dragged (the dot
/// alone under the pointer); its own focus ring; its value bubble.
struct Thumb {
    holder: ContainerVisual,
    grow: Animated,
    plate: Plate,
    dot: SpriteVisual,
    dot_grow: Animated,
    ring: ShapeVisual,
    bubble: ContainerVisual,
    bubble_fade: Animated,
    bubble_text: Rc<RefCell<String>>,
    bubble_drawing: Drawing,
    /// Where its middle is, from the slider's left edge.
    x: Cell<f32>,
}

impl Thumb {
    fn new(cx: &Rc<Context>, parent: &ContainerVisual, enabled: bool) -> Result<Self> {
        let c = cx.ui.compositor();
        let holder = c.CreateContainerVisual()?;
        holder.SetSize(v2(THUMB_DRAGGED, THUMB_DRAGGED))?;
        parent.Children()?.InsertAtTop(&holder)?;
        let body = c.CreateContainerVisual()?;
        body.SetSize(v2(THUMB_DRAGGED, THUMB_DRAGGED))?;
        body.SetCenterPoint(Vector3 {
            X: THUMB_DRAGGED / 2.0,
            Y: THUMB_DRAGGED / 2.0,
            Z: 0.0,
        })?;
        let rest = THUMB / THUMB_DRAGGED;
        body.SetScale(Vector3 {
            X: rest,
            Y: rest,
            Z: 1.0,
        })?;
        holder.Children()?.InsertAtTop(&body)?;
        let plate = Plate::new(cx, &body, Self::disc(cx, enabled))?;
        let dot_size = THUMB_DOT / rest;
        let dot = cx.sprite(
            &body,
            &cx.plate(Self::dot(cx, enabled), false)?,
            (dot_size, dot_size),
        )?;
        let at = (THUMB_DRAGGED - dot_size) / 2.0;
        dot.SetOffset(v3(at, at))?;
        dot.SetCenterPoint(Vector3 {
            X: dot_size / 2.0,
            Y: dot_size / 2.0,
            Z: 0.0,
        })?;

        // Its own focus ring (`02` §4: 2 px of accent, 2 px out).
        let ring = c.CreateShapeVisual()?;
        let ellipse: CompositionEllipseGeometry = c.CreateEllipseGeometry()?;
        let ring_shape = c.CreateSpriteShapeWithGeometry(&ellipse)?;
        ring_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(cx.accent))?)?;
        let px = 1.0 / cx.scale;
        ring_shape.SetStrokeThickness(focus::RING_PX * px)?;
        let middle = THUMB / 2.0 + (focus::GAP_PX + focus::RING_PX / 2.0) * px;
        ellipse.SetRadius(v2(middle, middle))?;
        ellipse.SetCenter(v2(THUMB_DRAGGED / 2.0 + 8.0, THUMB_DRAGGED / 2.0 + 8.0))?;
        ring.SetSize(v2(THUMB_DRAGGED + 16.0, THUMB_DRAGGED + 16.0))?;
        ring.SetOffset(v3(-8.0, -8.0))?;
        ring.Shapes()?.Append(&ring_shape)?;
        ring.SetIsVisible(false)?;
        holder.Children()?.InsertAtTop(&ring)?;

        // The value bubble, above it.
        let bubble = c.CreateContainerVisual()?;
        bubble.SetOpacity(0.0)?;
        holder.Children()?.InsertAtTop(&bubble)?;
        let look = Look::new(
            radius::XS,
            cx.colour(BG_OVERLAY),
            Some(cx.colour(LINE_STRONG)),
        );
        cx.layer(&bubble, &cx.plate(look, false)?)?;
        let bubble_text = Rc::new(RefCell::new(String::new()));
        let text = Rc::clone(&bubble_text);
        let me = Rc::clone(cx);
        let colour = cx.colour(TEXT_PRIMARY);
        let bubble_drawing = Drawing::new(
            cx,
            &bubble,
            (1.0, 1.0),
            Box::new(move |dc, s| {
                centred(
                    &me,
                    dc,
                    &text.borrow(),
                    Style::CAPTION.number(),
                    colour,
                    (s.Width / 2.0, s.Height / 2.0),
                )
            }),
        )?;
        Ok(Self {
            grow: Animated::new(cx.motion(), &body.cast()?)?,
            dot_grow: Animated::new(cx.motion(), &dot.cast()?)?,
            bubble_fade: Animated::new(cx.motion(), &bubble.cast()?)?,
            holder,
            plate,
            dot,
            ring,
            bubble,
            bubble_text,
            bubble_drawing,
            x: Cell::new(0.0),
        })
    }

    fn disc(cx: &Context, enabled: bool) -> Look {
        let r = THUMB_DRAGGED / 2.0;
        if enabled {
            Look::new(r, cx.colour(BG_OVERLAY), Some(cx.colour(LINE_STRONG)))
        } else {
            Look::new(r, cx.colour(BG_OVERLAY), Some(cx.colour(LINE_SUBTLE)))
        }
    }

    fn dot(cx: &Context, enabled: bool) -> Look {
        let r = THUMB_DOT / 2.0 / (THUMB / THUMB_DRAGGED);
        Look::new(r, if enabled { cx.accent } else { muted(cx) }, None)
    }

    fn restyle(&self, cx: &Context, enabled: bool) -> Result<()> {
        self.plate.set_look(cx, Self::disc(cx, enabled))?;
        self.dot.SetBrush(&cx.plate(Self::dot(cx, enabled), false)?)
    }

    /// Under the pointer or not: the disc's edge strengthens and the dot
    /// grows, with `m.snap` when `animate` (at once with reduced motion).
    fn hover(&self, cx: &Context, on: bool, animate: bool) -> Result<()> {
        self.plate.hover(on, animate)?;
        let s = if on { THUMB_DOT_HOVER / THUMB_DOT } else { 1.0 };
        let spring = (animate && !cx.motion().reduced()).then_some(SNAP);
        self.dot_grow.scale(Vector3 { X: s, Y: s, Z: 1.0 }, spring)
    }

    /// Its middle at `x` (from the left edge) in a slider `h` high.
    fn place(&self, cx: &Context, x: f32, h: f32) -> Result<()> {
        self.x.set(x);
        self.holder.SetOffset(v3(
            cx.snap(x - THUMB_DRAGGED / 2.0),
            cx.snap(h / 2.0 - THUMB_DRAGGED / 2.0),
        ))
    }

    /// Dragged or not: it grows to its dragged size and shows its value
    /// above it, with `m.snap` (at once with reduced motion).
    fn drag(&self, cx: &Context, on: bool) -> Result<()> {
        let s = if on { 1.0 } else { THUMB / THUMB_DRAGGED };
        let spring = (!cx.motion().reduced()).then_some(SNAP);
        self.grow.scale(Vector3 { X: s, Y: s, Z: 1.0 }, spring)?;
        self.bubble_fade
            .opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))
    }

    fn dragged(&self) -> bool {
        self.grow.target(crate::motion::Prop::Scale)[0] > 0.99
    }

    /// Its bubble reads `text`.
    fn say(&self, cx: &Context, text: &str) -> Result<()> {
        if *self.bubble_text.borrow() == text {
            return Ok(());
        }
        *self.bubble_text.borrow_mut() = text.to_owned();
        let w = (cx.measure(text, Style::CAPTION.number()) + 2.0 * BUBBLE_PAD.0).ceil();
        let h = (line_height(cx, Style::CAPTION) + 2.0 * BUBBLE_PAD.1).ceil();
        self.bubble.SetSize(v2(w, h))?;
        self.bubble
            .SetOffset(v3(cx.snap(THUMB_DRAGGED / 2.0 - w / 2.0), -BUBBLE_GAP - h))?;
        self.bubble_drawing.resize(cx, (w, h))?;
        self.bubble_drawing.repaint()
    }

    fn show_ring(&self, on: bool) -> Result<()> {
        self.ring.SetIsVisible(on)
    }
}

// ---------------------------------------------------------------- Slider

/// A slider (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Slider(Rc<SliderInner>);

struct SliderInner {
    base: Base,
    name: String,
    range: Cell<Range>,
    default: Cell<Option<f64>>,
    /// Where its accent part starts; none, at its least value.
    origin: Cell<Option<f64>>,
    ticks: Cell<bool>,
    format: RefCell<Format>,
    shown: RefCell<Option<SliderShown>>,
    on_change: Handler<f64>,
    on_settle: Handler<f64>,
    /// The pointer pressed at this x, the value then.
    grab: Cell<Option<f32>>,
    /// A change the pointer made that has not settled yet.
    moved: Cell<bool>,
    /// It runs left to right in both directions.
    left_to_right: Cell<bool>,
}

struct SliderShown {
    rail: Rail,
    thumb: Thumb,
}

impl Slider {
    /// A slider named `name` over `range` (its value inside it).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, range: Range) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(SLIDER_WIDTH, SLIDER))),
            Props::default(),
        );
        let range = Range {
            value: snapped(&range, range.value),
            ..range
        };
        // Its thumb has its own ring, and grows instead of the whole
        // slider shrinking.
        let base = Base::control(cx, node, radius::SM)?;
        base.without_ring();
        base.without_shrink();
        Ok(Self(Rc::new(SliderInner {
            base,
            name: name.to_owned(),
            range: Cell::new(range),
            default: Cell::new(None),
            origin: Cell::new(None),
            ticks: Cell::new(false),
            format: RefCell::new(plain()),
            shown: RefCell::default(),
            on_change: Handler::default(),
            on_settle: Handler::default(),
            grab: Cell::new(None),
            moved: Cell::new(false),
            left_to_right: Cell::new(false),
        })))
    }

    /// It runs left to right in a right-to-left window too, as a media
    /// position does (Material's bidirectionality; Windows' media
    /// controls).
    pub fn left_to_right(self) -> Self {
        self.0.left_to_right.set(true);
        self
    }

    /// Its width (the default: [`SLIDER_WIDTH`]).
    pub fn width(self, tree: &mut Tree, w: f32) -> Self {
        tree.set_kind(
            self.0.base.node,
            Kind::Leaf(Leaf::Fixed(Size::new(w, SLIDER))),
        );
        self
    }

    /// A double click puts it back to `v`.
    pub fn default_value(self, v: f64) -> Self {
        self.0.default.set(Some(v));
        self
    }

    /// Its accent part goes from `v` to the thumb: one that moves
    /// something either way from where it is shows nothing while it moves
    /// it nowhere (Material's centred slider).
    pub fn origin(self, v: f64) -> Self {
        self.0.origin.set(Some(v));
        self
    }

    /// Shows a tick at each step.
    pub fn ticks(self) -> Self {
        self.0.ticks.set(true);
        self
    }

    /// How its value reads, in the bubble and to assistive technology.
    pub fn format(self, f: impl Fn(f64) -> String + 'static) -> Self {
        *self.0.format.borrow_mut() = Rc::new(f);
        self
    }

    pub fn value(&self) -> f64 {
        self.0.range.get().value
    }

    pub fn on_change(&self, f: impl Fn(f64) + 'static) {
        self.0.on_change.set(f);
    }

    /// `f` is told the value once the user is done moving it: when the
    /// pointer lets go after it moved, after each key, after a double
    /// click's reset. For a change too costly to follow every step.
    pub fn on_settle(&self, f: impl Fn(f64) + 'static) {
        self.0.on_settle.set(f);
    }

    /// Sets its value (the app's doing: no change is reported).
    pub fn set_value(&self, v: f64) -> Result<()> {
        self.0.set(v, false)
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            if let Some(s) = self.0.shown.borrow().as_ref() {
                let cx = &self.0.base.cx;
                s.rail.restyle(cx, on)?;
                s.thumb.restyle(cx, on)?;
                s.thumb.drag(cx, false)?;
            }
        }
        Ok(())
    }

    /// Whether its thumb shows dragged.
    pub fn dragged(&self) -> bool {
        self.0
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.thumb.dragged())
    }

    /// Where its thumb's middle is, from its left edge (DIPs).
    pub fn thumb(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map_or(0.0, |s| s.thumb.x.get())
    }
}

impl SliderInner {
    /// Whether its minimum is at its right edge.
    fn rtl(&self) -> bool {
        self.base.cx.rtl() && !self.left_to_right.get()
    }

    fn text(&self, v: f64) -> String {
        (self.format.borrow())(v)
    }

    /// The value at `x` in the window.
    fn at(&self, x: f32) -> f64 {
        let (w, _) = self.base.size();
        let local = self.base.local((x, 0.0)).0;
        let local = if self.rtl() { w - local } else { local };
        let t = ((local - INSET) / (w - 2.0 * INSET).max(1.0)).clamp(0.0, 1.0) as f64;
        let r = self.range.get();
        snapped(&r, r.min + t * (r.max - r.min))
    }

    /// Takes `v`; `report` it to the app when it changed.
    fn set(&self, v: f64, report: bool) -> Result<()> {
        let r = self.range.get();
        let v = snapped(&r, v);
        let changed = v != r.value;
        self.range.set(Range { value: v, ..r });
        self.arrange()?;
        if changed && report {
            self.on_change.call(v);
            if self.grab.get().is_some() {
                self.moved.set(true);
            } else {
                self.on_settle.call(v);
            }
        }
        Ok(())
    }

    /// The pointer let go: a change it made has settled.
    fn let_go(&self) {
        self.grab.set(None);
        if self.moved.replace(false) {
            self.on_settle.call(self.range.get().value);
        }
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        let r = self.range.get();
        let t = ratio(&r, r.value);
        let x = INSET + (w - 2.0 * INSET).max(0.0) * t;
        let rtl = self.rtl();
        let from = self.origin.get().map_or(0.0, |v| ratio(&r, v));
        s.rail.place(cx, rtl, w, h, from, t)?;
        s.thumb.place(cx, if rtl { w - x } else { x }, h)?;
        s.thumb.say(cx, &self.text(r.value))
    }
}

impl Widget for Slider {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let enabled = me.base.enabled();
        let r = me.range.get();
        let ticks =
            (me.ticks.get() && r.step > 0.0).then(|| ((r.max - r.min) / r.step).round() as usize);
        let rail = Rail::new(&cx, &me.base.root, enabled, ticks)?;
        let thumb = Thumb::new(&cx, &me.base.root, enabled)?;
        *me.shown.borrow_mut() = Some(SliderShown { rail, thumb });
        me.arrange()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree)?;
        self.0.arrange()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(
            self.0.base.node,
            Interactive {
                draggable: true,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = me.base.node;
        if !me.base.enabled() && !lets_go(event) {
            return Ok(false);
        }
        let cx = &me.base.cx;
        let thumb = |f: &dyn Fn(&Thumb) -> Result<()>| -> Result<()> {
            match me.shown.borrow().as_ref() {
                Some(s) => f(&s.thumb),
                None => Ok(()),
            }
        };
        match *event {
            Event::Hover(n, on) if n == node => {
                me.base.set_hovered(on);
                thumb(&|t| t.hover(cx, me.base.hovered(), true))?;
            }
            Event::Press(n, on) if n == node => {
                thumb(&|t| t.drag(cx, on || me.base.pinned() == Some(Pin::Press)))?;
                if !on {
                    me.let_go();
                }
            }
            Event::Down(n, p, count) if n == node => {
                if count == 2 {
                    if let Some(d) = me.default.get() {
                        me.set(d, true)?;
                        me.grab.set(None);
                        return Ok(true);
                    }
                }
                me.grab.set(Some(p.0));
                me.set(me.at(p.0), true)?;
                thumb(&|t| t.show_ring(false))?;
            }
            Event::Drag(n, (dx, _)) if n == node => {
                if let Some(x) = me.grab.get() {
                    me.set(me.at(x + dx), true)?;
                }
            }
            Event::DragEnd(n, _) if n == node => {
                me.let_go();
                thumb(&|t| t.drag(cx, false))?;
            }
            Event::Focus(n, on) if n == node => {
                let shown = on && window.focus_shown();
                thumb(&|t| t.show_ring(shown))?;
            }
            Event::Key(Some(n), chord) if n == node && chord.mods == Mods::NONE => {
                let r = me.range.get();
                let Some(v) = keyed(&r, r.value, chord.key, me.rtl(), tenth(&r)) else {
                    return Ok(false);
                };
                me.set(v, true)?;
                thumb(&|t| t.show_ring(window.focused() == Some(node) && window.focus_shown()))?;
            }
            // As the keys would: from assistive technology.
            Event::SetValue(n, Value::Number(v)) if n == node => me.set(v, true)?,
            Event::DragStart(n) | Event::Invoke(n, _) if n == node => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        a.enabled = me.base.enabled();
        let r = me.range.get();
        a.range = Some(r);
        a.page = Some(tenth(&r));
        a.value = Some(me.text(r.value));
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            let cx = &me.base.cx;
            s.thumb.hover(&me.base.cx, me.base.hovered(), false)?;
            s.thumb.drag(cx, pin == Some(Pin::Press))?;
            s.thumb.show_ring(pin == Some(Pin::Focus))?;
        }
        Ok(())
    }
}

/// What a control hears even when it was greyed while it was held: that it
/// is held no more.
fn lets_go(event: &Event) -> bool {
    matches!(event, Event::Press(_, false) | Event::DragEnd(..))
}

// ----------------------------------------------------------- RangeSlider

/// A slider with two thumbs: the least and the most of a span (see the
/// module). Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct RangeSlider(Rc<RangeInner>);

struct RangeInner {
    cx: Rc<Context>,
    node: NodeId,
    /// The low thumb's, then the high thumb's.
    bases: [Base; 2],
    names: [String; 2],
    range: Cell<Range>,
    values: Cell<[f64; 2]>,
    ticks: Cell<bool>,
    format: RefCell<Format>,
    shown: RefCell<Option<RangeShown>>,
    on_change: Handler<(f64, f64)>,
    /// The thumb the pointer holds, and where it was pressed.
    grab: Cell<Option<(usize, f32)>>,
    /// It runs left to right in both directions.
    left_to_right: Cell<bool>,
}

struct RangeShown {
    rail: Rail,
    thumbs: [Thumb; 2],
}

impl RangeSlider {
    /// A slider over `range` whose thumbs are named `names` (the least's,
    /// the most's), at `values`.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        names: [&str; 2],
        range: Range,
        values: [f64; 2],
    ) -> Result<Self> {
        let node = tree.add(Kind::Overlay, Props::default());
        let mut leaf = || {
            let n = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(SLIDER_WIDTH, SLIDER))),
                Props::default(),
            );
            tree.append(node, n);
            n
        };
        let (low, high) = (leaf(), leaf());
        let lo = snapped(&range, values[0].min(values[1]));
        let hi = snapped(&range, values[0].max(values[1]));
        // Each thumb has its own ring.
        let bases = [
            Base::new(cx, low, radius::SM)?,
            Base::new(cx, high, radius::SM)?,
        ];
        for b in &bases {
            b.without_ring();
            b.without_shrink();
        }
        Ok(Self(Rc::new(RangeInner {
            cx: Rc::clone(cx),
            node,
            bases,
            names: names.map(str::to_owned),
            range: Cell::new(range),
            values: Cell::new([lo, hi]),
            ticks: Cell::new(false),
            format: RefCell::new(plain()),
            shown: RefCell::default(),
            on_change: Handler::default(),
            grab: Cell::new(None),
            left_to_right: Cell::new(false),
        })))
    }

    /// It runs left to right in a right-to-left window too, as
    /// [`Slider::left_to_right`] has it: a part of a video.
    pub fn left_to_right(self) -> Self {
        self.0.left_to_right.set(true);
        self
    }

    pub fn width(self, tree: &mut Tree, w: f32) -> Self {
        for b in &self.0.bases {
            tree.set_kind(b.node, Kind::Leaf(Leaf::Fixed(Size::new(w, SLIDER))));
        }
        self
    }

    pub fn ticks(self) -> Self {
        self.0.ticks.set(true);
        self
    }

    pub fn format(self, f: impl Fn(f64) -> String + 'static) -> Self {
        *self.0.format.borrow_mut() = Rc::new(f);
        self
    }

    pub fn values(&self) -> (f64, f64) {
        let [a, b] = self.0.values.get();
        (a, b)
    }

    /// The thumbs' nodes: the least's, the most's.
    pub fn thumbs(&self) -> [NodeId; 2] {
        [self.0.bases[0].node, self.0.bases[1].node]
    }

    pub fn on_change(&self, f: impl Fn((f64, f64)) + 'static) {
        self.0.on_change.set(f);
    }

    pub fn set_values(&self, low: f64, high: f64) -> Result<()> {
        let r = self.0.range.get();
        self.0
            .values
            .set([snapped(&r, low.min(high)), snapped(&r, low.max(high))]);
        self.0.arrange()
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let mut changed = false;
        for b in &self.0.bases {
            changed |= b.set_enabled(on)?;
        }
        if changed {
            if let Some(s) = self.0.shown.borrow().as_ref() {
                let cx = &self.0.cx;
                s.rail.restyle(cx, on)?;
                for t in &s.thumbs {
                    t.restyle(cx, on)?;
                    t.drag(cx, false)?;
                }
            }
        }
        Ok(())
    }
}

impl RangeInner {
    /// Whether its least is at its right edge.
    fn rtl(&self) -> bool {
        self.cx.rtl() && !self.left_to_right.get()
    }

    fn text(&self, v: f64) -> String {
        (self.format.borrow())(v)
    }

    fn at(&self, x: f32) -> f64 {
        let base = &self.bases[0];
        let (w, _) = base.size();
        let local = base.local((x, 0.0)).0;
        let local = if self.rtl() { w - local } else { local };
        let t = ((local - INSET) / (w - 2.0 * INSET).max(1.0)).clamp(0.0, 1.0) as f64;
        let r = self.range.get();
        snapped(&r, r.min + t * (r.max - r.min))
    }

    /// Thumb `i` to `v`, kept on its side of the other.
    fn set(&self, i: usize, v: f64, report: bool) -> Result<()> {
        let r = self.range.get();
        let mut values = self.values.get();
        let v = snapped(&r, v);
        let v = if i == 0 {
            v.min(values[1])
        } else {
            v.max(values[0])
        };
        let changed = values[i] != v;
        values[i] = v;
        self.values.set(values);
        self.arrange()?;
        if changed && report {
            self.on_change.call((values[0], values[1]));
        }
        Ok(())
    }

    /// The thumb nearer `x` in the window; on a tie, the one that can move
    /// that way.
    fn nearer(&self, x: f32) -> usize {
        let v = self.at(x);
        let [a, b] = self.values.get();
        if (v - a).abs() < (v - b).abs() {
            0
        } else if (v - a).abs() > (v - b).abs() || v > b {
            1
        } else {
            0
        }
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let (w, h) = self.bases[0].size();
        let r = self.range.get();
        let values = self.values.get();
        let t = values.map(|v| ratio(&r, v));
        let rtl = self.rtl();
        s.rail.place(cx, rtl, w, h, t[0], t[1])?;
        for (k, thumb) in s.thumbs.iter().enumerate() {
            let x = INSET + (w - 2.0 * INSET).max(0.0) * t[k];
            thumb.place(cx, if rtl { w - x } else { x }, h)?;
            thumb.say(cx, &self.text(values[k]))?;
        }
        Ok(())
    }

    fn thumb(&self, i: usize, f: impl FnOnce(&Thumb) -> Result<()>) -> Result<()> {
        match self.shown.borrow().as_ref() {
            Some(s) => f(&s.thumbs[i]),
            None => Ok(()),
        }
    }
}

impl Widget for RangeSlider {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        for b in &me.bases {
            b.show(tree, scene)?;
        }
        let enabled = me.bases[0].enabled();
        let r = me.range.get();
        let ticks =
            (me.ticks.get() && r.step > 0.0).then(|| ((r.max - r.min) / r.step).round() as usize);
        let rail = Rail::new(&cx, &me.bases[0].root, enabled, ticks)?;
        let thumbs = [
            Thumb::new(&cx, &me.bases[0].root, enabled)?,
            Thumb::new(&cx, &me.bases[1].root, enabled)?,
        ];
        *me.shown.borrow_mut() = Some(RangeShown { rail, thumbs });
        me.arrange()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        for b in &self.0.bases {
            b.place(tree)?;
        }
        self.0.arrange()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for b in &self.0.bases {
            map.insert(
                b.node,
                Interactive {
                    draggable: true,
                    ..b.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Down(n, _, _)
            | Event::Drag(n, _)
            | Event::DragStart(n)
            | Event::DragEnd(n, _)
            | Event::Focus(n, _)
            | Event::Invoke(n, _)
            | Event::Key(Some(n), _)
            | Event::SetValue(n, _) => n,
            _ => return Ok(false),
        };
        let Some(i) = me.bases.iter().position(|b| b.node == node) else {
            return Ok(false);
        };
        if !me.bases[i].enabled() {
            return Ok(true);
        }
        let cx = &me.cx;
        match *event {
            Event::Hover(_, on) => {
                for (k, b) in me.bases.iter().enumerate() {
                    b.set_hovered(on);
                    let hovered = b.hovered();
                    me.thumb(k, |t| t.hover(cx, hovered, true))?;
                }
            }
            Event::Press(_, on) => {
                if !on {
                    if let Some((k, _)) = me.grab.take() {
                        me.thumb(k, |t| t.drag(cx, false))?;
                    }
                }
            }
            Event::Down(_, p, _) => {
                let k = me.nearer(p.0);
                me.grab.set(Some((k, p.0)));
                me.thumb(k, |t| t.drag(cx, true))?;
                me.set(k, me.at(p.0), true)?;
                if k != i {
                    window.focus(Some(me.bases[k].node), Some(false));
                }
            }
            Event::Drag(_, (dx, _)) => {
                if let Some((k, x)) = me.grab.get() {
                    me.set(k, me.at(x + dx), true)?;
                }
            }
            Event::DragEnd(_, _) => {
                if let Some((k, _)) = me.grab.take() {
                    me.thumb(k, |t| t.drag(cx, false))?;
                }
            }
            Event::Focus(_, on) => {
                let shown = on && window.focus_shown();
                me.thumb(i, |t| t.show_ring(shown))?;
            }
            Event::Key(_, chord) if chord.mods == Mods::NONE => {
                let r = me.range.get();
                let v = me.values.get()[i];
                let Some(to) = keyed(&r, v, chord.key, me.rtl(), tenth(&r)) else {
                    return Ok(false);
                };
                me.set(i, to, true)?;
                let shown = window.focus_shown();
                me.thumb(i, |t| t.show_ring(shown))?;
            }
            // As the keys would: from assistive technology.
            Event::SetValue(_, Value::Number(v)) => me.set(i, v, true)?,
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let r = me.range.get();
        let values = me.values.get();
        for (k, b) in me.bases.iter().enumerate() {
            let mut a = Access::new(b.node, Role::Slider, me.names[k].clone());
            a.enabled = b.enabled();
            // Each thumb's range ends at the other.
            a.range = Some(Range {
                min: if k == 0 { r.min } else { values[0] },
                max: if k == 0 { values[1] } else { r.max },
                value: values[k],
                step: r.step,
            });
            a.page = Some(tenth(&r));
            a.value = Some(me.text(values[k]));
            out.push(a);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        for b in &me.bases {
            b.set_pin(pin)?;
        }
        if let Some(s) = me.shown.borrow().as_ref() {
            let cx = &me.cx;
            for (k, t) in s.thumbs.iter().enumerate() {
                t.hover(cx, me.bases[k].hovered(), false)?;
                // The low thumb shows pressed and focused.
                t.drag(cx, k == 0 && pin == Some(Pin::Press))?;
                t.show_ring(k == 0 && pin == Some(Pin::Focus))?;
            }
        }
        Ok(())
    }
}

// --------------------------------------------------------------- Odometer

/// A glyph drawn once: its surface and its width.
struct Glyph {
    _surface: Surface,
    brush: windows::UI::Composition::CompositionBrush,
    w: f32,
}

/// The glyphs drawn, by character and colour.
type Glyphs = HashMap<(char, [u32; 4]), Rc<Glyph>>;

/// A character on show.
struct Digit {
    c: char,
    x: f32,
    sprite: SpriteVisual,
    moved: Animated,
}

/// A number that rolls digit by digit when it changes (`02` §5): each
/// character that changed slides out and its new one in, up when the
/// number grew and down when it shrank, with `m.snap`; with reduced motion
/// the new one fades in. Left to right in both directions (numbers are).
pub struct Odometer {
    cx: Rc<Context>,
    holder: ContainerVisual,
    style: Style,
    colour: Cell<Color>,
    glyphs: RefCell<Glyphs>,
    digits: RefCell<Vec<Digit>>,
    text: RefCell<String>,
    height: f32,
}

impl Odometer {
    pub fn new(
        cx: &Rc<Context>,
        parent: &ContainerVisual,
        style: Style,
        colour: Color,
    ) -> Result<Self> {
        let c = cx.ui.compositor();
        let holder = c.CreateContainerVisual()?;
        holder.SetClip(&c.CreateInsetClip()?)?;
        parent.Children()?.InsertAtTop(&holder)?;
        Ok(Self {
            cx: Rc::clone(cx),
            holder,
            style,
            colour: Cell::new(colour),
            glyphs: RefCell::default(),
            digits: RefCell::default(),
            text: RefCell::default(),
            height: line_height(cx, style).ceil(),
        })
    }

    pub fn visual(&self) -> &ContainerVisual {
        &self.holder
    }

    /// The width of `text` as it shows.
    pub fn measure(&self, text: &str) -> f32 {
        text.chars()
            .map(|c| self.glyph(c).map_or(0.0, |g| g.w))
            .sum()
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn text(&self) -> String {
        self.text.borrow().clone()
    }

    fn glyph(&self, c: char) -> Result<Rc<Glyph>> {
        let colour = self.colour.get();
        let key = (c, super::bits(colour));
        if let Some(g) = self.glyphs.borrow().get(&key) {
            return Ok(Rc::clone(g));
        }
        let cx = &self.cx;
        let s = c.to_string();
        let para = crate::text::Para::new(crate::layout::Direction::Ltr).single_line();
        let size = cx.text.measure(&s, self.style, para, f32::INFINITY)?;
        let (w, h) = (size.w, self.height);
        let text = Rc::clone(&cx.text);
        let style = self.style;
        let surface = cx.ui.surfaces().create(
            windows::Foundation::Size {
                Width: w.max(1.0),
                Height: h,
            },
            cx.scale,
            Box::new(move |dc, sz| {
                let layout = text.layout(&s, style, para, f32::INFINITY)?;
                let m = layout.size();
                layout.draw(dc, 0.0, (sz.Height - m.h) / 2.0, colour)
            }),
        )?;
        let glyph = Rc::new(Glyph {
            brush: surface.brush().cast()?,
            _surface: surface,
            w,
        });
        self.glyphs.borrow_mut().insert(key, Rc::clone(&glyph));
        Ok(glyph)
    }

    /// Shows `text` in `colour`: what changed rolls, up when `grew`, down
    /// when not; at once when `roll` is off.
    pub fn set(&self, text: &str, colour: Color, roll: bool, grew: bool) -> Result<()> {
        let recolour = self.colour.replace(colour) != colour;
        let before = self.text.replace(text.to_owned());
        let chars: Vec<char> = text.chars().collect();
        let mut xs = Vec::with_capacity(chars.len());
        let mut x = 0.0;
        for &c in &chars {
            xs.push(x);
            x += self.glyph(c)?.w;
        }
        self.holder.SetSize(v2(x, self.height))?;
        let roll = roll && !recolour && before != text;
        let mut old: Vec<Option<Digit>> = std::mem::take(&mut *self.digits.borrow_mut())
            .into_iter()
            .map(Some)
            .collect();
        let n_old = old.len();
        let mut digits = Vec::with_capacity(chars.len());
        let h = self.height;
        let (enter, leave) = if grew { (h, -h) } else { (-h, h) };
        // Matched from the right: the ones stay where they are.
        for (i, &c) in chars.iter().enumerate() {
            let from_right = chars.len() - 1 - i;
            let kept = (from_right < n_old && !recolour)
                .then(|| n_old - 1 - from_right)
                .filter(|&k| old[k].as_ref().is_some_and(|d| d.c == c))
                .and_then(|k| old[k].take());
            if let Some(mut d) = kept {
                // Kept: moved to its new place at once.
                d.x = xs[i];
                d.moved.offset(v3(d.x, 0.0), None)?;
                digits.push(d);
                continue;
            }
            let g = self.glyph(c)?;
            let sprite = self.cx.ui.compositor().CreateSpriteVisual()?;
            sprite.SetBrush(&g.brush)?;
            sprite.SetSize(v2(g.w, h))?;
            self.holder.Children()?.InsertAtTop(&sprite)?;
            let moved = Animated::new(self.cx.motion(), &sprite.cast()?)?;
            if roll {
                moved.offset(v3(xs[i], enter), None)?;
                moved.offset(v3(xs[i], 0.0), Some(SNAP))?;
            } else {
                moved.offset(v3(xs[i], 0.0), None)?;
            }
            digits.push(Digit {
                c,
                x: xs[i],
                sprite,
                moved,
            });
        }
        // What is left goes: rolled out, or at once.
        for d in old.into_iter().flatten() {
            if roll {
                let holder = self.holder.clone();
                let sprite = d.sprite.clone();
                d.moved.offset(v3(d.x, leave), Some(SNAP))?;
                d.moved.when_still(move || {
                    tell(holder.Children().and_then(|c| c.Remove(&sprite)));
                });
            } else {
                self.holder.Children()?.Remove(&d.sprite)?;
            }
        }
        *self.digits.borrow_mut() = digits;
        Ok(())
    }

    /// Whether a digit is rolling.
    pub fn rolling(&self) -> bool {
        self.digits.borrow().iter().any(|d| d.moved.moving())
            || self
                .holder
                .Children()
                .is_ok_and(|c| c.Count().unwrap_or(0) as usize > self.digits.borrow().len())
    }
}

// --------------------------------------------------------------- Stepper

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Less,
    More,
}

/// A number with − and + (see the module). Cloning gives another handle
/// to the same one.
#[derive(Clone)]
pub struct Stepper(Rc<StepperInner>);

struct StepperInner {
    base: Base,
    name: String,
    range: Cell<Range>,
    format: RefCell<Format>,
    shown: RefCell<Option<StepperShown>>,
    on_change: Handler<f64>,
    /// The part the pointer pressed.
    held: Cell<Option<Part>>,
    /// The part pinned hovered or pressed (the Gallery's rows of states).
    pinned: Cell<Option<Part>>,
}

struct StepperShown {
    plate: Plate,
    parts: [PartShown; 2],
    number: Odometer,
}

struct PartShown {
    root: ContainerVisual,
    plate: Plate,
    icon: SpriteVisual,
    press: Animated,
    icon_kind: Icon,
}

impl Stepper {
    /// A stepper named `name` over `range`.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, range: Range) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        let range = Range {
            value: snapped(&range, range.value),
            ..range
        };
        let inner = Rc::new(StepperInner {
            base: Base::new(cx, node, radius::SM)?,
            name: name.to_owned(),
            range: Cell::new(range),
            format: RefCell::new(plain()),
            shown: RefCell::default(),
            on_change: Handler::default(),
            held: Cell::new(None),
            pinned: Cell::new(None),
        });
        inner.measure(tree);
        Ok(Self(inner))
    }

    pub fn format(self, tree: &mut Tree, f: impl Fn(f64) -> String + 'static) -> Self {
        *self.0.format.borrow_mut() = Rc::new(f);
        self.0.measure(tree);
        self
    }

    pub fn value(&self) -> f64 {
        self.0.range.get().value
    }

    pub fn on_change(&self, f: impl Fn(f64) + 'static) {
        self.0.on_change.set(f);
    }

    pub fn set_value(&self, v: f64) -> Result<()> {
        self.0.set(v, false, false)
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }

    /// The number as it shows.
    pub fn text(&self) -> String {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.number.text())
            .unwrap_or_default()
    }

    /// Whether its number is rolling.
    pub fn rolling(&self) -> bool {
        self.0
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.number.rolling())
    }

    /// Pins hovered and pressed looks on its + (the Gallery's rows of
    /// states).
    pub fn pin_more(&self) {
        self.0.pinned.set(Some(Part::More));
    }
}

impl StepperInner {
    fn text(&self, v: f64) -> String {
        (self.format.borrow())(v)
    }

    /// Its size: two square buttons, the number between them as wide as
    /// the widest it can show.
    fn measure(&self, tree: &mut Tree) {
        let r = self.range.get();
        let cx = &self.base.cx;
        let style = Style::BODY.number();
        let widest = [r.min, r.max, r.value]
            .iter()
            .map(|&v| cx.measure(&self.text(v), style))
            .fold(0.0, f32::max);
        let middle = (widest + 2.0 * (STEPPER_INSET + 8.0))
            .max(STEPPER_NUMBER)
            .ceil();
        tree.set_kind(
            self.base.node,
            Kind::Leaf(Leaf::Fixed(Size::new(2.0 * STEPPER + middle, STEPPER))),
        );
    }

    /// The part at `x` in the window.
    fn part(&self, x: f32) -> Option<Part> {
        let (w, _) = self.base.size();
        let local = self.base.local((x, 0.0)).0;
        let start = if self.base.cx.rtl() { w - local } else { local };
        if start < STEPPER {
            Some(Part::Less)
        } else if start > w - STEPPER {
            Some(Part::More)
        } else {
            None
        }
    }

    /// Whether `part` can change the value.
    fn can(&self, part: Part) -> bool {
        let r = self.range.get();
        self.base.enabled()
            && match part {
                Part::Less => r.value > r.min,
                Part::More => r.value < r.max,
            }
    }

    fn icon_colour(&self, part: Part) -> Color {
        let cx = &self.base.cx;
        if self.can(part) {
            cx.colour(TEXT_PRIMARY)
        } else {
            muted(cx)
        }
    }

    fn restyle(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        s.plate
            .set_look(cx, super::neutral(cx, radius::SM, self.base.enabled()))?;
        s.plate.hover(self.base.hovered(), false)?;
        for p in &s.parts {
            let part = if p.icon_kind == Icon::Minus {
                Part::Less
            } else {
                Part::More
            };
            p.icon
                .SetBrush(&cx.icon(p.icon_kind, self.icon_colour(part), BOX)?)?;
        }
        let colour = if self.base.enabled() {
            cx.colour(TEXT_PRIMARY)
        } else {
            muted(cx)
        };
        s.number
            .set(&self.text(self.range.get().value), colour, false, false)?;
        drop(shown);
        self.arrange()
    }

    /// Takes `v`: the number rolls when `roll`; `report` it to the app.
    fn set(&self, v: f64, roll: bool, report: bool) -> Result<()> {
        let r = self.range.get();
        let v = snapped(&r, v);
        if v == r.value {
            return Ok(());
        }
        self.range.set(Range { value: v, ..r });
        if let Some(s) = self.shown.borrow().as_ref() {
            let cx = &self.base.cx;
            s.number
                .set(&self.text(v), cx.colour(TEXT_PRIMARY), roll, v > r.value)?;
            for p in &s.parts {
                let part = if p.icon_kind == Icon::Minus {
                    Part::Less
                } else {
                    Part::More
                };
                p.icon
                    .SetBrush(&cx.icon(p.icon_kind, self.icon_colour(part), BOX)?)?;
            }
        }
        self.arrange()?;
        if report {
            self.on_change.call(v);
        }
        Ok(())
    }

    fn step(&self, part: Part) -> Result<()> {
        if !self.can(part) {
            return Ok(());
        }
        let r = self.range.get();
        let step = if r.step > 0.0 { r.step } else { 1.0 };
        let v = match part {
            Part::Less => r.value - step,
            Part::More => r.value + step,
        };
        self.set(v, true, true)
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        for (k, p) in s.parts.iter().enumerate() {
            let start = if k == 0 { 0.0 } else { w - STEPPER };
            p.root.SetOffset(v3(cx.x(start, STEPPER, w), 0.0))?;
        }
        let text = s.number.text();
        let nw = s.number.measure(&text);
        s.number.visual().SetOffset(v3(
            cx.snap((w - nw) / 2.0),
            cx.snap((h - s.number.height()) / 2.0),
        ))?;
        Ok(())
    }

    /// Shows which part the pointer is over or presses.
    fn parts(&self, hover: Option<Part>, held: Option<Part>, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let motion = self.base.cx.motion();
        for (k, p) in s.parts.iter().enumerate() {
            let part = if k == 0 { Part::Less } else { Part::More };
            let usable = self.can(part);
            p.plate.hover(usable && hover == Some(part), animate)?;
            let down = usable && held == Some(part);
            let scale = if down {
                crate::tokens::motion::PRESS_SCALE
            } else {
                1.0
            };
            let spring = (animate && !motion.reduced()).then_some(SNAP);
            p.press.scale(
                Vector3 {
                    X: scale,
                    Y: scale,
                    Z: 1.0,
                },
                spring,
            )?;
        }
        Ok(())
    }
}

impl Widget for Stepper {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let plate = Plate::new(
            &cx,
            &me.base.root,
            super::neutral(&cx, radius::SM, me.base.enabled()),
        )?;
        let c = cx.ui.compositor();
        let inner = radius::SM - STEPPER_INSET;
        let mut parts = Vec::new();
        for (part, icon) in [(Part::Less, Icon::Minus), (Part::More, Icon::Plus)] {
            let root = c.CreateContainerVisual()?;
            root.SetSize(v2(STEPPER, STEPPER))?;
            root.SetCenterPoint(Vector3 {
                X: STEPPER / 2.0,
                Y: STEPPER / 2.0,
                Z: 0.0,
            })?;
            me.base.root.Children()?.InsertAtTop(&root)?;
            let well = c.CreateContainerVisual()?;
            well.SetOffset(v3(STEPPER_INSET, STEPPER_INSET))?;
            well.SetSize(v2(
                STEPPER - 2.0 * STEPPER_INSET,
                STEPPER - 2.0 * STEPPER_INSET,
            ))?;
            root.Children()?.InsertAtTop(&well)?;
            let plate = Plate::new(&cx, &well, Look::new(inner, CLEAR, None))?;
            let sprite = cx.sprite(
                &root,
                &cx.icon(icon, me.icon_colour(part), BOX)?,
                (BOX, BOX),
            )?;
            let at = (STEPPER - BOX) / 2.0;
            sprite.SetOffset(v3(at, at))?;
            parts.push(PartShown {
                press: Animated::new(cx.motion(), &root.cast()?)?,
                root,
                plate,
                icon: sprite,
                icon_kind: icon,
            });
        }
        let colour = if me.base.enabled() {
            cx.colour(TEXT_PRIMARY)
        } else {
            muted(&cx)
        };
        let number = Odometer::new(&cx, &me.base.root, Style::BODY.number(), colour)?;
        number.set(&me.text(me.range.get().value), colour, false, false)?;
        let [less, more]: [PartShown; 2] = match parts.try_into() {
            Ok(p) => p,
            Err(_) => return Ok(()),
        };
        *me.shown.borrow_mut() = Some(StepperShown {
            plate,
            parts: [less, more],
            number,
        });
        me.arrange()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree)?;
        self.0.arrange()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(
            self.0.base.node,
            Interactive {
                follows_pointer: true,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = me.base.node;
        if !me.base.enabled() && !lets_go(event) {
            return Ok(false);
        }
        match *event {
            Event::Hover(n, on) if n == node => {
                me.base.set_hovered(on);
                if let Some(s) = me.shown.borrow().as_ref() {
                    s.plate.hover(me.base.hovered(), true)?;
                }
                if !on {
                    me.parts(None, None, true)?;
                }
            }
            Event::Pointer(n, p) if n == node => {
                let held = me.held.get();
                me.parts(me.part(p.0), held, true)?;
            }
            Event::Down(n, p, _) if n == node => {
                let part = me.part(p.0);
                me.held.set(part);
                me.parts(part, part, true)?;
                if let Some(part) = part {
                    me.step(part)?;
                    // At an end its button is spent.
                    me.parts(Some(part), Some(part), true)?;
                }
            }
            Event::Press(n, on) if n == node => {
                if !on {
                    let held = me.held.take();
                    me.parts(held, None, true)?;
                }
            }
            Event::Key(Some(n), chord) if n == node && chord.mods == Mods::NONE => {
                let r = me.range.get();
                let page = tenth(&r);
                let step = if r.step > 0.0 { r.step } else { 1.0 };
                let v = match chord.key {
                    Key::UP => r.value + step,
                    Key::DOWN => r.value - step,
                    Key::PAGE_UP => r.value + page,
                    Key::PAGE_DOWN => r.value - page,
                    Key::HOME => r.min,
                    Key::END => r.max,
                    _ => return Ok(false),
                };
                me.set(v, true, true)?;
            }
            // As the keys would: from assistive technology.
            Event::SetValue(n, Value::Number(v)) if n == node => me.set(v, true, true)?,
            Event::Invoke(n, _) | Event::Focus(n, _) if n == node => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::SpinButton, me.name.clone());
        a.enabled = me.base.enabled();
        let r = me.range.get();
        a.range = Some(r);
        a.page = Some(tenth(&r));
        a.value = Some(me.text(r.value));
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        // The whole stepper does not shrink when pressed: its button does.
        let whole = if pin == Some(Pin::Press) {
            Some(Pin::Hover)
        } else {
            pin
        };
        me.base.set_pin(whole)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        let part = me.pinned.get();
        let (hover, held) = match pin {
            Some(Pin::Hover) => (part, None),
            Some(Pin::Press) => (part, part),
            _ => (None, None),
        };
        me.parts(hover, held, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(min: f64, max: f64, step: f64) -> Range {
        Range {
            min,
            max,
            value: min,
            step,
        }
    }

    #[test]
    fn a_value_snaps_to_the_nearest_step_counted_from_the_least() {
        let volume = range(0.0, 100.0, 10.0);
        assert_eq!(snapped(&volume, 44.0), 40.0);
        assert_eq!(snapped(&volume, 45.0), 50.0);
        assert_eq!(snapped(&volume, -7.0), 0.0);
        assert_eq!(snapped(&volume, 130.0), 100.0);
        let temperature = range(20.0, 90.0, 5.0);
        assert_eq!(snapped(&temperature, 41.0), 40.0);
        assert_eq!(snapped(&temperature, 43.0), 45.0);
        let free = range(0.0, 1.0, 0.0);
        assert_eq!(snapped(&free, 0.337), 0.337, "no steps: as it is");
        assert_eq!(snapped(&free, 1.5), 1.0, "but inside");
    }

    #[test]
    fn where_a_value_is_runs_from_the_least_to_the_most() {
        let r = range(20.0, 90.0, 5.0);
        assert_eq!(ratio(&r, 20.0), 0.0);
        assert_eq!(ratio(&r, 55.0), 0.5);
        assert_eq!(ratio(&r, 90.0), 1.0);
        assert_eq!(ratio(&r, 0.0), 0.0);
        assert_eq!(ratio(&r, 200.0), 1.0);
        assert_eq!(ratio(&range(5.0, 5.0, 1.0), 5.0), 0.0, "an empty range");
    }

    #[test]
    fn the_keys_move_a_step_a_tenth_or_to_the_ends_sideways_as_they_point() {
        let r = range(0.0, 100.0, 10.0);
        let page = tenth(&r);
        assert_eq!(page, 10.0);
        let key = |v: f64, k: Key, rtl: bool| keyed(&r, v, k, rtl, page);
        assert_eq!(key(40.0, Key::RIGHT, false), Some(50.0));
        assert_eq!(key(40.0, Key::LEFT, false), Some(30.0));
        assert_eq!(key(40.0, Key::RIGHT, true), Some(30.0), "right to left");
        assert_eq!(key(40.0, Key::LEFT, true), Some(50.0), "right to left");
        assert_eq!(key(40.0, Key::UP, true), Some(50.0), "up is up");
        assert_eq!(key(40.0, Key::DOWN, false), Some(30.0));
        assert_eq!(key(40.0, Key::PAGE_UP, false), Some(50.0));
        assert_eq!(key(40.0, Key::PAGE_DOWN, false), Some(30.0));
        assert_eq!(key(40.0, Key::HOME, false), Some(0.0));
        assert_eq!(key(40.0, Key::END, false), Some(100.0));
        assert_eq!(key(100.0, Key::UP, false), Some(100.0), "stays inside");
        assert_eq!(key(0.0, Key::PAGE_DOWN, false), Some(0.0));
        assert_eq!(key(40.0, Key::TAB, false), None, "not a slider key");
        // No steps: an arrow moves a hundredth of the range.
        let free = range(0.0, 2.0, 0.0);
        let up = keyed(&free, 1.0, Key::UP, false, tenth(&free)).unwrap();
        assert!((up - 1.02).abs() < 1e-9, "{up}");
    }

    #[test]
    fn a_page_is_a_tenth_of_the_range_on_its_steps_and_at_least_one() {
        assert_eq!(tenth(&range(0.0, 100.0, 10.0)), 10.0);
        assert_eq!(tenth(&range(20.0, 90.0, 5.0)), 5.0, "7 rounds to a step");
        assert_eq!(tenth(&range(0.0, 8.0, 1.0)), 1.0, "0.8 is less than one");
        assert_eq!(tenth(&range(0.0, 1000.0, 1.0)), 100.0);
        assert!((tenth(&range(0.0, 2.0, 0.0)) - 0.2).abs() < 1e-9);
    }
}
