//! Waiting (`02` §7): [`ProgressBar`] and [`ProgressRing`] (a share done,
//! or busy for an unknown time), [`Spinner`] (the dot globe and the arc
//! rings of oxyn.space; it shows only once a wait has lasted 400 ms) and
//! [`Skeleton`] (where content is coming).
//!
//! A share that changes moves there with `m.move`. What waits for an
//! unknown time moves without end; with reduced motion it stays where it
//! is and only its opacity breathes, as skeletons always do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::TimeSpan;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionContainerShape, CompositionEllipseGeometry,
    CompositionObject, CompositionPropertySet, CompositionSpriteShape, CompositionStrokeCap,
    ContainerVisual, ShapeVisual, SpriteVisual, Visual,
};
use windows_numerics::{Matrix3x2, Vector3};

use super::{v2, v3, Access, Context, Look, Range, Role, Widget};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::motion::{Animated, MOVE, SNAP};
use crate::scene::Scene;
use crate::surface::ui_color;
use crate::tokens::icon::STROKE;
use crate::tokens::widget::{
    PROGRESS, RING_STROKE, SLIDER_WIDTH, SPIN, SPINNER_DELAY, SWEEP, WAIT_DIM, WAIT_PULSE,
};
use crate::tokens::{status, Color, DANGER, FILL_STRONG, TEXT_PRIMARY};
use crate::ui::tell;

fn name(s: &str) -> HSTRING {
    HSTRING::from(s)
}

fn period(seconds: f32) -> TimeSpan {
    Duration::from_secs_f32(seconds).into()
}

/// Starts `property` of `object` going from `from` to `to` in `seconds`,
/// evenly and without end.
fn forever(
    object: &CompositionObject,
    property: &str,
    from: f32,
    to: f32,
    seconds: f32,
) -> Result<()> {
    let c = object.Compositor()?;
    let linear = c.CreateLinearEasingFunction()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrameWithEasingFunction(0.0, from, &linear)?;
    a.InsertKeyFrameWithEasingFunction(1.0, to, &linear)?;
    a.SetDuration(period(seconds))?;
    a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    crate::motion::start_endless(object, property, &a.cast()?)
}

/// With reduced motion: `visual`'s opacity fades to [`WAIT_DIM`] and back
/// without end.
fn breathe(visual: &Visual) -> Result<()> {
    let c = visual.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, 1.0)?;
    a.InsertKeyFrame(0.5, WAIT_DIM)?;
    a.InsertKeyFrame(1.0, 1.0)?;
    a.SetDuration(period(WAIT_PULSE))?;
    a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
    crate::motion::start_endless(&visual.cast()?, "Opacity", &a.cast()?)
}

/// A node that shows without taking input.
struct Holder {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
}

impl Holder {
    fn new(cx: &Rc<Context>, node: NodeId) -> Result<Self> {
        Ok(Self {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
        })
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<(f32, f32)> {
        scene.show(tree, self.node, &self.root)?;
        let r = tree.frame(self.node);
        Ok((r.w, r.h))
    }
}

// ----------------------------------------------------------- ProgressBar

/// A bar (see the module): a share done, or busy (none).
#[derive(Clone)]
pub struct ProgressBar(Rc<BarInner>);

struct BarInner {
    holder: Holder,
    name: String,
    value: Cell<Option<f64>>,
    shown: RefCell<Option<BarShown>>,
}

struct BarShown {
    clip: ContainerVisual,
    fill: Animated,
    sprite: SpriteVisual,
}

impl ProgressBar {
    /// A bar named `name` showing `value` (0 to 1; none: busy).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, value: Option<f64>) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(SLIDER_WIDTH, PROGRESS))),
            Props::default(),
        );
        Ok(Self(Rc::new(BarInner {
            holder: Holder::new(cx, node)?,
            name: name.to_owned(),
            value: Cell::new(value.map(|v| v.clamp(0.0, 1.0))),
            shown: RefCell::default(),
        })))
    }

    pub fn width(self, tree: &mut Tree, w: f32) -> Self {
        tree.set_kind(
            self.0.holder.node,
            Kind::Leaf(Leaf::Fixed(Size::new(w, PROGRESS))),
        );
        self
    }

    pub fn value(&self) -> Option<f64> {
        self.0.value.get()
    }

    /// Shows `value` (none: busy); a share moves there with `m.move`.
    pub fn set_value(&self, value: Option<f64>) -> Result<()> {
        let value = value.map(|v| v.clamp(0.0, 1.0));
        let was = self.0.value.replace(value);
        if was.is_none() != value.is_none() {
            self.0.restart()
        } else {
            self.0.arrange(true)
        }
    }

    /// Where the share's part ends, from the start edge (DIPs).
    pub fn filled(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map_or(0.0, |s| s.fill.target(crate::motion::Prop::Size)[0])
    }
}

impl BarInner {
    fn size(&self, tree_frame: Option<(f32, f32)>) -> (f32, f32) {
        tree_frame.unwrap_or_else(|| {
            let s = self.shown.borrow();
            s.as_ref()
                .and_then(|s| s.clip.Size().ok())
                .map_or((0.0, 0.0), |v| (v.X, v.Y))
        })
    }

    /// The share's part where `value` puts it.
    fn arrange(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let Some(v) = self.value.get() else {
            return Ok(());
        };
        let cx = &self.holder.cx;
        let (w, h) = self.size(None);
        // At least round at both ends, once anything is done.
        let fw = if v > 0.0 { (w * v as f32).max(h) } else { 0.0 };
        // Without motion it would fade in anew at every value.
        let spring = (animate && !cx.motion().reduced()).then_some(MOVE);
        s.fill.size(v2(fw, h), spring)?;
        s.fill.offset(v3(cx.x(0.0, fw, w), 0.0), spring)
    }

    /// Starts showing a share or being busy.
    fn restart(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.holder.cx;
        s.sprite.StopAnimation(&name("Offset.X"))?;
        s.sprite.StopAnimation(&name("Opacity"))?;
        s.sprite.SetOpacity(1.0)?;
        if self.value.get().is_some() {
            drop(shown);
            return self.arrange(false);
        }
        let (w, h) = self.size(None);
        // A third of the bar crosses it.
        let part = (w / 3.0).round();
        s.fill.size(v2(part, h), None)?;
        if cx.motion().reduced() {
            s.fill.offset(v3((w - part) / 2.0, 0.0), None)?;
            return breathe(&s.sprite.cast()?);
        }
        let (from, to) = if cx.rtl() { (w, -part) } else { (-part, w) };
        s.fill.offset(v3(from, 0.0), None)?;
        forever(&s.sprite.cast()?, "Offset.X", from, to, SWEEP)
    }
}

impl Widget for ProgressBar {
    fn node(&self) -> NodeId {
        self.0.holder.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.holder.cx);
        let (w, h) = me.holder.show(tree, scene)?;
        let track = Look::new(PROGRESS / 2.0, cx.colour(FILL_STRONG), None);
        cx.layer(&me.holder.root, &cx.plate(track, false)?)?;
        let clip = cx.container(&me.holder.root)?;
        // The bar's own size, not the parent's added to it: the part that
        // crosses is cut at both ends.
        clip.SetRelativeSizeAdjustment(v2(0.0, 0.0))?;
        clip.SetSize(v2(w, h))?;
        clip.SetClip(&cx.ui.compositor().CreateInsetClip()?)?;
        let fill = Look::new(PROGRESS / 2.0, cx.accent, None);
        let sprite = cx.sprite(&clip, &cx.plate(fill, false)?, (0.0, h))?;
        *me.shown.borrow_mut() = Some(BarShown {
            fill: Animated::new(cx.motion(), &sprite.cast()?)?,
            clip,
            sprite,
        });
        me.restart()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.0.holder.node);
        let resized = match self.0.shown.borrow().as_ref() {
            Some(s) => {
                let before = s.clip.Size()?;
                s.clip.SetSize(v2(r.w, r.h))?;
                before.X != r.w
            }
            None => false,
        };
        if resized {
            self.0.restart()?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.holder.node, Role::ProgressBar, me.name.clone());
        a.range = me.value.get().map(|v| Range {
            min: 0.0,
            max: 1.0,
            value: v,
            step: 0.0,
        });
        a.value = me.value.get().map(|v| format!("{} %", (v * 100.0).round()));
        out.push(a);
    }
}

// ---------------------------------------------------------- ProgressRing

/// A ring (see the module): a share done, or busy (none). It fills
/// clockwise from the top (right to left: anticlockwise).
#[derive(Clone)]
pub struct ProgressRing(Rc<RingInner>);

struct RingInner {
    holder: Holder,
    name: String,
    size: f32,
    value: Cell<Option<f64>>,
    failed: Cell<bool>,
    shown: RefCell<Option<RingShown>>,
}

struct RingShown {
    visual: ShapeVisual,
    arc: CompositionEllipseGeometry,
}

impl ProgressRing {
    /// A ring `size` DIPs across, named `name`, showing `value`.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        size: f32,
        value: Option<f64>,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(size, size))),
            Props::default(),
        );
        Ok(Self(Rc::new(RingInner {
            holder: Holder::new(cx, node)?,
            name: name.to_owned(),
            size,
            value: Cell::new(value.map(|v| v.clamp(0.0, 1.0))),
            failed: Cell::new(false),
            shown: RefCell::default(),
        })))
    }

    /// The work stopped where the ring is: it is drawn in the colour of
    /// what went wrong. Before it is shown.
    pub fn failed(self) -> Self {
        self.0.failed.set(true);
        self
    }

    pub fn value(&self) -> Option<f64> {
        self.0.value.get()
    }

    pub fn set_value(&self, value: Option<f64>) -> Result<()> {
        let value = value.map(|v| v.clamp(0.0, 1.0));
        let was = self.0.value.replace(value);
        if was.is_none() != value.is_none() {
            self.0.restart()
        } else {
            self.0.fill(true)
        }
    }

    /// How much of the ring is drawn (0 to 1), where it is going.
    pub fn drawn(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.arc.TrimEnd().ok())
            .unwrap_or(0.0)
    }
}

impl RingInner {
    fn fill(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let (Some(s), Some(v)) = (shown.as_ref(), self.value.get()) else {
            return Ok(());
        };
        let motion = self.holder.cx.motion();
        let trim = name("TrimEnd");
        if animate && !motion.reduced() {
            let to = motion.spring(MOVE, None, v as f32)?;
            let arc = s.arc.clone();
            return motion.batch(move || arc.StartAnimation(&trim, &to), || {});
        }
        s.arc.StopAnimation(&trim)?;
        s.arc.SetTrimEnd(v as f32)
    }

    fn restart(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.holder.cx;
        s.visual.StopAnimation(&name("RotationAngleInDegrees"))?;
        s.visual.StopAnimation(&name("Opacity"))?;
        s.visual.SetRotationAngleInDegrees(0.0)?;
        s.visual.SetOpacity(1.0)?;
        if self.value.get().is_some() {
            drop(shown);
            return self.fill(false);
        }
        // A quarter of the ring goes round.
        s.arc.SetTrimEnd(0.25)?;
        if cx.motion().reduced() {
            return breathe(&s.visual.cast()?);
        }
        let turn = if cx.rtl() { -360.0 } else { 360.0 };
        forever(
            &s.visual.cast()?,
            "RotationAngleInDegrees",
            0.0,
            turn,
            SPIN / 2.0,
        )
    }
}

/// A circle of `radius` stroked with `colour`, `thickness` wide, round at
/// its ends; its middle at `centre`.
fn circle(
    cx: &Context,
    centre: f32,
    radius: f32,
    colour: Color,
    thickness: f32,
) -> Result<(CompositionSpriteShape, CompositionEllipseGeometry)> {
    let c = cx.ui.compositor();
    let geometry = c.CreateEllipseGeometry()?;
    geometry.SetCenter(v2(centre, centre))?;
    geometry.SetRadius(v2(radius, radius))?;
    let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
    shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
    shape.SetStrokeThickness(thickness)?;
    shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
    shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
    Ok((shape, geometry))
}

/// A circle starts at the top and goes clockwise, as the compositor draws
/// an ellipse (as a rounded rectangle starts at its top-left corner);
/// right to left it is mirrored about `centre`, and goes anticlockwise.
fn from_top(shape: &CompositionSpriteShape, centre: f32, rtl: bool) -> Result<()> {
    if !rtl {
        return Ok(());
    }
    shape.SetTransformMatrix(Matrix3x2 {
        M11: -1.0,
        M12: 0.0,
        M21: 0.0,
        M22: 1.0,
        M31: 2.0 * centre,
        M32: 0.0,
    })
}

impl Widget for ProgressRing {
    fn node(&self) -> NodeId {
        self.0.holder.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.holder.cx);
        me.holder.show(tree, scene)?;
        let c = cx.ui.compositor();
        let visual = c.CreateShapeVisual()?;
        let size = me.size;
        visual.SetSize(v2(size, size))?;
        visual.SetCenterPoint(Vector3 {
            X: size / 2.0,
            Y: size / 2.0,
            Z: 0.0,
        })?;
        let r = (size - RING_STROKE) / 2.0;
        let (track, _) = circle(&cx, size / 2.0, r, cx.colour(FILL_STRONG), RING_STROKE)?;
        let colour = if me.failed.get() {
            status(DANGER, cx.theme)
        } else {
            cx.accent
        };
        let (arc_shape, arc) = circle(&cx, size / 2.0, r, colour, RING_STROKE)?;
        arc.SetTrimEnd(0.0)?;
        from_top(&arc_shape, size / 2.0, cx.rtl())?;
        visual.Shapes()?.Append(&track)?;
        visual.Shapes()?.Append(&arc_shape)?;
        me.holder.root.Children()?.InsertAtTop(&visual)?;
        *me.shown.borrow_mut() = Some(RingShown { visual, arc });
        me.restart()
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.holder.node, Role::ProgressBar, me.name.clone());
        a.range = me.value.get().map(|v| Range {
            min: 0.0,
            max: 1.0,
            value: v,
            step: 0.0,
        });
        a.value = me.value.get().map(|v| format!("{} %", (v * 100.0).round()));
        out.push(a);
    }
}

// --------------------------------------------------------------- Spinner

/// How a spinner looks (after oxyn.space).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spin {
    /// Dots on a turning globe, brighter in front.
    Globe,
    /// Rings of arcs turning, each its own way.
    Arcs,
}

/// A spinner (see the module): [`Spinner::start`] it when a wait begins;
/// it shows once the wait has lasted 400 ms.
#[derive(Clone)]
pub struct Spinner(Rc<SpinnerInner>);

struct SpinnerInner {
    holder: Holder,
    name: String,
    spin: Spin,
    size: f32,
    /// Shown from the start (the Gallery's examples).
    at_once: Cell<bool>,
    waiting: Cell<bool>,
    /// The wait has lasted long enough to show.
    due: Cell<bool>,
    generation: Cell<u64>,
    shown: RefCell<Option<SpinShown>>,
}

struct SpinShown {
    visual: ContainerVisual,
    fade: Animated,
    /// The globe's turn (`a`, radians).
    props: Option<CompositionPropertySet>,
    /// The arc rings, each turning.
    rings: Vec<CompositionContainerShape>,
}

impl Spinner {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        spin: Spin,
        size: f32,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(size, size))),
            Props::default(),
        );
        Ok(Self(Rc::new(SpinnerInner {
            holder: Holder::new(cx, node)?,
            name: name.to_owned(),
            spin,
            size,
            at_once: Cell::new(false),
            waiting: Cell::new(false),
            due: Cell::new(false),
            generation: Cell::new(0),
            shown: RefCell::default(),
        })))
    }

    /// Shown from the start, without waiting.
    pub fn at_once(self) -> Self {
        self.0.at_once.set(true);
        self.0.waiting.set(true);
        self
    }

    /// A wait begins: it shows if the wait lasts [`SPINNER_DELAY`].
    pub fn start(&self) -> Result<()> {
        if self.0.waiting.replace(true) {
            return Ok(());
        }
        let generation = self.0.generation.get() + 1;
        self.0.generation.set(generation);
        self.0.due.set(false);
        let me = Rc::downgrade(&self.0);
        self.0
            .holder
            .cx
            .ui
            .after(Duration::from_secs_f32(SPINNER_DELAY), move || {
                if let Some(me) = me.upgrade() {
                    if me.waiting.get() && me.generation.get() == generation {
                        // Its page may be shown only later.
                        me.due.set(true);
                        tell(me.appear(true));
                    }
                }
            })
    }

    /// The wait is over: it goes (it never showed if the wait was short).
    pub fn stop(&self) -> Result<()> {
        if !self.0.waiting.replace(false) {
            return Ok(());
        }
        self.0.generation.set(self.0.generation.get() + 1);
        self.0.appear(false)
    }

    /// Whether it shows (or is fading in).
    pub fn showing(&self) -> bool {
        self.0
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.fade.target(crate::motion::Prop::Opacity)[0] > 0.5)
    }
}

impl SpinnerInner {
    fn colour(&self) -> Color {
        self.holder.cx.colour(TEXT_PRIMARY)
    }

    /// Shows or hides it, fading with `m.snap`; showing, it starts turning.
    fn appear(&self, on: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        if on {
            self.turn(s)?;
        }
        s.fade.opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))?;
        if !on {
            let rings = s.rings.clone();
            let props = s.props.clone();
            let visual = s.visual.clone();
            s.fade.when_still(move || {
                tell(still(&rings, props.as_ref(), &visual));
            });
        }
        Ok(())
    }

    /// Starts it turning (breathing with reduced motion).
    fn turn(&self, s: &SpinShown) -> Result<()> {
        let cx = &self.holder.cx;
        if cx.motion().reduced() {
            if let Some(p) = &s.props {
                p.InsertScalar(&name("a"), 0.6)?;
            }
            // The visual's own opacity is the fade's: it breathes inside.
            if let Ok(inner) = s.visual.Children()?.First()?.Current() {
                breathe(&inner)?;
            }
            return Ok(());
        }
        if let Some(p) = &s.props {
            let turn = std::f32::consts::TAU;
            let (from, to) = if cx.rtl() { (turn, 0.0) } else { (0.0, turn) };
            forever(&p.cast()?, "a", from, to, SPIN)?;
        }
        for (k, ring) in s.rings.iter().enumerate() {
            let way = if (k % 2 == 0) != cx.rtl() {
                360.0
            } else {
                -360.0
            };
            let seconds = SPIN / 2.0 * (1.0 + k as f32 * 0.5);
            forever(&ring.cast()?, "RotationAngleInDegrees", 0.0, way, seconds)?;
        }
        Ok(())
    }

    /// The dot globe: rings of latitude of dots, each dot placed, lit and
    /// sized by an expression of the globe's turn. As in the reference
    /// (oxyn.space's dot globe), the globe leans 18° toward the viewer so
    /// that its top shows, and a dot fades to 0.2 and shrinks to half as it
    /// goes round the back: a front dot and the one behind it never merge.
    fn globe(&self, parent: &ContainerVisual) -> Result<CompositionPropertySet> {
        const TILT: f32 = 18.0;
        const BACK_OPACITY: f32 = 0.2;
        const BACK_SIZE: f32 = 0.5;
        let cx = &self.holder.cx;
        let c = cx.ui.compositor();
        let props = c.CreatePropertySet()?;
        props.InsertScalar(&name("a"), 0.0)?;
        let size = self.size;
        let large = size >= 32.0;
        // Dots large enough to read as round (3.3 DIP at 40, 2 at 20).
        let dot = (size / 12.0).max(2.0);
        let radius = size / 2.0 - dot;
        let latitudes: &[f32] = if large {
            &[-60.0, -30.0, 0.0, 30.0, 60.0]
        } else {
            &[-45.0, 0.0, 45.0]
        };
        let around = if large { 12.0 } else { 8.0 };
        let brush = cx.plate(Look::new(dot / 2.0, self.colour(), None), false)?;
        let object: CompositionObject = props.cast()?;
        let (tilt_cos, tilt_sin) = (TILT.to_radians().cos(), TILT.to_radians().sin());
        for &lat in latitudes {
            let phi = lat.to_radians();
            let count = (around * phi.cos()).round().max(1.0) as usize;
            let (cos, sin) = (phi.cos(), phi.sin());
            for k in 0..count {
                let theta = std::f32::consts::TAU * k as f32 / count as f32;
                let sprite = cx.sprite(parent, &brush, (dot, dot))?;
                sprite.SetCenterPoint(Vector3 {
                    X: dot / 2.0,
                    Y: dot / 2.0,
                    Z: 0.0,
                })?;
                let x = format!(
                    "{c} + {r} * {cos} * Sin({theta} + p.a) - {h}",
                    c = size / 2.0,
                    r = radius,
                    h = dot / 2.0
                );
                // Leaning toward the viewer, a ring's front comes down.
                let y = format!(
                    "{top} + {r} * {lean} * Cos({theta} + p.a)",
                    top = size / 2.0 - radius * sin * tilt_cos - dot / 2.0,
                    r = radius,
                    lean = cos * tilt_sin
                );
                // How near the viewer, from 0 (the back) to 1 (the front);
                // both numbers are positive, so the expression has no "+ -".
                let near = format!(
                    "({base} + {round} * Cos({theta} + p.a))",
                    base = (1.0 + sin * tilt_sin) / 2.0,
                    round = cos * tilt_cos / 2.0
                );
                let offset = cx
                    .motion()
                    .expression(&format!("Vector3({x}, {y}, 0)"), &[("p", &object)])?;
                let light = cx.motion().expression(
                    &format!("{BACK_OPACITY} + {} * {near}", 1.0 - BACK_OPACITY),
                    &[("p", &object)],
                )?;
                let grow = cx.motion().expression(
                    &format!(
                        "Vector3({BACK_SIZE} + {s} * {near}, {BACK_SIZE} + {s} * {near}, 1)",
                        s = 1.0 - BACK_SIZE
                    ),
                    &[("p", &object)],
                )?;
                sprite.StartAnimation(&name("Offset"), &offset)?;
                sprite.StartAnimation(&name("Opacity"), &light)?;
                sprite.StartAnimation(&name("Scale"), &grow)?;
            }
        }
        Ok(props)
    }

    /// The arc rings: rings inside one another, each of three arcs with a
    /// gap of 30° between them.
    fn arcs(&self, visual: &ShapeVisual) -> Result<Vec<CompositionContainerShape>> {
        let cx = &self.holder.cx;
        let c = cx.ui.compositor();
        let size = self.size;
        let count = if size >= 32.0 { 3 } else { 2 };
        let gap = size / 8.0;
        let centre = size / 2.0;
        let arc = 1.0 / 3.0 - 30.0 / 360.0;
        let mut rings = Vec::new();
        for k in 0..count {
            let ring = c.CreateContainerShape()?;
            ring.SetCenterPoint(v2(centre, centre))?;
            let r = centre - STROKE / 2.0 - k as f32 * gap;
            for j in 0..3 {
                let (shape, geometry) = circle(cx, centre, r, self.colour(), STROKE)?;
                let start = j as f32 / 3.0;
                geometry.SetTrimStart(start)?;
                geometry.SetTrimEnd(start + arc)?;
                ring.Shapes()?.Append(&shape)?;
            }
            visual.Shapes()?.Append(&ring)?;
            rings.push(ring);
        }
        Ok(rings)
    }
}

/// Stops what turns; it rests where it began.
fn still(
    rings: &[CompositionContainerShape],
    props: Option<&CompositionPropertySet>,
    visual: &ContainerVisual,
) -> Result<()> {
    for r in rings {
        r.StopAnimation(&name("RotationAngleInDegrees"))?;
        r.SetRotationAngleInDegrees(0.0)?;
    }
    if let Some(p) = props {
        p.StopAnimation(&name("a"))?;
        p.InsertScalar(&name("a"), 0.0)?;
    }
    if let Ok(inner) = visual.Children()?.First()?.Current() {
        inner.StopAnimation(&name("Opacity"))?;
        inner.SetOpacity(1.0)?;
    }
    Ok(())
}

impl Widget for Spinner {
    fn node(&self) -> NodeId {
        self.0.holder.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.holder.cx);
        me.holder.show(tree, scene)?;
        let c = cx.ui.compositor();
        let visual = c.CreateContainerVisual()?;
        visual.SetSize(v2(me.size, me.size))?;
        visual.SetOpacity(0.0)?;
        me.holder.root.Children()?.InsertAtTop(&visual)?;
        // What breathes with reduced motion: inside the fade.
        let inner = c.CreateContainerVisual()?;
        inner.SetSize(v2(me.size, me.size))?;
        visual.Children()?.InsertAtTop(&inner)?;
        let (props, rings) = match me.spin {
            Spin::Globe => (Some(me.globe(&inner)?), Vec::new()),
            Spin::Arcs => {
                let shapes = c.CreateShapeVisual()?;
                shapes.SetSize(v2(me.size, me.size))?;
                inner.Children()?.InsertAtTop(&shapes)?;
                (None, me.arcs(&shapes)?)
            }
        };
        *me.shown.borrow_mut() = Some(SpinShown {
            fade: Animated::new(cx.motion(), &visual.cast()?)?,
            visual,
            props,
            rings,
        });
        if me.at_once.get() || (me.waiting.get() && me.due.get()) {
            let shown = me.shown.borrow();
            if let Some(s) = shown.as_ref() {
                me.turn(s)?;
                s.fade.opacity(1.0, None)?;
            }
        }
        Ok(())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if me.waiting.get() {
            out.push(Access::new(
                me.holder.node,
                Role::ProgressBar,
                me.name.clone(),
            ));
        }
    }
}

// -------------------------------------------------------------- Skeleton

/// Where content is coming (see the module): a block that breathes.
#[derive(Clone)]
pub struct Skeleton(Rc<SkeletonInner>);

struct SkeletonInner {
    holder: Holder,
    corner: f32,
    /// What assistive technology reads (none: it is not read).
    name: RefCell<Option<String>>,
    shown: RefCell<Option<SpriteVisual>>,
    /// Hidden: what it stood for came ([`Skeleton::set_shown`]).
    hidden: Cell<bool>,
}

impl Skeleton {
    /// A block `size` (a width of 0 takes what the layout gives), its
    /// corners `corner`.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, size: Size, corner: f32) -> Result<Self> {
        let props = if size.w == 0.0 {
            Props::flex(1.0)
        } else {
            Props::default()
        };
        let node = tree.add(Kind::Leaf(Leaf::Fixed(size)), props);
        Ok(Self(Rc::new(SkeletonInner {
            holder: Holder::new(cx, node)?,
            corner,
            name: RefCell::default(),
            shown: RefCell::default(),
            hidden: Cell::new(false),
        })))
    }

    /// Read by assistive technology as busy, named `name` (WAI-ARIA's
    /// busy region): one block of a group says what is coming; the
    /// others are not read.
    pub fn named(self, name: &str) -> Self {
        *self.0.name.borrow_mut() = Some(name.to_owned());
        self
    }

    /// Shows it (`on`: content is still coming) or hides it (it came), in
    /// its place either way: a virtual grid's cell filled again.
    pub fn set_shown(&self, on: bool) -> Result<()> {
        self.0.hidden.set(!on);
        match self.0.shown.borrow().as_ref() {
            Some(sprite) => sprite.SetIsVisible(on),
            None => Ok(()),
        }
    }
}

impl Widget for Skeleton {
    fn node(&self) -> NodeId {
        self.0.holder.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.holder.cx);
        me.holder.show(tree, scene)?;
        let look = Look::new(me.corner, cx.colour(FILL_STRONG), None);
        let sprite = cx.layer(&me.holder.root, &cx.plate(look, false)?)?;
        // Its opacity alone changes: with reduced motion too.
        breathe(&sprite.cast()?)?;
        sprite.SetIsVisible(!me.hidden.get())?;
        *me.shown.borrow_mut() = Some(sprite);
        Ok(())
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        if let Some(name) = self.0.name.borrow().as_ref() {
            out.push(Access::new(
                self.0.holder.node,
                Role::ProgressBar,
                name.clone(),
            ));
        }
    }
}
