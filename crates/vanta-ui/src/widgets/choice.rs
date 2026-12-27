//! Choices (`02` §7): [`Toggle`] (a switch, 44 × 24: its knob springs
//! across with `m.snap` and stretches 4 DIP while it travels),
//! [`Checkbox`] (off, on or mixed; the check draws itself in) and
//! [`RadioGroup`] (one of a few).
//!
//! WAI-ARIA: Space sets a switch or a check box (Enter does not); the
//! radio buttons of a group are one tab stop, the one chosen, and the
//! arrows move to the next or previous one and choose it, round and round.
//!
//! A label sits after its mark and is part of what the pointer can press;
//! with a label the element is 32 DIP high.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{
    CompositionPathGeometry, CompositionPropertySet, CompositionStrokeCap,
    CompositionStrokeLineJoin, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Matrix3x2, Vector3};

use super::{
    line_set, muted, v2, v3, Access, Base, Checked, Context, Drawing, Handler, Look, Pin, Plate,
    Role, Widget, CLEAR,
};
use crate::icon::{composition_path, Icon, LUCIDE_BOX};
use crate::input::{By, Event, Interactive, Key};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use crate::motion::{Animated, SNAP};
use crate::scene::Scene;
use crate::surface::ui_color;
use crate::text::Style;
use crate::tokens::icon::STROKE;
use crate::tokens::widget::{
    BUTTON_SMALL, KNOB, KNOB_STRETCH, LABEL_GAP, MARK, MARK_GLYPH, RADIO_DOT, TOGGLE,
};
use crate::tokens::{
    radius, text_on, Color, FILL_STRONG, FILL_SUBTLE, LINE_STRONG, TEXT_PRIMARY, TEXT_SECONDARY,
    TEXT_TERTIARY,
};
use crate::ui::tell;
use crate::window::Window;

/// A mark beside its label: the element's size.
fn row_size(cx: &Context, mark: (f32, f32), label: &str) -> Size {
    if label.is_empty() {
        return Size::new(mark.0, mark.1);
    }
    let w = mark.0 + LABEL_GAP + cx.measure(label, Style::BODY);
    Size::new(w, BUTTON_SMALL.max(mark.1))
}

/// The label's colour.
fn label_colour(cx: &Context, enabled: bool) -> Color {
    if enabled {
        cx.colour(TEXT_PRIMARY)
    } else {
        muted(cx)
    }
}

/// Draws a label from `at` (after its mark), in the middle of the height:
/// the text, its colour, and whether it is struck through.
fn label_drawing(
    cx: &Rc<Context>,
    parent: &ContainerVisual,
    size: (f32, f32),
    at: f32,
    text: impl Fn() -> Option<(String, Color, bool)> + 'static,
) -> Result<Drawing> {
    let me = Rc::clone(cx);
    Drawing::new(
        cx,
        parent,
        size,
        Box::new(move |dc, s| match text() {
            Some((t, c, struck)) if !t.is_empty() => line_set(
                &me,
                dc,
                &t,
                Style::BODY,
                if struck {
                    me.para().struck()
                } else {
                    me.para()
                },
                c,
                at,
                s.Height / 2.0,
                (s.Width - at).max(0.0),
                s.Width,
            ),
            _ => Ok(()),
        }),
    )
}

/// A choice's mark: its look off, its look on over it (faded in and out
/// with `m.snap`), and room on top of the "on" look for its glyph.
struct Mark {
    holder: ContainerVisual,
    off: Plate,
    on_layer: ContainerVisual,
    on: Plate,
    fade: Animated,
}

impl Mark {
    fn new(
        cx: &Context,
        parent: &ContainerVisual,
        size: (f32, f32),
        looks: (Look, Look),
    ) -> Result<Self> {
        let holder = cx.ui.compositor().CreateContainerVisual()?;
        holder.SetSize(v2(size.0, size.1))?;
        parent.Children()?.InsertAtTop(&holder)?;
        let off = Plate::new(cx, &holder, looks.0)?;
        let on_layer = cx.container(&holder)?;
        on_layer.SetOpacity(0.0)?;
        let on = Plate::new(cx, &on_layer, looks.1)?;
        Ok(Self {
            fade: Animated::new(cx.motion(), &on_layer.cast()?)?,
            holder,
            off,
            on_layer,
            on,
        })
    }

    fn set_looks(&self, cx: &Context, looks: (Look, Look)) -> Result<()> {
        self.off.set_look(cx, looks.0)?;
        self.on.set_look(cx, looks.1)
    }

    fn set_on(&self, on: bool, animate: bool) -> Result<()> {
        self.fade
            .opacity(if on { 1.0 } else { 0.0 }, animate.then_some(SNAP))
    }

    fn hover(&self, on: bool, animate: bool) -> Result<()> {
        self.off.hover(on, animate)?;
        self.on.hover(on, animate)
    }

    /// At `x` from the start edge of a box `width` wide, in the middle of
    /// `height`.
    fn place(&self, cx: &Context, x: f32, size: (f32, f32), width: f32, height: f32) -> Result<()> {
        let x = cx.x(x, size.0, width);
        self.holder
            .SetOffset(v3(cx.snap(x), cx.snap((height - size.1) / 2.0)))
    }
}

/// An icon drawn by the compositor in a box `size` DIPs square, stroked
/// as every icon is (`02` §6), so that it can draw itself in.
fn glyph(
    cx: &Context,
    icon: Icon,
    size: f32,
    colour: Color,
) -> Result<(ShapeVisual, CompositionPathGeometry)> {
    let c = cx.ui.compositor();
    let geometry = c.CreatePathGeometry()?;
    geometry.SetPath(&composition_path(icon.outline())?)?;
    let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
    let scale = size / LUCIDE_BOX;
    shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
    shape.SetStrokeThickness(STROKE / scale)?;
    shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
    shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
    shape.SetStrokeLineJoin(CompositionStrokeLineJoin::Round)?;
    shape.SetTransformMatrix(Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: 0.0,
        M32: 0.0,
    })?;
    let visual = c.CreateShapeVisual()?;
    visual.SetSize(v2(size, size))?;
    visual.Shapes()?.Append(&shape)?;
    Ok((visual, geometry))
}

fn set_glyph_colour(visual: &ShapeVisual, colour: Color) -> Result<()> {
    let shape = visual.Shapes()?.GetAt(0)?;
    let shape: windows::UI::Composition::CompositionSpriteShape = shape.cast()?;
    let c = visual.Compositor()?;
    shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)
}

// ---------------------------------------------------------------- Toggle

/// A switch (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Toggle(Rc<ToggleInner>);

/// A handle to a switch that does not keep it (see [`Toggle::downgrade`]).
#[derive(Clone)]
pub struct WeakToggle(Weak<ToggleInner>);

impl WeakToggle {
    /// The switch, while its window keeps it.
    pub fn upgrade(&self) -> Option<Toggle> {
        self.0.upgrade().map(Toggle)
    }
}

struct ToggleInner {
    base: Base,
    label: RefCell<String>,
    /// What assistive technology reads when it has no label.
    name: RefCell<String>,
    /// What assistive technology reads after its name (a row's caption).
    description: RefCell<String>,
    on: Cell<bool>,
    shown: RefCell<Option<ToggleShown>>,
    on_change: Handler<bool>,
    /// Tells the end of the latest travel from that of an earlier one.
    generation: Cell<u64>,
    /// The knob is moved by expressions while it travels.
    bound: Cell<bool>,
}

struct ToggleShown {
    track: Mark,
    knob: ContainerVisual,
    knob_off: SpriteVisual,
    knob_on: SpriteVisual,
    knob_fade: Animated,
    /// `p`: from off (0) to on (1); `d`: 1 while it travels towards off.
    props: CompositionPropertySet,
    label: Drawing,
}

/// The knob's inset from the track's edge, and how far it travels.
const INSET: f32 = (TOGGLE.1 - KNOB) / 2.0;
const TRAVEL: f32 = TOGGLE.0 - 2.0 * INSET - KNOB;

impl Toggle {
    /// A switch, off, with `label` after it (empty: none; then name it).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, label: &str) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        let corner = if label.is_empty() {
            TOGGLE.1 / 2.0
        } else {
            radius::SM
        };
        let inner = Rc::new(ToggleInner {
            base: Base::control(cx, node, corner)?,
            label: RefCell::new(label.to_owned()),
            name: RefCell::new(label.to_owned()),
            description: RefCell::default(),
            on: Cell::new(false),
            shown: RefCell::default(),
            on_change: Handler::default(),
            generation: Cell::new(0),
            bound: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        tree.set_kind(
            node,
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                weak.upgrade().map_or(Size::ZERO, |t| {
                    row_size(&t.base.cx, TOGGLE, &t.label.borrow())
                })
            }))),
        );
        Ok(Self(inner))
    }

    /// Starts on.
    pub fn on(self, on: bool) -> Self {
        self.0.on.set(on);
        self
    }

    /// What assistive technology reads (a switch without a label).
    pub fn named(self, name: &str) -> Self {
        *self.0.name.borrow_mut() = name.to_owned();
        self
    }

    /// What assistive technology reads, from now on (a row names the switch
    /// at its end with its title).
    pub fn set_name(&self, name: &str) {
        *self.0.name.borrow_mut() = name.to_owned();
    }

    /// What assistive technology reads after its name, from now on (a row
    /// describes the switch at its end with its caption).
    pub fn set_description(&self, text: &str) {
        *self.0.description.borrow_mut() = text.to_owned();
    }

    pub fn is_on(&self) -> bool {
        self.0.on.get()
    }

    /// A handle that does not keep the switch: for what outlives its
    /// window (a feature whose switch follows it from elsewhere).
    pub fn downgrade(&self) -> WeakToggle {
        WeakToggle(Rc::downgrade(&self.0))
    }

    /// Runs `f` when the user turns it on or off.
    pub fn on_change(&self, f: impl Fn(bool) + 'static) {
        self.0.on_change.set(f);
    }

    /// Turns it on or off (the app's doing: no change is reported).
    pub fn set_on(&self, on: bool) -> Result<()> {
        if self.0.on.replace(on) != on {
            self.0.travel(true)?;
        }
        Ok(())
    }

    /// The user turned it over (a click on its row, too); nothing while it is
    /// greyed.
    pub fn toggle(&self) -> Result<()> {
        if !self.0.base.enabled() {
            return Ok(());
        }
        let on = !self.0.on.get();
        self.0.on.set(on);
        self.0.travel(true)?;
        self.0.on_change.call(on);
        Ok(())
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }

    /// The knob's frame in the track (DIPs), where it is going.
    pub fn knob(&self) -> Option<(f32, f32, f32, f32)> {
        let shown = self.0.shown.borrow();
        let s = shown.as_ref()?;
        let o = s.knob.Offset().ok()?;
        let z = s.knob.Size().ok()?;
        Some((o.X, o.Y, z.X, z.Y))
    }

    /// Whether the knob is moved by its expressions (it travels).
    pub fn travelling(&self) -> bool {
        self.0.bound.get()
    }
}

impl ToggleInner {
    fn looks(&self) -> (Look, Look) {
        let cx = &self.base.cx;
        let corner = TOGGLE.1 / 2.0;
        if self.base.enabled() {
            // Off, the track is edged as a check box is, so that its
            // length shows beside the knob (Windows 11 outlines it too).
            (
                Look::new(
                    corner,
                    cx.colour(FILL_STRONG),
                    Some(cx.colour(TEXT_TERTIARY)),
                ),
                Look::new(corner, cx.accent, None).flat(),
            )
        } else {
            (
                Look::new(corner, cx.colour(FILL_SUBTLE), None),
                Look::new(corner, cx.colour(FILL_STRONG), None),
            )
        }
    }

    fn knob_colours(&self) -> (Color, Color) {
        let cx = &self.base.cx;
        if self.base.enabled() {
            (cx.colour(TEXT_SECONDARY), text_on(cx.accent))
        } else {
            (cx.colour(TEXT_TERTIARY), cx.colour(TEXT_TERTIARY))
        }
    }

    fn restyle(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        s.track.set_looks(cx, self.looks())?;
        s.track.hover(self.base.hovered(), false)?;
        let (off, on) = self.knob_colours();
        let pill = |c: Color| cx.plate(Look::new(KNOB / 2.0, c, None), false);
        s.knob_off.SetBrush(&pill(off)?)?;
        s.knob_on.SetBrush(&pill(on)?)?;
        s.label.repaint()
    }

    /// The knob's frame when it rests off (0) or on (1).
    fn rest(&self, p: f32) -> (f32, f32) {
        let left = INSET + p * TRAVEL;
        let x = if self.base.cx.rtl() {
            TOGGLE.0 - left - KNOB
        } else {
            left
        };
        (x, INSET)
    }

    /// The expressions that move the knob while it travels: (offset,
    /// size).
    fn expressions(&self) -> (String, String) {
        let bump = "(1 - Abs(2 * p.p - 1))";
        let width = format!("({KNOB} + {KNOB_STRETCH} * {bump})");
        let left = format!("({INSET} + p.p * {TRAVEL} - p.d * {KNOB_STRETCH} * {bump})");
        let x = if self.base.cx.rtl() {
            format!("({} - {left} - {width})", TOGGLE.0)
        } else {
            left
        };
        (
            format!("Vector3({x}, {INSET}, 0)"),
            format!("Vector2({width}, {KNOB})"),
        )
    }

    /// The knob goes to where `on` puts it: with `m.snap` when `animate`
    /// and motion is not reduced, else at once.
    fn travel(self: &Rc<Self>, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let motion = cx.motion();
        let on = self.on.get();
        let target = if on { 1.0 } else { 0.0 };
        s.track.set_on(on, animate)?;
        s.knob_fade.opacity(target, animate.then_some(SNAP))?;
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        if !animate || motion.reduced() {
            s.props.StopAnimation(&HSTRING::from("p"))?;
            s.props.StopAnimation(&HSTRING::from("d"))?;
            s.props.InsertScalar(&HSTRING::from("p"), target)?;
            s.props.InsertScalar(&HSTRING::from("d"), 1.0 - target)?;
            return self.land(s);
        }
        if !self.bound.replace(true) {
            let (offset, size) = self.expressions();
            let props = s.props.cast()?;
            let o = motion.expression(&offset, &[("p", &props)])?;
            let z = motion.expression(&size, &[("p", &props)])?;
            s.knob.StartAnimation(&HSTRING::from("Offset"), &o)?;
            s.knob.StartAnimation(&HSTRING::from("Size"), &z)?;
            motion.expression_started();
        }
        let p = motion.spring(SNAP, None, target)?;
        let d = motion.spring(SNAP, None, 1.0 - target)?;
        let props = s.props.clone();
        let me: Weak<ToggleInner> = Rc::downgrade(self);
        motion.batch(
            move || {
                props.StartAnimation(&HSTRING::from("p"), &p)?;
                props.StartAnimation(&HSTRING::from("d"), &d)
            },
            move || {
                if let Some(me) = me.upgrade() {
                    if me.generation.get() == generation {
                        if let Some(s) = me.shown.borrow().as_ref() {
                            tell(me.land(s));
                        }
                    }
                }
            },
        )
    }

    /// The knob rests where it went: plain values, nothing bound.
    fn land(&self, s: &ToggleShown) -> Result<()> {
        if self.bound.replace(false) {
            s.knob.StopAnimation(&HSTRING::from("Offset"))?;
            s.knob.StopAnimation(&HSTRING::from("Size"))?;
            self.base.cx.motion().expression_ended();
        }
        let (x, y) = self.rest(if self.on.get() { 1.0 } else { 0.0 });
        s.knob.SetOffset(v3(x, y))?;
        s.knob.SetSize(v2(KNOB, KNOB))
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        s.track.place(cx, 0.0, TOGGLE, w, h)?;
        s.label.resize(cx, (w, h))
    }
}

impl Widget for Toggle {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let c = cx.ui.compositor();
        let track = Mark::new(&cx, &me.base.root, TOGGLE, me.looks())?;
        let knob = c.CreateContainerVisual()?;
        track.holder.Children()?.InsertAtTop(&knob)?;
        let (off, on) = me.knob_colours();
        let pill = |colour: Color| cx.plate(Look::new(KNOB / 2.0, colour, None), false);
        let knob_off = cx.layer(&knob, &pill(off)?)?;
        let knob_on = cx.layer(&knob, &pill(on)?)?;
        knob_on.SetOpacity(0.0)?;
        let props = c.CreatePropertySet()?;
        props.InsertScalar(&HSTRING::from("p"), 0.0)?;
        props.InsertScalar(&HSTRING::from("d"), 1.0)?;
        let weak = Rc::downgrade(me);
        let label = label_drawing(
            &cx,
            &me.base.root,
            me.base.size(),
            TOGGLE.0 + LABEL_GAP,
            move || {
                weak.upgrade().map(|t| {
                    (
                        t.label.borrow().clone(),
                        label_colour(&t.base.cx, t.base.enabled()),
                        false,
                    )
                })
            },
        )?;
        *me.shown.borrow_mut() = Some(ToggleShown {
            track,
            knob_fade: Animated::new(cx.motion(), &knob_on.cast()?)?,
            knob,
            knob_off,
            knob_on,
            props,
            label,
        });
        me.travel(false)?;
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
                enter: false,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.track.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, _) if n == me.base.node => {
                self.toggle()?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Switch, me.name.borrow().clone());
        a.description = me.description.borrow().clone();
        a.enabled = me.base.enabled();
        a.checked = Some(if me.on.get() {
            Checked::On
        } else {
            Checked::Off
        });
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.track.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

// -------------------------------------------------------------- Checkbox

/// A check box (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Checkbox(Rc<CheckInner>);

struct CheckInner {
    base: Base,
    label: RefCell<String>,
    name: RefCell<String>,
    /// What it is said to be about, after its name (a row's caption).
    description: RefCell<String>,
    state: Cell<Checked>,
    /// Its label struck through and quieter (a to-do that is done).
    struck: Cell<bool>,
    shown: RefCell<Option<CheckShown>>,
    on_change: Handler<Checked>,
}

struct CheckShown {
    mark: Mark,
    check: (ShapeVisual, CompositionPathGeometry),
    dash: ShapeVisual,
    label: Drawing,
}

impl Checkbox {
    /// A check box, off, with `label` after it (empty: none; then name
    /// it).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, label: &str) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        let corner = if label.is_empty() {
            radius::XS
        } else {
            radius::SM
        };
        let inner = Rc::new(CheckInner {
            base: Base::control(cx, node, corner)?,
            label: RefCell::new(label.to_owned()),
            name: RefCell::new(label.to_owned()),
            description: RefCell::default(),
            state: Cell::new(Checked::Off),
            struck: Cell::new(false),
            shown: RefCell::default(),
            on_change: Handler::default(),
        });
        let weak = Rc::downgrade(&inner);
        tree.set_kind(
            node,
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                weak.upgrade().map_or(Size::ZERO, |c| {
                    row_size(&c.base.cx, (MARK, MARK), &c.label.borrow())
                })
            }))),
        );
        Ok(Self(inner))
    }

    pub fn checked(self, state: Checked) -> Self {
        self.0.state.set(state);
        self
    }

    /// Its label struck through and quieter (a to-do that is done).
    pub fn struck(self, on: bool) -> Self {
        self.0.struck.set(on);
        self
    }

    /// Strikes its label through, or not.
    pub fn set_struck(&self, on: bool) -> Result<()> {
        if self.0.struck.replace(on) != on {
            if let Some(s) = self.0.shown.borrow().as_ref() {
                s.label.repaint()?;
            }
        }
        Ok(())
    }

    pub fn named(self, name: &str) -> Self {
        *self.0.name.borrow_mut() = name.to_owned();
        self
    }

    /// Said after its name: what the row it ends says under its title.
    pub fn describe(self, description: &str) -> Self {
        *self.0.description.borrow_mut() = description.to_owned();
        self
    }

    pub fn state(&self) -> Checked {
        self.0.state.get()
    }

    pub fn on_change(&self, f: impl Fn(Checked) + 'static) {
        self.0.on_change.set(f);
    }

    /// Sets it (the app's doing: no change is reported).
    pub fn set_state(&self, state: Checked) -> Result<()> {
        let before = self.0.state.replace(state);
        if before != state {
            self.0.show_state(before, true)?;
        }
        Ok(())
    }

    /// The user pressed it: off or mixed turn on, on turns off.
    pub fn toggle(&self) -> Result<()> {
        let next = match self.0.state.get() {
            Checked::On => Checked::Off,
            Checked::Off | Checked::Mixed => Checked::On,
        };
        let before = self.0.state.replace(next);
        self.0.show_state(before, true)?;
        self.0.on_change.call(next);
        Ok(())
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }

    /// How much of the check is drawn (0 to 1), where it is going.
    pub fn drawn(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.check.1.TrimEnd().ok())
            .unwrap_or(0.0)
    }
}

impl CheckInner {
    fn looks(&self) -> (Look, Look) {
        let cx = &self.base.cx;
        let corner = radius::XS;
        if self.base.enabled() {
            (
                Look::new(corner, CLEAR, Some(cx.colour(TEXT_TERTIARY))),
                Look::new(corner, cx.accent, None).flat(),
            )
        } else {
            (
                Look::new(corner, CLEAR, Some(cx.colour(LINE_STRONG))),
                Look::new(corner, cx.colour(FILL_STRONG), None),
            )
        }
    }

    fn glyph_colour(&self) -> Color {
        let cx = &self.base.cx;
        if self.base.enabled() {
            text_on(cx.accent)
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
        s.mark.set_looks(cx, self.looks())?;
        s.mark.hover(self.base.hovered(), false)?;
        set_glyph_colour(&s.check.0, self.glyph_colour())?;
        set_glyph_colour(&s.dash, self.glyph_colour())?;
        s.label.repaint()
    }

    /// Shows its state, coming from `before`: on, the check draws itself
    /// in with `m.snap` (at once with reduced motion or not `animate`).
    fn show_state(&self, before: Checked, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let state = self.state.get();
        s.mark.set_on(state != Checked::Off, animate)?;
        s.check.0.SetIsVisible(state != Checked::Mixed)?;
        s.dash.SetIsVisible(state == Checked::Mixed)?;
        let motion = self.base.cx.motion();
        let trim = HSTRING::from("TrimEnd");
        let geometry = &s.check.1;
        if state == Checked::On && before != Checked::On && animate && !motion.reduced() {
            let draw_in = motion.spring(SNAP, Some(0.0), 1.0)?;
            let g = geometry.clone();
            return motion.batch(move || g.StartAnimation(&trim, &draw_in), || {});
        }
        geometry.StopAnimation(&trim)?;
        geometry.SetTrimEnd(1.0)
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        s.mark.place(cx, 0.0, (MARK, MARK), w, h)?;
        s.label.resize(cx, (w, h))
    }
}

impl Widget for Checkbox {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let mark = Mark::new(&cx, &me.base.root, (MARK, MARK), me.looks())?;
        let inset = (MARK - MARK_GLYPH) / 2.0;
        let check = glyph(&cx, Icon::Check, MARK_GLYPH, me.glyph_colour())?;
        let (dash, _) = glyph(&cx, Icon::Minus, MARK_GLYPH, me.glyph_colour())?;
        for g in [&check.0, &dash] {
            g.SetOffset(v3(inset, inset))?;
            mark.on_layer.Children()?.InsertAtTop(g)?;
        }
        let weak = Rc::downgrade(me);
        let label = label_drawing(
            &cx,
            &me.base.root,
            me.base.size(),
            MARK + LABEL_GAP,
            move || {
                weak.upgrade().map(|c| {
                    let struck = c.struck.get();
                    let colour = if struck && c.base.enabled() {
                        c.base.cx.colour(TEXT_SECONDARY)
                    } else {
                        label_colour(&c.base.cx, c.base.enabled())
                    };
                    (c.label.borrow().clone(), colour, struck)
                })
            },
        )?;
        *me.shown.borrow_mut() = Some(CheckShown {
            mark,
            check,
            dash,
            label,
        });
        me.show_state(me.state.get(), false)?;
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
                enter: false,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.mark.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, _) if n == me.base.node => {
                self.toggle()?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::CheckBox, me.name.borrow().clone());
        a.description = me.description.borrow().clone();
        a.enabled = me.base.enabled();
        a.checked = Some(me.state.get());
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.mark.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------ RadioGroup

/// Radio buttons, one above another, one of them chosen (see the module).
/// Cloning gives another handle to the same group.
#[derive(Clone)]
pub struct RadioGroup(Rc<GroupInner>);

struct GroupInner {
    cx: Rc<Context>,
    node: NodeId,
    name: String,
    radios: Vec<Radio>,
    selected: Cell<Option<usize>>,
    on_change: Handler<usize>,
}

struct Radio {
    base: Base,
    label: String,
    shown: RefCell<Option<RadioShown>>,
}

struct RadioShown {
    mark: Mark,
    dot: Animated,
    label: Drawing,
}

impl RadioGroup {
    /// A group named `name` of a radio button for each of `options`,
    /// `selected` chosen.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        options: &[&str],
        selected: Option<usize>,
    ) -> Result<Self> {
        let node = tree.add(Kind::Stack(Stack::column()), Props::default());
        let mut radios = Vec::new();
        for &label in options {
            let size = row_size(cx, (MARK, MARK), label);
            let leaf = tree.add(Kind::Leaf(Leaf::Fixed(size)), Props::default());
            tree.append(node, leaf);
            radios.push(Radio {
                base: Base::new(cx, leaf, radius::SM)?,
                label: label.to_owned(),
                shown: RefCell::default(),
            });
        }
        Ok(Self(Rc::new(GroupInner {
            cx: Rc::clone(cx),
            node,
            name: name.to_owned(),
            radios,
            selected: Cell::new(selected),
            on_change: Handler::default(),
        })))
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// The radio buttons' nodes, in order.
    pub fn radios(&self) -> Vec<NodeId> {
        self.0.radios.iter().map(|r| r.base.node).collect()
    }

    pub fn on_change(&self, f: impl Fn(usize) + 'static) {
        self.0.on_change.set(f);
    }

    /// Chooses option `i` (the app's doing: no change is reported).
    pub fn select(&self, i: usize) -> Result<()> {
        self.0.choose(i, true, false)
    }

    /// Enables or disables option `i`.
    pub fn set_enabled(&self, i: usize, on: bool) -> Result<()> {
        if let Some(r) = self.0.radios.get(i) {
            if r.base.set_enabled(on)? {
                self.0.restyle(i)?;
            }
        }
        Ok(())
    }

    /// Pins a state on option `i`.
    pub fn pin_one(&self, i: usize, pin: Option<Pin>) -> Result<()> {
        if let Some(r) = self.0.radios.get(i) {
            r.base.set_pin(pin)?;
            if let Some(s) = r.shown.borrow().as_ref() {
                s.mark.hover(r.base.hovered(), false)?;
            }
        }
        Ok(())
    }
}

impl GroupInner {
    fn looks(&self, enabled: bool) -> (Look, Look) {
        let cx = &self.cx;
        let corner = MARK / 2.0;
        if enabled {
            (
                Look::new(corner, CLEAR, Some(cx.colour(TEXT_TERTIARY))),
                Look::new(corner, cx.accent, None).flat(),
            )
        } else {
            (
                Look::new(corner, CLEAR, Some(cx.colour(LINE_STRONG))),
                Look::new(corner, cx.colour(FILL_STRONG), None),
            )
        }
    }

    fn dot_colour(&self, enabled: bool) -> Color {
        if enabled {
            text_on(self.cx.accent)
        } else {
            muted(&self.cx)
        }
    }

    fn restyle(&self, i: usize) -> Result<()> {
        let r = &self.radios[i];
        let shown = r.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let enabled = r.base.enabled();
        s.mark.set_looks(&self.cx, self.looks(enabled))?;
        let dot = self.cx.plate(
            Look::new(RADIO_DOT / 2.0, self.dot_colour(enabled), None),
            false,
        )?;
        let sprite: SpriteVisual = s.dot.visual().cast()?;
        sprite.SetBrush(&dot)?;
        s.label.repaint()
    }

    /// The radio button that takes Tab: the one chosen, else the first one
    /// enabled.
    fn stop(&self) -> Option<usize> {
        self.selected
            .get()
            .filter(|&i| self.radios[i].base.enabled())
            .or_else(|| self.radios.iter().position(|r| r.base.enabled()))
    }

    /// Option `i` is chosen; `animate` its dot; `report` it to the app.
    fn choose(&self, i: usize, animate: bool, report: bool) -> Result<()> {
        if i >= self.radios.len() {
            return Ok(());
        }
        let before = self.selected.replace(Some(i));
        for (k, r) in self.radios.iter().enumerate() {
            if let Some(s) = r.shown.borrow().as_ref() {
                let on = k == i;
                s.mark.set_on(on, animate)?;
                let size = if on { 1.0 } else { 0.0 };
                let spring = (animate && !self.cx.motion().reduced()).then_some(SNAP);
                s.dot.scale(
                    Vector3 {
                        X: size,
                        Y: size,
                        Z: 1.0,
                    },
                    spring,
                )?;
            }
        }
        if before != Some(i) {
            self.cx.remap();
            if report {
                self.on_change.call(i);
            }
        }
        Ok(())
    }

    fn index(&self, node: NodeId) -> Option<usize> {
        self.radios.iter().position(|r| r.base.node == node)
    }

    /// The next enabled option from `i`, `step` (±1) at a time, round.
    fn next(&self, i: usize, step: isize) -> usize {
        let n = self.radios.len() as isize;
        let mut k = i as isize;
        for _ in 0..n {
            k = (k + step).rem_euclid(n);
            if self.radios[k as usize].base.enabled() {
                return k as usize;
            }
        }
        i
    }
}

impl Widget for RadioGroup {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let g = &self.0;
        let cx = &g.cx;
        for (i, r) in g.radios.iter().enumerate() {
            r.base.show(tree, scene)?;
            let enabled = r.base.enabled();
            let mark = Mark::new(cx, &r.base.root, (MARK, MARK), g.looks(enabled))?;
            let dot_brush = cx.plate(
                Look::new(RADIO_DOT / 2.0, g.dot_colour(enabled), None),
                false,
            )?;
            let dot = cx.sprite(&mark.on_layer, &dot_brush, (RADIO_DOT, RADIO_DOT))?;
            let at = (MARK - RADIO_DOT) / 2.0;
            dot.SetOffset(v3(at, at))?;
            dot.SetCenterPoint(Vector3 {
                X: RADIO_DOT / 2.0,
                Y: RADIO_DOT / 2.0,
                Z: 0.0,
            })?;
            dot.SetScale(Vector3 {
                X: 0.0,
                Y: 0.0,
                Z: 1.0,
            })?;
            let label_text = r.label.clone();
            let weak = Rc::downgrade(&self.0);
            let label = label_drawing(
                cx,
                &r.base.root,
                r.base.size(),
                MARK + LABEL_GAP,
                move || {
                    weak.upgrade().map(|g| {
                        (
                            label_text.clone(),
                            label_colour(&g.cx, g.radios[i].base.enabled()),
                            false,
                        )
                    })
                },
            )?;
            let shown = RadioShown {
                mark,
                dot: Animated::new(cx.motion(), &dot.cast()?)?,
                label,
            };
            shown
                .mark
                .place(cx, 0.0, (MARK, MARK), r.base.size().0, r.base.size().1)?;
            *r.shown.borrow_mut() = Some(shown);
        }
        if let Some(i) = g.selected.get() {
            g.choose(i, false, false)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let cx = &self.0.cx;
        for r in &self.0.radios {
            r.base.place(tree)?;
            if let Some(s) = r.shown.borrow().as_ref() {
                let (w, h) = r.base.size();
                s.mark.place(cx, 0.0, (MARK, MARK), w, h)?;
                s.label.resize(cx, (w, h))?;
            }
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let stop = self.0.stop();
        for (i, r) in self.0.radios.iter().enumerate() {
            map.insert(
                r.base.node,
                Interactive {
                    focusable: Some(i) == stop,
                    group: Some(self.0.node),
                    enter: false,
                    ..r.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let g = &self.0;
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Invoke(n, _)
            | Event::Focus(n, _)
            | Event::Key(Some(n), _) => n,
            _ => return Ok(false),
        };
        let Some(i) = g.index(node) else {
            return Ok(false);
        };
        let r = &g.radios[i];
        if !r.base.enabled() {
            return Ok(true);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = r.shown.borrow().as_ref() {
                s.mark.hover(on, true)?;
            }
            Ok(())
        };
        if r.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(_, by) => {
                g.choose(i, true, true)?;
                // Clicked, it takes the focus (it was not a tab stop), its
                // ring hidden.
                if by == By::Pointer {
                    window.focus(Some(r.base.node), Some(false));
                }
            }
            Event::Key(_, chord) if chord.mods == crate::input::Mods::NONE => {
                let rtl = g.cx.rtl();
                let step = match chord.key {
                    Key::UP => -1,
                    Key::DOWN => 1,
                    Key::LEFT => {
                        if rtl {
                            1
                        } else {
                            -1
                        }
                    }
                    Key::RIGHT => {
                        if rtl {
                            -1
                        } else {
                            1
                        }
                    }
                    _ => return Ok(false),
                };
                let k = g.next(i, step);
                g.choose(k, true, true)?;
                window.focus(Some(g.radios[k].base.node), Some(true));
            }
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let g = &self.0;
        out.push(Access::new(g.node, Role::RadioGroup, g.name.clone()));
        for (i, r) in g.radios.iter().enumerate() {
            let mut a = Access::new(r.base.node, Role::RadioButton, r.label.clone());
            a.enabled = r.base.enabled();
            a.selected = Some(g.selected.get() == Some(i));
            out.push(a);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        for i in 0..self.0.radios.len() {
            self.pin_one(i, pin)?;
        }
        Ok(())
    }
}
