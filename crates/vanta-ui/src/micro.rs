//! Micro-interactions (`02` §5) on the compositor: nothing of them runs at
//! rest.
//!
//! - [`morphs`] and [`Morph`]: icons that turn into each other point by
//!   point over 180 ms (a critically damped spring); with reduced motion, a
//!   90 ms cross-fade.
//! - [`SlideArrow`]: the arrow of a primary "go" button steps forward while
//!   the pointer is over the button.
//! - [`shake`]: a refused action: three cycles, 6 DIP either way.
//! - [`flash`]: an `accent.soft` plate comes and goes twice over a spot
//!   the user was taken to.
//! - [`PulseRing`]: rings leave a recording indicator, one a second.
//! - [`Hold`]: a ring fills round a destructive action while it is held
//!   down; 700 ms confirms it.
//! - [`Slide`]: a thumb dragged to the end of its track confirms.
//! - [`Magnetic`]: the pointer pulls a control up to 3 DIP towards it.
//! - [`Glare`]: a soft light follows the pointer over a card.
//!
//! Each moves a visual of its own: one that nothing else moves, between
//! the control's (which layout places) and its content.
//!
//! `#![allow(unsafe_code)]`: Direct2D drawing calls (the glare).
#![allow(unsafe_code)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::Size;
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
};
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionColorBrush, CompositionEllipseGeometry,
    CompositionPathGeometry, CompositionRoundedRectangleGeometry, CompositionSpriteShape,
    CompositionStrokeCap, CompositionStrokeLineJoin, Compositor, ContainerVisual, ShapeVisual,
    SpriteVisual, Visual,
};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

use crate::icon::{composition_path, Icon, Outline, LUCIDE_BOX};
use crate::layout::Direction;
use crate::motion::{Animated, Motion, Prop, Spring, GENTLE, MOVE, SNAP};
use crate::surface::{d2d, ui_color, Surface};
use crate::tokens::icon::STROKE;
use crate::tokens::micro::{
    ARROW_STEP, FLASH_TIMES, GLARE, HOLD, HOLD_RING, MAGNETIC, MORPH, PULSE_EVERY, PULSE_GROWTH,
    SHAKE_CYCLES, SHAKE_DISTANCE,
};
use crate::tokens::motion::REDUCED_FADE;
use crate::tokens::Color;
use crate::ui::{tell, Ui};

/// How close to its end a spring counts as settled.
const SETTLED: f32 = 0.02;
/// Frames a spring is drawn with when it runs as key frames.
const FRAMES: usize = 18;

/// The icons that turn into each other on a change of state (`02` §5).
pub fn morphs() -> &'static [(Icon, Icon)] {
    &[
        (Icon::Play, Icon::Pause),
        (Icon::Mic, Icon::MicOff),
        (Icon::Copy, Icon::Check),
        (Icon::Lock, Icon::LockOpen),
        (Icon::Video, Icon::Square),
        (Icon::Camera, Icon::Check),
        (Icon::RotateCcwClock, Icon::Check),
    ]
}

fn name(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// The morph's spring: `m.snap`'s, critically damped, settled at 180 ms.
fn morph_spring() -> Spring {
    SNAP.scaled(MORPH / SNAP.settles(SETTLED))
}

/// `spring`'s way from 0 to 1 until it settles: (seconds, share of the
/// way) at `FRAMES` + 1 moments, the last exactly 1.
fn frames(spring: Spring) -> Vec<(f32, f32)> {
    let end = spring.settles(SETTLED);
    (0..=FRAMES)
        .map(|i| {
            let t = end * i as f32 / FRAMES as f32;
            let p = if i == FRAMES { 1.0 } else { spring.progress(t) };
            (t, p)
        })
        .collect()
}

/// Draws an outline on the compositor: a shape visual of `size` DIPs.
struct Layer {
    visual: ShapeVisual,
    geometry: CompositionPathGeometry,
    shape: CompositionSpriteShape,
    brush: CompositionColorBrush,
}

impl Layer {
    fn new(c: &Compositor, size: f32, colour: Color, mirror: bool) -> Result<Self> {
        let geometry = c.CreatePathGeometry()?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        let brush = c.CreateColorBrushWithColor(ui_color(colour))?;
        let scale = size / LUCIDE_BOX;
        shape.SetStrokeBrush(&brush)?;
        shape.SetStrokeThickness(STROKE / scale)?;
        shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeLineJoin(CompositionStrokeLineJoin::Round)?;
        shape.SetTransformMatrix(Matrix3x2 {
            M11: if mirror { -scale } else { scale },
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: if mirror { size } else { 0.0 },
            M32: 0.0,
        })?;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(Vector2 { X: size, Y: size })?;
        visual.Shapes()?.Append(&shape)?;
        Ok(Self {
            visual,
            geometry,
            shape,
            brush,
        })
    }

    fn show(&self, outline: &Outline) -> Result<()> {
        self.geometry.SetPath(&composition_path(outline)?)
    }
}

/// A morph under way: when it started, and from where to where between
/// the pair's first icon (0) and second (1).
#[derive(Clone, Copy)]
struct Flight {
    started: Instant,
    from: f32,
    to: f32,
}

/// An icon of a [`morphs`] pair that turns into the other one point by
/// point (`02` §5). Its visual is a square of its size; the caller places
/// it. Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Morph(Rc<MorphInner>);

struct MorphInner {
    motion: Rc<Motion>,
    visual: ContainerVisual,
    /// What it shows.
    main: Layer,
    /// What it showed, fading out (reduced motion).
    fading: Layer,
    pair: (Icon, Icon),
    /// The pair made alike ([`Outline::matched`]).
    matched: (Outline, Outline),
    shown: Cell<Icon>,
    flight: Cell<Option<Flight>>,
    /// Tells the end of the latest change from that of an earlier one.
    generation: Cell<u64>,
}

impl Morph {
    /// One of `pair`, showing `shown`, `size` DIPs square, in `colour`.
    pub fn new(
        ui: &Ui,
        pair: (Icon, Icon),
        shown: Icon,
        size: f32,
        colour: Color,
        direction: Direction,
    ) -> Result<Self> {
        let c = ui.compositor();
        let mirror = |i: Icon| direction == Direction::Rtl && i.mirrored();
        let visual = c.CreateContainerVisual()?;
        visual.SetSize(Vector2 { X: size, Y: size })?;
        let main = Layer::new(c, size, colour, mirror(pair.0))?;
        let fading = Layer::new(c, size, colour, mirror(pair.0))?;
        fading.visual.SetOpacity(0.0)?;
        visual.Children()?.InsertAtTop(&fading.visual)?;
        visual.Children()?.InsertAtTop(&main.visual)?;
        main.show(shown.outline())?;
        Ok(Self(Rc::new(MorphInner {
            motion: Rc::clone(ui.motion()),
            visual,
            main,
            fading,
            pair,
            matched: pair.0.outline().matched(pair.1.outline()),
            shown: Cell::new(shown),
            flight: Cell::new(None),
            generation: Cell::new(0),
        })))
    }

    pub fn visual(&self) -> &ContainerVisual {
        &self.0.visual
    }

    /// The icon it shows, or turns into.
    pub fn shown(&self) -> Icon {
        self.0.shown.get()
    }

    /// Whether a change is under way.
    pub fn moving(&self) -> bool {
        self.0.flight.get().is_some()
    }

    /// Turns into the other icon of its pair.
    pub fn toggle(&self) -> Result<()> {
        let (a, b) = self.0.pair;
        self.set(if self.shown() == a { b } else { a })
    }

    /// Turns into `icon`: point by point, or with reduced motion by a
    /// cross-fade. An icon not of its pair is shown at once.
    pub fn set(&self, icon: Icon) -> Result<()> {
        let inner = &self.0;
        let before = inner.shown.get();
        if icon == before && inner.flight.get().is_none() {
            return Ok(());
        }
        let generation = inner.generation.get() + 1;
        inner.generation.set(generation);
        inner.shown.set(icon);
        let (first, second) = inner.pair;
        if icon != first && icon != second {
            inner.flight.set(None);
            inner.main.geometry.StopAnimation(&name("Path"))?;
            inner.main.visual.StopAnimation(&name("Opacity"))?;
            inner.main.visual.SetOpacity(1.0)?;
            return inner.main.show(icon.outline());
        }
        let to = if icon == first { 0.0 } else { 1.0 };
        let me = Rc::downgrade(&self.0);
        let end = move || {
            if let Some(inner) = me.upgrade() {
                if inner.generation.get() == generation {
                    inner.flight.set(None);
                    // The icon itself, as its file draws it.
                    tell(inner.main.show(icon.outline()));
                    tell(inner.fading.visual.SetOpacity(0.0));
                }
            }
        };
        if inner.motion.reduced() {
            return self.cross_fade(before, icon, end);
        }
        let spring = morph_spring();
        let from = match inner.flight.get() {
            Some(f) => {
                let p = spring.progress(f.started.elapsed().as_secs_f32()).min(1.0);
                f.from + (f.to - f.from) * p
            }
            None if before == first => 0.0,
            None => 1.0,
        };
        inner.flight.set(Some(Flight {
            started: Instant::now(),
            from,
            to,
        }));
        let c = inner.visual.Compositor()?;
        let linear = c.CreateLinearEasingFunction()?;
        let animation = c.CreatePathKeyFrameAnimation()?;
        let frames = frames(spring);
        let seconds = frames.last().map_or(MORPH, |f| f.0);
        for &(t, p) in &frames {
            let mix = inner
                .matched
                .0
                .mix(&inner.matched.1, from + (to - from) * p);
            animation.InsertKeyFrameWithEasingFunction(
                t / seconds,
                &composition_path(&mix)?,
                &linear,
            )?;
        }
        animation.SetDuration(std::time::Duration::from_secs_f32(seconds).into())?;
        inner.fading.visual.SetOpacity(0.0)?;
        inner.main.visual.SetOpacity(1.0)?;
        inner.motion.batch(
            || {
                inner
                    .main
                    .geometry
                    .StartAnimation(&name("Path"), &animation)
            },
            end,
        )
    }

    /// Reduced motion: `before` fades out as `icon` fades in, in 90 ms.
    fn cross_fade(&self, before: Icon, icon: Icon, end: impl FnOnce() + 'static) -> Result<()> {
        let inner = &self.0;
        inner.flight.set(None);
        inner.main.geometry.StopAnimation(&name("Path"))?;
        inner.fading.show(before.outline())?;
        inner.main.show(icon.outline())?;
        let c = inner.visual.Compositor()?;
        let fade = |from: f32, to: f32| -> Result<_> {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, from)?;
            a.InsertKeyFrame(1.0, to)?;
            a.SetDuration(std::time::Duration::from_secs_f32(REDUCED_FADE).into())?;
            Ok(a)
        };
        let (out, back) = (fade(1.0, 0.0)?, fade(0.0, 1.0)?);
        inner.motion.batch(
            || {
                inner.fading.visual.StartAnimation(&name("Opacity"), &out)?;
                inner.main.visual.StartAnimation(&name("Opacity"), &back)
            },
            end,
        )
    }

    /// Draws it in `colour` from now on.
    pub fn set_colour(&self, colour: Color) -> Result<()> {
        self.0.main.brush.SetColor(ui_color(colour))?;
        self.0.fading.brush.SetColor(ui_color(colour))
    }

    /// The shape it draws with: its stroke and the transform from Lucide's
    /// box to its size (for tests).
    pub fn shape(&self) -> &CompositionSpriteShape {
        &self.0.main.shape
    }
}

/// The arrow of a primary "go" button: while the pointer is over the
/// button it steps 4 DIP forward (`m.move`), and back when it leaves; with
/// reduced motion it stays.
pub struct SlideArrow {
    motion: Rc<Motion>,
    arrow: Animated,
    rest: Cell<Vector3>,
    forward: f32,
}

impl SlideArrow {
    /// `arrow`'s visual, placed at `rest` in its button.
    pub fn new(
        motion: &Rc<Motion>,
        arrow: &Visual,
        rest: Vector3,
        direction: Direction,
    ) -> Result<Self> {
        arrow.SetOffset(rest)?;
        Ok(Self {
            motion: Rc::clone(motion),
            arrow: Animated::new(motion, arrow)?,
            rest: Cell::new(rest),
            forward: if direction == Direction::Rtl {
                -1.0
            } else {
                1.0
            },
        })
    }

    /// The pointer came over the button (`true`) or left it.
    pub fn hover(&self, on: bool) -> Result<()> {
        let rest = self.rest.get();
        if self.motion.reduced() {
            return self.arrow.offset(rest, None);
        }
        let step = if on { ARROW_STEP * self.forward } else { 0.0 };
        self.arrow.offset(
            Vector3 {
                X: rest.X + step,
                ..rest
            },
            Some(MOVE),
        )
    }

    /// Where it is going: how far forward of its place, DIPs.
    pub fn step(&self) -> f32 {
        (self.arrow.target(Prop::Offset)[0] - self.rest.get().X) * self.forward
    }
}

/// Shakes `visual` sideways for a refused action: three cycles 6 DIP either
/// way about where it is, one cycle per `m.snap` period; with reduced
/// motion its opacity dips to half and comes back in 90 ms instead.
pub fn shake(motion: &Motion, visual: &Visual) -> Result<()> {
    let c = visual.Compositor()?;
    if motion.reduced() {
        let dip = c.CreateScalarKeyFrameAnimation()?;
        dip.InsertKeyFrame(0.0, 1.0)?;
        dip.InsertKeyFrame(0.5, 0.5)?;
        dip.InsertKeyFrame(1.0, 1.0)?;
        dip.SetDuration(std::time::Duration::from_secs_f32(REDUCED_FADE).into())?;
        return motion.batch(|| visual.StartAnimation(&name("Opacity"), &dip), || {});
    }
    let x = visual.Offset()?.X;
    let quarters = 4 * SHAKE_CYCLES as usize;
    let seconds = SNAP.period * SHAKE_CYCLES as f32;
    // A sine: out of rest at its fastest, still at each side, back to rest
    // at the end.
    let out = c.CreateCubicBezierEasingFunction(
        Vector2 { X: 0.61, Y: 1.0 },
        Vector2 { X: 0.88, Y: 1.0 },
    )?;
    let through = c.CreateCubicBezierEasingFunction(
        Vector2 { X: 0.37, Y: 0.0 },
        Vector2 { X: 0.63, Y: 1.0 },
    )?;
    let back = c.CreateCubicBezierEasingFunction(
        Vector2 { X: 0.12, Y: 0.0 },
        Vector2 { X: 0.39, Y: 0.0 },
    )?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, x)?;
    let mut side = 1.0;
    for q in (1..quarters).step_by(2) {
        let easing = if q == 1 { &out } else { &through };
        a.InsertKeyFrameWithEasingFunction(
            q as f32 / quarters as f32,
            x + side * SHAKE_DISTANCE,
            easing,
        )?;
        side = -side;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, x, &back)?;
    a.SetDuration(std::time::Duration::from_secs_f32(seconds).into())?;
    motion.batch(|| visual.StartAnimation(&name("Offset.X"), &a), || {})
}

/// Marks a spot the user was taken to (an option the command palette
/// found): a plate in `colour` (`accent.soft`) at `frame` (DIPs, in `parent`),
/// over what `parent` holds (it shows through), with `radius` corners,
/// comes and goes [`FLASH_TIMES`] times, one each [`PULSE_EVERY`] (eased
/// in and out), then goes. With reduced motion it stands as long, then
/// goes at once.
pub fn flash(
    ui: &Ui,
    parent: &ContainerVisual,
    frame: crate::layout::Rect,
    radius: f32,
    colour: Color,
) -> Result<()> {
    let c = ui.compositor();
    let size = (frame.w, frame.h);
    let geometry = c.CreateRoundedRectangleGeometry()?;
    geometry.SetSize(Vector2 {
        X: size.0,
        Y: size.1,
    })?;
    geometry.SetCornerRadius(Vector2 {
        X: radius,
        Y: radius,
    })?;
    let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
    shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
    let visual = c.CreateShapeVisual()?;
    visual.SetSize(Vector2 {
        X: size.0,
        Y: size.1,
    })?;
    visual.SetOffset(Vector3 {
        X: frame.x,
        Y: frame.y,
        Z: 0.0,
    })?;
    visual.Shapes()?.Append(&shape)?;
    parent.Children()?.InsertAtTop(&visual)?;
    let fade = c.CreateScalarKeyFrameAnimation()?;
    let motion = ui.motion();
    if motion.reduced() {
        fade.InsertKeyFrame(0.0, 1.0)?;
        fade.InsertKeyFrame(1.0, 1.0)?;
    } else {
        let ease = c.CreateCubicBezierEasingFunction(
            Vector2 { X: 0.37, Y: 0.0 },
            Vector2 { X: 0.63, Y: 1.0 },
        )?;
        fade.InsertKeyFrame(0.0, 0.0)?;
        fade.InsertKeyFrameWithEasingFunction(0.5, 1.0, &ease)?;
        fade.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
    }
    fade.SetDuration(std::time::Duration::from_secs_f32(PULSE_EVERY).into())?;
    fade.SetIterationBehavior(AnimationIterationBehavior::Count)?;
    fade.SetIterationCount(FLASH_TIMES)?;
    visual.SetOpacity(0.0)?;
    let gone = visual.clone();
    let holder = parent.clone();
    motion.batch(
        || visual.StartAnimation(&name("Opacity"), &fade),
        move || {
            tell(holder.Children().and_then(|c| c.Remove(&gone)));
        },
    )
}

/// Rings that leave a recording indicator, one a second while it records:
/// each grows 8 DIP from the indicator's edge as it fades, with `m.gentle`;
/// with reduced motion there are none.
pub struct PulseRing {
    motion: Rc<Motion>,
    visual: ShapeVisual,
    geometry: CompositionEllipseGeometry,
    radius: f32,
    on: Cell<bool>,
}

impl PulseRing {
    /// The rings of a round indicator of `radius` DIPs, in `colour`. Its
    /// visual is a square as big as a ring grows, whose middle goes on the
    /// indicator's.
    pub fn new(ui: &Ui, radius: f32, colour: Color) -> Result<Self> {
        let c = ui.compositor();
        let side = 2.0 * (radius + PULSE_GROWTH + STROKE);
        let geometry = c.CreateEllipseGeometry()?;
        geometry.SetCenter(Vector2 {
            X: side / 2.0,
            Y: side / 2.0,
        })?;
        geometry.SetRadius(Vector2 {
            X: radius,
            Y: radius,
        })?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
        shape.SetStrokeThickness(STROKE)?;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(Vector2 { X: side, Y: side })?;
        visual.Shapes()?.Append(&shape)?;
        visual.SetOpacity(0.0)?;
        Ok(Self {
            motion: Rc::clone(ui.motion()),
            visual,
            geometry,
            radius,
            on: Cell::new(false),
        })
    }

    pub fn visual(&self) -> &ShapeVisual {
        &self.visual
    }

    pub fn on(&self) -> bool {
        self.on.get()
    }

    /// Recording: a ring a second until [`PulseRing::stop`].
    pub fn start(&self) -> Result<()> {
        if self.on.replace(true) || self.motion.reduced() {
            return Ok(());
        }
        let c = self.visual.Compositor()?;
        let linear = c.CreateLinearEasingFunction()?;
        let grow = c.CreateVector2KeyFrameAnimation()?;
        let fade = c.CreateScalarKeyFrameAnimation()?;
        let mut last = 0.0;
        for (t, p) in frames(GENTLE) {
            let at = t / PULSE_EVERY;
            let r = self.radius + PULSE_GROWTH * p;
            grow.InsertKeyFrameWithEasingFunction(at, Vector2 { X: r, Y: r }, &linear)?;
            fade.InsertKeyFrameWithEasingFunction(at, 1.0 - p, &linear)?;
            last = at;
        }
        if last < 1.0 {
            let r = self.radius + PULSE_GROWTH;
            grow.InsertKeyFrameWithEasingFunction(1.0, Vector2 { X: r, Y: r }, &linear)?;
            fade.InsertKeyFrameWithEasingFunction(1.0, 0.0, &linear)?;
        }
        let period: windows::Foundation::TimeSpan =
            std::time::Duration::from_secs_f32(PULSE_EVERY).into();
        grow.SetDuration(period)?;
        grow.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        fade.SetDuration(period)?;
        fade.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.motion.batch(
            || {
                crate::motion::start_endless(&self.geometry.cast()?, "Radius", &grow.cast()?)?;
                crate::motion::start_endless(&self.visual.cast()?, "Opacity", &fade.cast()?)
            },
            || {},
        )
    }

    /// No longer recording: the ring stops growing and fades where it is
    /// (`m.snap`), rather than vanish mid-growth.
    pub fn stop(&self) -> Result<()> {
        if !self.on.replace(false) {
            return Ok(());
        }
        self.geometry.StopAnimation(&name("Radius"))?;
        if self.motion.reduced() {
            // None was started.
            self.visual.StopAnimation(&name("Opacity"))?;
            return self.visual.SetOpacity(0.0);
        }
        let fade = self.motion.spring(SNAP, None, 0.0)?;
        self.motion.batch(
            || self.visual.StartAnimation(&name("Opacity"), &fade),
            || {},
        )
    }
}

/// A ring along the edge of a destructive control that fills while the
/// control is held down: held 700 ms, the action is confirmed and the ring
/// stays full; let go sooner, it empties (`m.snap`; with reduced motion at
/// once). It fills clockwise from the top-left corner (right to left:
/// anticlockwise from the top-right). Cloning gives another handle.
#[derive(Clone)]
pub struct Hold(Rc<HoldInner>);

struct HoldInner {
    motion: Rc<Motion>,
    visual: ShapeVisual,
    geometry: CompositionRoundedRectangleGeometry,
    holding: Cell<bool>,
    confirmed: Cell<bool>,
    generation: Cell<u64>,
}

impl Hold {
    /// The ring of a control `size` DIPs big whose corners have `radius`,
    /// in `colour`. Its visual is as big as the control and goes over it.
    pub fn new(
        ui: &Ui,
        size: Vector2,
        radius: f32,
        colour: Color,
        direction: Direction,
    ) -> Result<Self> {
        let c = ui.compositor();
        let inset = HOLD_RING / 2.0;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        geometry.SetOffset(Vector2 { X: inset, Y: inset })?;
        geometry.SetSize(Vector2 {
            X: size.X - HOLD_RING,
            Y: size.Y - HOLD_RING,
        })?;
        let corner = (radius - inset).max(0.0);
        geometry.SetCornerRadius(Vector2 {
            X: corner,
            Y: corner,
        })?;
        geometry.SetTrimEnd(0.0)?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
        shape.SetStrokeThickness(HOLD_RING)?;
        shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        if direction == Direction::Rtl {
            shape.SetTransformMatrix(Matrix3x2 {
                M11: -1.0,
                M12: 0.0,
                M21: 0.0,
                M22: 1.0,
                M31: size.X,
                M32: 0.0,
            })?;
        }
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(size)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(Self(Rc::new(HoldInner {
            motion: Rc::clone(ui.motion()),
            visual,
            geometry,
            holding: Cell::new(false),
            confirmed: Cell::new(false),
            generation: Cell::new(0),
        })))
    }

    pub fn visual(&self) -> &ShapeVisual {
        &self.0.visual
    }

    /// Whether it was held long enough.
    pub fn confirmed(&self) -> bool {
        self.0.confirmed.get()
    }

    /// Whether it is held down.
    pub fn holding(&self) -> bool {
        self.0.holding.get()
    }

    /// The control was pressed (`true`) or let go. Pressed, the ring fills
    /// and after 700 ms `confirm` runs; let go sooner, the ring empties.
    pub fn press(&self, on: bool, confirm: impl FnOnce() + 'static) -> Result<()> {
        let inner = &self.0;
        if inner.confirmed.get() || on == inner.holding.get() {
            return Ok(());
        }
        inner.holding.set(on);
        let generation = inner.generation.get() + 1;
        inner.generation.set(generation);
        let trim = name("TrimEnd");
        let c = inner.visual.Compositor()?;
        if on {
            // It shows the time held: it fills at an even pace.
            let linear = c.CreateLinearEasingFunction()?;
            let fill = c.CreateScalarKeyFrameAnimation()?;
            fill.InsertKeyFrameWithEasingFunction(0.0, 0.0, &linear)?;
            fill.InsertKeyFrameWithEasingFunction(1.0, 1.0, &linear)?;
            fill.SetDuration(std::time::Duration::from_secs_f32(HOLD).into())?;
            let me = Rc::downgrade(&self.0);
            return inner.motion.batch(
                || inner.geometry.StartAnimation(&trim, &fill),
                move || {
                    let Some(inner) = me.upgrade() else {
                        return;
                    };
                    if inner.generation.get() == generation && inner.holding.get() {
                        inner.confirmed.set(true);
                        tell(inner.geometry.SetTrimEnd(1.0));
                        confirm();
                    }
                },
            );
        }
        if inner.motion.reduced() {
            inner.geometry.StopAnimation(&trim)?;
            return inner.geometry.SetTrimEnd(0.0);
        }
        let empty = inner.motion.spring(SNAP, None, 0.0)?;
        let me = Rc::downgrade(&self.0);
        inner.motion.batch(
            || inner.geometry.StartAnimation(&trim, &empty),
            move || {
                if let Some(inner) = me.upgrade() {
                    if inner.generation.get() == generation {
                        tell(inner.geometry.SetTrimEnd(0.0));
                    }
                }
            },
        )
    }

    /// Empty and not confirmed again.
    pub fn reset(&self) -> Result<()> {
        let inner = &self.0;
        inner.generation.set(inner.generation.get() + 1);
        inner.confirmed.set(false);
        inner.holding.set(false);
        inner.geometry.StopAnimation(&name("TrimEnd"))?;
        inner.geometry.SetTrimEnd(0.0)
    }
}

/// A thumb dragged along its track to confirm a destructive action: it
/// follows the pointer, and let go at the end of the track the action is
/// confirmed; let go short of it, it springs back (`m.move`). The arrow
/// keys move it a quarter of the way at a time.
pub struct Slide {
    thumb: Animated,
    rest: Cell<Vector3>,
    travel: Cell<f32>,
    forward: f32,
    /// How far along it is, 0 to 1.
    at: Cell<f32>,
    /// Where the drag started.
    from: Cell<f32>,
    confirmed: Cell<bool>,
}

impl Slide {
    /// `thumb`'s visual, at `rest` at the start of its track, travelling
    /// `travel` DIPs toward the track's end edge.
    pub fn new(
        motion: &Rc<Motion>,
        thumb: &Visual,
        rest: Vector3,
        travel: f32,
        direction: Direction,
    ) -> Result<Self> {
        thumb.SetOffset(rest)?;
        Ok(Self {
            thumb: Animated::new(motion, thumb)?,
            rest: Cell::new(rest),
            travel: Cell::new(travel),
            forward: if direction == Direction::Rtl {
                -1.0
            } else {
                1.0
            },
            at: Cell::new(0.0),
            from: Cell::new(0.0),
            confirmed: Cell::new(false),
        })
    }

    /// How far along it is, 0 to 1.
    pub fn progress(&self) -> f32 {
        self.at.get()
    }

    pub fn confirmed(&self) -> bool {
        self.confirmed.get()
    }

    fn put(&self, at: f32, spring: Option<Spring>) -> Result<()> {
        self.at.set(at);
        let rest = self.rest.get();
        self.thumb.offset(
            Vector3 {
                X: rest.X + self.forward * self.travel.get() * at,
                ..rest
            },
            spring,
        )
    }

    /// The track moved or changed length: the thumb goes as far along it
    /// as it was, at once.
    pub fn set_track(&self, rest: Vector3, travel: f32) -> Result<()> {
        self.rest.set(rest);
        self.travel.set(travel);
        self.put(self.at.get(), None)
    }

    /// A drag starts.
    pub fn grab(&self) {
        self.from.set(self.at.get());
    }

    /// Dragged `dx` DIPs sideways from where the drag started: it follows
    /// at once. Returns how far along it is.
    pub fn drag(&self, dx: f32) -> Result<f32> {
        let travel = self.travel.get();
        if self.confirmed.get() || travel <= 0.0 {
            return Ok(self.at.get());
        }
        let at = (self.from.get() + self.forward * dx / travel).clamp(0.0, 1.0);
        self.put(at, None)?;
        Ok(at)
    }

    /// Let go: at the end it is confirmed and stays (`true`); short of it,
    /// it springs back.
    pub fn release(&self) -> Result<bool> {
        if self.confirmed.get() {
            return Ok(true);
        }
        if self.at.get() >= 1.0 {
            self.confirmed.set(true);
            return Ok(true);
        }
        self.put(0.0, Some(MOVE))?;
        Ok(false)
    }

    /// A key moved it a quarter of the way forward (`true`) or back; at the
    /// end it is confirmed (`true`).
    pub fn step(&self, forward: bool) -> Result<bool> {
        self.set(self.at.get() + if forward { 0.25 } else { -0.25 })
    }

    /// Moved to `at` (0 to 1), as a key moves it (assistive technology set
    /// it there); at the end it is confirmed (`true`).
    pub fn set(&self, at: f32) -> Result<bool> {
        if self.confirmed.get() {
            return Ok(true);
        }
        let at = at.clamp(0.0, 1.0);
        self.put(at, Some(MOVE))?;
        if at >= 1.0 {
            self.confirmed.set(true);
        }
        Ok(self.confirmed.get())
    }

    /// Back to the start, not confirmed.
    pub fn reset(&self) -> Result<()> {
        self.confirmed.set(false);
        self.put(0.0, Some(MOVE))
    }
}

/// A control the pointer pulls towards it, at most 3 DIP: it follows the
/// pointer at once and springs back (`m.snap`) when the pointer leaves;
/// with reduced motion it stays.
pub struct Magnetic {
    motion: Rc<Motion>,
    animated: Animated,
    rest: Vector3,
    size: Vector2,
}

impl Magnetic {
    /// `visual` (of `size` DIPs, at `rest`).
    pub fn new(motion: &Rc<Motion>, visual: &Visual, rest: Vector3, size: Vector2) -> Result<Self> {
        visual.SetOffset(rest)?;
        Ok(Self {
            motion: Rc::clone(motion),
            animated: Animated::new(motion, visual)?,
            rest,
            size,
        })
    }

    /// How far it is pulled for the pointer at `p` (DIPs, from the
    /// control's top-left corner): toward the pointer, 3 DIP at its edge and
    /// beyond.
    pub fn pull_for(&self, p: (f32, f32)) -> Vector2 {
        let (hw, hh) = (self.size.X / 2.0, self.size.Y / 2.0);
        if hw <= 0.0 || hh <= 0.0 {
            return Vector2::default();
        }
        let (dx, dy) = ((p.0 - hw) / hw * MAGNETIC, (p.1 - hh) / hh * MAGNETIC);
        let length = (dx * dx + dy * dy).sqrt();
        let k = if length > MAGNETIC {
            MAGNETIC / length
        } else {
            1.0
        };
        Vector2 {
            X: dx * k,
            Y: dy * k,
        }
    }

    /// The pointer is at `p` over it.
    pub fn pull(&self, p: (f32, f32)) -> Result<()> {
        if self.motion.reduced() {
            return Ok(());
        }
        let d = self.pull_for(p);
        self.animated.offset(
            Vector3 {
                X: self.rest.X + d.X,
                Y: self.rest.Y + d.Y,
                Z: self.rest.Z,
            },
            None,
        )
    }

    /// The pointer left it.
    pub fn release(&self) -> Result<()> {
        let spring = (!self.motion.reduced()).then_some(SNAP);
        self.animated.offset(self.rest, spring)
    }

    /// Where it is going, from its place.
    pub fn pulled(&self) -> Vector2 {
        let t = self.animated.target(Prop::Offset);
        Vector2 {
            X: t[0] - self.rest.X,
            Y: t[1] - self.rest.Y,
        }
    }
}

/// A soft light under the pointer on a card: white at 8 % in its middle,
/// fading to nothing at its edge, as wide as the card's shorter side. It
/// fades in when the pointer comes over the card and out when it leaves
/// (`m.snap`), and is clipped to the card.
pub struct Glare {
    holder: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    light: SpriteVisual,
    fade: Animated,
    diameter: f32,
    _surface: Surface,
}

impl Glare {
    /// The light of a card `size` DIPs big with corners `radius`, drawn at
    /// `scale`. Its visual is as big as the card and goes over it.
    pub fn new(ui: &Ui, size: Vector2, radius: f32, scale: f32) -> Result<Self> {
        let c = ui.compositor();
        let diameter = size.X.min(size.Y).max(1.0);
        let surface = ui.surfaces().create(
            Size {
                Width: diameter,
                Height: diameter,
            },
            scale,
            Box::new(move |dc, size| {
                let r = size.Width / 2.0;
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: d2d(GLARE),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: d2d(GLARE.with_alpha(0.0)),
                    },
                ];
                // SAFETY: drawing calls on a context between BeginDraw and
                // EndDraw.
                unsafe {
                    // The render target's: gamma 2.2 stops, as the
                    // surfaces' colours are.
                    let collection = (**dc).CreateGradientStopCollection(
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )?;
                    let centre = Vector2 { X: r, Y: r };
                    let brush = dc.CreateRadialGradientBrush(
                        &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                            center: centre,
                            gradientOriginOffset: Vector2::default(),
                            radiusX: r,
                            radiusY: r,
                        },
                        None,
                        &collection,
                    )?;
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: centre,
                            radiusX: r,
                            radiusY: r,
                        },
                        &brush,
                    );
                }
                Ok(())
            }),
        )?;
        let light = c.CreateSpriteVisual()?;
        light.SetBrush(surface.brush())?;
        light.SetSize(Vector2 {
            X: diameter,
            Y: diameter,
        })?;
        let holder = c.CreateContainerVisual()?;
        holder.SetSize(size)?;
        let shape = c.CreateRoundedRectangleGeometry()?;
        shape.SetSize(size)?;
        shape.SetCornerRadius(Vector2 {
            X: radius,
            Y: radius,
        })?;
        holder.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
        holder.Children()?.InsertAtTop(&light)?;
        holder.SetOpacity(0.0)?;
        Ok(Self {
            fade: Animated::new(ui.motion(), &holder.cast()?)?,
            holder,
            clip: shape,
            light,
            diameter,
            _surface: surface,
        })
    }

    pub fn visual(&self) -> &ContainerVisual {
        &self.holder
    }

    /// The card is now `size` DIPs big; the light stays as wide.
    pub fn set_size(&self, size: Vector2) -> Result<()> {
        self.holder.SetSize(size)?;
        self.clip.SetSize(size)
    }

    /// The pointer came over the card (`true`) or left it.
    pub fn hover(&self, on: bool) -> Result<()> {
        self.fade.opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))
    }

    /// The pointer is at `p` (DIPs, from the card's top-left corner): the
    /// light's middle goes there.
    pub fn follow(&self, p: (f32, f32)) -> Result<()> {
        let r = self.diameter / 2.0;
        self.light.SetOffset(Vector3 {
            X: p.0 - r,
            Y: p.1 - r,
            Z: 0.0,
        })
    }

    /// Where the light's middle is, from the card's top-left corner.
    pub fn centre(&self) -> Result<(f32, f32)> {
        let o = self.light.Offset()?;
        let r = self.diameter / 2.0;
        Ok((o.X + r, o.Y + r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_morph_settles_at_180_ms() {
        let s = morph_spring();
        assert!(
            (s.settles(SETTLED) - MORPH).abs() < 0.002,
            "{}",
            s.settles(SETTLED)
        );
        assert_eq!(s.damping, 1.0);
        let f = frames(s);
        assert_eq!(f.len(), FRAMES + 1);
        assert_eq!(f[0], (0.0, 0.0));
        assert_eq!(f[FRAMES].1, 1.0);
        assert!(f.windows(2).all(|w| w[1].0 > w[0].0 && w[1].1 >= w[0].1));
    }

    #[test]
    fn morph_pairs_are_strokes_that_match() {
        for &(a, b) in morphs() {
            assert!(!a.mirrored() && !b.mirrored(), "{a:?}");
            for i in [a, b] {
                assert!(i.outline().figures.iter().all(|f| !f.filled), "{i:?}");
            }
            let (ma, mb) = a.outline().matched(b.outline());
            assert_eq!(ma.segments(), mb.segments(), "{a:?}");
        }
    }

    #[test]
    fn a_ring_a_second_grows_with_the_gentle_spring() {
        let f = frames(GENTLE);
        let last = f.last().unwrap().0;
        assert!(last < PULSE_EVERY && last > 0.3, "{last}");
    }
}
