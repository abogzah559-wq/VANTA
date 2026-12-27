//! Motion (`02` §5) on the compositor.
//!
//! - [`Spring`]'s math: where a token's spring is after some time.
//! - [`Motion`], one per UI thread ([`Ui::motion`]): makes Composition's
//!   spring, key-frame and expression animations, counts the animations it
//!   started while they run, and knows whether motion is reduced (Windows'
//!   animation effects off, or forced by the Gallery).
//! - [`Animated`]: a visual whose offset, size, opacity and scale move by
//!   themselves when they are set (implicit animations); it also enters
//!   and leaves.
//!
//! Two facts about Composition's springs, measured: its `Period` is 1/ω,
//! so a token's period (2π/ω) is divided by 2π for it; and a spring
//! started on a value that is still moving starts from rest, so the value
//! stops dead. So [`Animated`] never replaces a spring in flight: each
//! change runs a spring of its own, from none of it to all of it,
//! and the value shown is the sum of the changes so far (an expression on
//! the compositor). The spring equation is linear, so the sum moves as one
//! spring retargeted mid-flight would, keeping its place and its speed.
//! When the last spring has settled the expression goes and the value is
//! set as it is: nothing runs at rest.
//!
//! `#![allow(unsafe_code)]`: reading Windows' animation setting.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::Duration;

use windows::core::{Interface, Result, BOOL, HSTRING};
use windows::Foundation::{IReference, PropertyValue, TimeSpan, TypedEventHandler};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionAnimation, CompositionBatchTypes, CompositionObject,
    CompositionPropertySet, CompositionScopedBatch, Compositor, ExpressionAnimation,
    ScalarKeyFrameAnimation, SpringScalarNaturalMotionAnimation, Visual,
};
use windows_numerics::{Vector2, Vector3};

pub use crate::tokens::motion::{Spring, GENTLE, MOVE, SNAP};
use crate::tokens::motion::{
    ENTER_DISTANCE, LEAVE_SHARE, PAGE_OUT, PAGE_RISE, POP, REDUCED_FADE, STAGGER, STAGGER_ITEMS,
};
use crate::ui::{tell, Ui};

impl Spring {
    /// Its angular frequency ω, in radians per second.
    pub fn omega(self) -> f32 {
        TAU / self.period
    }

    /// A spring `x0` from its target and moving at `v0`, after `t`
    /// seconds: its distance from the target and its velocity.
    pub fn state(self, x0: f32, v0: f32, t: f32) -> (f32, f32) {
        let w = self.omega();
        let z = self.damping;
        if (z - 1.0).abs() < 1e-4 {
            let e = (-w * t).exp();
            let b = v0 + w * x0;
            let x = (x0 + b * t) * e;
            (x, b * e - w * x)
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let (s, c) = (wd * t).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            let x = e * (x0 * c + b * s);
            (x, -z * w * x + e * wd * (b * c - x0 * s))
        } else {
            let r = w * (z * z - 1.0).sqrt();
            let (r1, r2) = (-z * w + r, -z * w - r);
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }

    /// How far a spring released at rest has gone towards its target after
    /// `t` seconds: 0 to 1, past 1 while it overshoots.
    pub fn progress(self, t: f32) -> f32 {
        1.0 - self.state(1.0, 0.0, t.max(0.0)).0
    }

    /// When a spring released at rest comes within `tolerance` of its
    /// target for good, in seconds.
    pub fn settles(self, tolerance: f32) -> f32 {
        let step = 0.0005;
        // The last moment it is still further away, counted from the end.
        (0..8000)
            .rev()
            .map(|i| i as f32 * step)
            .find(|&t| (1.0 - self.progress(t)).abs() > tolerance)
            .map_or(0.0, |t| t + step)
    }

    /// The same spring, `share` as long.
    pub fn scaled(self, share: f32) -> Self {
        Self {
            period: self.period * share,
            ..self
        }
    }

    /// Composition's `Period` for it: 1/ω.
    fn composition_period(self) -> TimeSpan {
        Duration::from_secs_f32(self.period / TAU).into()
    }
}

/// The motion of one UI thread: see the module.
pub struct Motion {
    compositor: Compositor,
    windows_reduced: Cell<bool>,
    forced: Cell<Option<bool>>,
    /// Batches started and not ended.
    batches: Cell<usize>,
    /// Values moving by expression.
    expressions: Cell<usize>,
    started: Cell<u64>,
    next: Cell<u64>,
    ends: RefCell<HashMap<u64, Box<dyn FnOnce()>>>,
    watchers: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl Motion {
    pub(crate) fn new(compositor: Compositor) -> Self {
        Self {
            compositor,
            windows_reduced: Cell::new(!animation_effects()),
            forced: Cell::new(None),
            batches: Cell::new(0),
            expressions: Cell::new(0),
            started: Cell::new(0),
            next: Cell::new(0),
            ends: RefCell::default(),
            watchers: RefCell::default(),
        }
    }

    /// Whether motion is reduced: every movement becomes a short fade.
    pub fn reduced(&self) -> bool {
        self.forced.get().unwrap_or(self.windows_reduced.get())
    }

    /// Whether Windows' animation effects are off.
    pub fn windows_reduced(&self) -> bool {
        self.windows_reduced.get()
    }

    /// What reduced motion was forced to (none: it follows Windows).
    pub fn forced(&self) -> Option<bool> {
        self.forced.get()
    }

    /// Reduced motion on or off whatever Windows says; `None` follows
    /// Windows again.
    pub fn force_reduced(&self, forced: Option<bool>) {
        self.forced.set(forced);
        self.changed();
    }

    /// Reads Windows' setting again (it sends `WM_SETTINGCHANGE`).
    pub fn refresh(&self) {
        let reduced = !animation_effects();
        if reduced != self.windows_reduced.get() {
            self.windows_reduced.set(reduced);
            self.changed();
        }
    }

    /// Animations started here that have not ended, and values moving by
    /// expression: 0 at rest.
    pub fn running(&self) -> usize {
        self.batches.get() + self.expressions.get()
    }

    /// Animations started so far.
    pub fn started(&self) -> u64 {
        self.started.get()
    }

    /// Calls `f` whenever [`Motion::running`] or [`Motion::reduced`]
    /// changes.
    pub fn watch(&self, f: impl Fn() + 'static) {
        self.watchers.borrow_mut().push(Rc::new(f));
    }

    fn changed(&self) {
        let watchers = self.watchers.borrow().clone();
        for w in watchers {
            w();
        }
    }

    pub(crate) fn expression_started(&self) {
        self.expressions.set(self.expressions.get() + 1);
        self.changed();
    }

    pub(crate) fn expression_ended(&self) {
        self.expressions
            .set(self.expressions.get().saturating_sub(1));
        self.changed();
    }

    /// Runs `start`, which starts animations, as one batch: it counts as
    /// running until they have all ended (completed or stopped); then
    /// `end` runs, a moment later also when nothing could be started.
    pub fn batch(
        &self,
        start: impl FnOnce() -> Result<()>,
        end: impl FnOnce() + 'static,
    ) -> Result<()> {
        let id = self.next.get();
        self.next.set(id + 1);
        let batch = match self.watched(id) {
            Ok(batch) => batch,
            Err(e) => {
                if let Some(ui) = Ui::current() {
                    ui.after(Duration::ZERO, end)?;
                }
                return Err(e);
            }
        };
        self.ends.borrow_mut().insert(id, Box::new(end));
        self.batches.set(self.batches.get() + 1);
        self.started.set(self.started.get() + 1);
        let started = start();
        batch.End()?;
        self.changed();
        started
    }

    /// A batch whose end is [`Motion::ended`] with this number.
    fn watched(&self, id: u64) -> Result<CompositionScopedBatch> {
        let batch = self
            .compositor
            .CreateScopedBatch(CompositionBatchTypes::Animation)?;
        // Raised on this thread; the handler only carries the id.
        batch.Completed(&TypedEventHandler::new(move |_, _| {
            if let Some(ui) = Ui::current() {
                ui.motion().ended(id);
            }
            Ok(())
        }))?;
        Ok(batch)
    }

    fn ended(&self, id: u64) {
        let end = self.ends.borrow_mut().remove(&id);
        if let Some(end) = end {
            self.batches.set(self.batches.get() - 1);
            end();
            self.changed();
        }
    }

    /// A spring of a scalar to `to`, from `from` or else from where the
    /// value is.
    pub fn spring(
        &self,
        spring: Spring,
        from: Option<f32>,
        to: f32,
    ) -> Result<SpringScalarNaturalMotionAnimation> {
        let a = self.compositor.CreateSpringScalarAnimation()?;
        a.SetDampingRatio(spring.damping)?;
        a.SetPeriod(spring.composition_period())?;
        if let Some(from) = from {
            a.SetInitialValue(&boxed(from)?)?;
        }
        a.SetFinalValue(&boxed(to)?)?;
        Ok(a)
    }

    /// A key-frame animation of a scalar lasting `seconds`: (progress 0 to
    /// 1, value) frames; with no frame at 0 it starts where the value is.
    pub fn keyframes(
        &self,
        seconds: f32,
        frames: &[(f32, f32)],
    ) -> Result<ScalarKeyFrameAnimation> {
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        for &(at, value) in frames {
            a.InsertKeyFrame(at, value)?;
        }
        a.SetDuration(Duration::from_secs_f32(seconds).into())?;
        Ok(a)
    }

    /// An expression animation; `references` name the objects it reads.
    pub fn expression(
        &self,
        text: &str,
        references: &[(&str, &CompositionObject)],
    ) -> Result<ExpressionAnimation> {
        let a = self
            .compositor
            .CreateExpressionAnimationWithExpression(&HSTRING::from(text))?;
        for &(name, object) in references {
            a.SetReferenceParameter(&HSTRING::from(name), object)?;
        }
        Ok(a)
    }
}

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

/// Windows' animation effects (Settings, Accessibility, Visual effects).
fn animation_effects() -> bool {
    let mut on = BOOL(1);
    // SAFETY: the setting is a BOOL, written to `on`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_err() || on.as_bool()
}

/// A value of a visual that [`Animated`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    Offset,
    Size,
    Opacity,
    Scale,
}

impl Prop {
    const ALL: [Prop; 4] = [Prop::Offset, Prop::Size, Prop::Opacity, Prop::Scale];

    fn index(self) -> usize {
        self as usize
    }

    fn name(self) -> &'static str {
        match self {
            Prop::Offset => "Offset",
            Prop::Size => "Size",
            Prop::Opacity => "Opacity",
            Prop::Scale => "Scale",
        }
    }

    /// The prefix of its values in the property set.
    fn key(self) -> char {
        match self {
            Prop::Offset => 'o',
            Prop::Size => 'z',
            Prop::Opacity => 'a',
            Prop::Scale => 's',
        }
    }
}

/// Changes moving at once per value; one more lands the oldest at once.
const SLOTS: usize = 8;

/// A change's spring runs from 0 to this, not to 1: Composition ends a
/// spring once it is within some fixed distance of its target, which for
/// 0 to 1 is at once (measured). Its change is kept divided by it.
const STEPS: f32 = 10_000.0;

/// A value as three numbers: x, y, z (a size has no z, an opacity only x).
pub type Value = [f32; 3];

fn plus(a: Value, b: Value) -> Value {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn minus(a: Value, b: Value) -> Value {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[derive(Clone, Copy, Default)]
struct Slot {
    /// The change it moves.
    delta: Value,
    busy: bool,
    /// Tells its spring's end from that of an earlier use.
    generation: u32,
    /// When it started, among the slots of its value.
    order: u64,
}

#[derive(Default)]
struct Channel {
    /// Where the value goes; where it is at rest.
    target: Value,
    /// The value before the changes still moving.
    base: Value,
    slots: [Slot; SLOTS],
    /// The sum is on the visual.
    moving: bool,
    expression: Option<ExpressionAnimation>,
}

/// A visual whose offset, size, opacity and scale animate when set: see
/// the module. Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Animated(Rc<Inner>);

struct Inner {
    motion: Rc<Motion>,
    visual: Visual,
    props: CompositionPropertySet,
    channels: RefCell<[Channel; 4]>,
    order: Cell<u64>,
    /// Fades running (reduced motion).
    fades: Cell<u32>,
    still: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Animated {
    /// Takes over `visual`'s offset, size, opacity and scale, as they are.
    pub fn new(motion: &Rc<Motion>, visual: &Visual) -> Result<Self> {
        let o = visual.Offset()?;
        let z = visual.Size()?;
        let s = visual.Scale()?;
        let mut channels: [Channel; 4] = Default::default();
        for (channel, value) in channels.iter_mut().zip([
            [o.X, o.Y, o.Z],
            [z.X, z.Y, 0.0],
            [visual.Opacity()?, 0.0, 0.0],
            [s.X, s.Y, s.Z],
        ]) {
            channel.target = value;
            channel.base = value;
        }
        let animated = Self(Rc::new(Inner {
            motion: Rc::clone(motion),
            visual: visual.clone(),
            props: motion.compositor.CreatePropertySet()?,
            channels: RefCell::new(channels),
            order: Cell::new(0),
            fades: Cell::new(0),
            still: RefCell::default(),
        }));
        // Every number the springs move is there from the start. A spring
        // started on a number added to the set in the same frame, and
        // stopped in that frame (a press let go at once), makes the desktop
        // compositor fail with E_INVALIDARG (Windows 11 24H2's, measured in
        // the lab machine); on a number that was already there it does not.
        for prop in Prop::ALL {
            let base = animated.0.channels.borrow()[prop.index()].base;
            animated.put(prop, &base_name(prop), base)?;
            for k in 0..SLOTS {
                animated.put(prop, &delta_name(prop, k), [0.0; 3])?;
                animated.0.props.InsertScalar(&progress(prop, k), 0.0)?;
            }
        }
        Ok(animated)
    }

    pub fn visual(&self) -> &Visual {
        &self.0.visual
    }

    /// Moves to `to`, with `spring` (none: at once).
    pub fn offset(&self, to: Vector3, spring: Option<Spring>) -> Result<()> {
        self.set(Prop::Offset, [to.X, to.Y, to.Z], spring, 0.0)
    }

    pub fn size(&self, to: Vector2, spring: Option<Spring>) -> Result<()> {
        self.set(Prop::Size, [to.X, to.Y, 0.0], spring, 0.0)
    }

    /// Its opacity to `to` with `spring`, starting `delay` seconds from
    /// now (a cross-fade that waits for a shape to travel).
    pub fn opacity_after(&self, to: f32, spring: Spring, delay: f32) -> Result<()> {
        self.set(Prop::Opacity, [to, 0.0, 0.0], Some(spring), delay)
    }

    pub fn opacity(&self, to: f32, spring: Option<Spring>) -> Result<()> {
        self.set(Prop::Opacity, [to, 0.0, 0.0], spring, 0.0)
    }

    pub fn scale(&self, to: Vector3, spring: Option<Spring>) -> Result<()> {
        self.set(Prop::Scale, [to.X, to.Y, to.Z], spring, 0.0)
    }

    /// Where `prop` goes; where it is at rest.
    pub fn target(&self, prop: Prop) -> Value {
        self.0.channels.borrow()[prop.index()].target
    }

    /// Whether anything of it moves.
    pub fn moving(&self) -> bool {
        self.0.fades.get() > 0 || self.0.channels.borrow().iter().any(|c| c.moving)
    }

    /// Calls `f` once nothing of it moves (now when nothing does).
    pub fn when_still(&self, f: impl FnOnce() + 'static) {
        if self.moving() {
            self.0.still.borrow_mut().push(Box::new(f));
        } else {
            f();
        }
    }

    /// Shows it where it is: from transparent, travelling the last
    /// [`ENTER_DISTANCE`] from `from` (a unit vector: the side it comes
    /// from), with `m.pop`; item `index` of a list starts later.
    pub fn enter(&self, from: Vector2, index: usize) -> Result<()> {
        let home = self.target(Prop::Offset);
        if self.0.motion.reduced() {
            self.set(Prop::Opacity, [0.0; 3], None, 0.0)?;
            return self.set(Prop::Opacity, [1.0, 0.0, 0.0], Some(POP), 0.0);
        }
        let delay = stagger(index);
        let start = [
            home[0] + from.X * ENTER_DISTANCE,
            home[1] + from.Y * ENTER_DISTANCE,
            home[2],
        ];
        self.set(Prop::Offset, start, None, 0.0)?;
        self.set(Prop::Offset, home, Some(POP), delay)?;
        self.set(Prop::Opacity, [0.0; 3], None, 0.0)?;
        self.set(Prop::Opacity, [1.0, 0.0, 0.0], Some(POP), delay)
    }

    /// Hides it: to transparent, travelling [`ENTER_DISTANCE`] towards
    /// `toward`, in 60 % of entering; then it is put back where it was
    /// and `done` runs.
    pub fn leave(
        &self,
        toward: Vector2,
        index: usize,
        done: impl FnOnce() + 'static,
    ) -> Result<()> {
        let home = self.target(Prop::Offset);
        if self.0.motion.reduced() {
            self.set(Prop::Opacity, [0.0; 3], Some(POP), 0.0)?;
        } else {
            let spring = POP.scaled(LEAVE_SHARE);
            let delay = stagger(index);
            let away = [
                home[0] + toward.X * ENTER_DISTANCE,
                home[1] + toward.Y * ENTER_DISTANCE,
                home[2],
            ];
            self.set(Prop::Offset, away, Some(spring), delay)?;
            self.set(Prop::Opacity, [0.0; 3], Some(spring), delay)?;
        }
        let me = Rc::downgrade(&self.0);
        self.when_still(move || {
            if let Some(inner) = me.upgrade() {
                tell(Animated(inner).set(Prop::Offset, home, None, 0.0));
            }
            done();
        });
        Ok(())
    }

    /// A page that comes (`02` §8): transparent while the page that goes
    /// fades ([`PAGE_OUT`]), then from [`PAGE_RISE`] lower rising where it
    /// is with `m.gentle`; with reduced motion it then fades in.
    pub fn page_in(&self) -> Result<()> {
        let home = self.target(Prop::Offset);
        self.jump(Prop::Opacity, [0.0; 3])?;
        if self.0.motion.reduced() {
            return self.fade_for(Prop::Opacity, [1.0, 0.0, 0.0], REDUCED_FADE, PAGE_OUT);
        }
        self.jump(Prop::Offset, [home[0], home[1] + PAGE_RISE, home[2]])?;
        self.spring(Prop::Offset, home, GENTLE, PAGE_OUT)?;
        self.spring(Prop::Opacity, [1.0, 0.0, 0.0], GENTLE, PAGE_OUT)
    }

    /// A page that goes (`02` §8): to transparent in [`PAGE_OUT`] (it only
    /// fades, so also with reduced motion); then `done` runs. One still
    /// coming or going leaves at once: a fade would start from where it was
    /// going, not from what shows.
    pub fn page_out(&self, done: impl FnOnce() + 'static) -> Result<()> {
        if self.moving() {
            self.jump(Prop::Opacity, [0.0; 3])?;
            self.jump(Prop::Offset, self.target(Prop::Offset))?;
        } else {
            self.fade_for(Prop::Opacity, [0.0; 3], PAGE_OUT, 0.0)?;
        }
        self.when_still(done);
        Ok(())
    }

    fn set(&self, prop: Prop, to: Value, spring: Option<Spring>, delay: f32) -> Result<()> {
        match spring {
            None => self.jump(prop, to),
            Some(_) if self.0.motion.reduced() => self.fade(prop, to),
            Some(spring) => self.spring(prop, to, spring, delay),
        }
    }

    /// Stops what moves `prop`, wherever it is.
    fn halt(&self, prop: Prop) -> Result<()> {
        let i = prop.index();
        let (busy, moving) = {
            let mut channels = self.0.channels.borrow_mut();
            let c = &mut channels[i];
            let mut busy = Vec::new();
            for (k, slot) in c.slots.iter_mut().enumerate() {
                if slot.busy {
                    slot.busy = false;
                    slot.generation = slot.generation.wrapping_add(1);
                    slot.delta = [0.0; 3];
                    busy.push(k);
                }
            }
            (busy, std::mem::take(&mut c.moving))
        };
        for k in busy {
            self.0.props.StopAnimation(&progress(prop, k))?;
        }
        // A fade or the sum of changes.
        self.0.visual.StopAnimation(&HSTRING::from(prop.name()))?;
        if moving {
            self.0.motion.expression_ended();
        }
        Ok(())
    }

    fn jump(&self, prop: Prop, to: Value) -> Result<()> {
        self.halt(prop)?;
        {
            let mut channels = self.0.channels.borrow_mut();
            let c = &mut channels[prop.index()];
            c.target = to;
            c.base = to;
        }
        self.show(prop, to)?;
        self.check_still();
        Ok(())
    }

    /// Reduced motion: a move lands at once and fades in; an opacity
    /// change fades.
    fn fade(&self, prop: Prop, to: Value) -> Result<()> {
        // It is there: every layout puts its things where they are.
        if prop != Prop::Opacity && to == self.target(prop) {
            return Ok(());
        }
        self.fade_for(prop, to, REDUCED_FADE, 0.0)
    }

    /// As [`Self::fade`], in `seconds`, `delay` seconds from now.
    fn fade_for(&self, prop: Prop, to: Value, seconds: f32, delay: f32) -> Result<()> {
        let from = self.target(Prop::Opacity)[0];
        let (from, to_opacity) = if prop == Prop::Opacity {
            (from, to[0])
        } else {
            self.jump(prop, to)?;
            (0.0, from)
        };
        self.halt(Prop::Opacity)?;
        {
            let mut channels = self.0.channels.borrow_mut();
            let c = &mut channels[Prop::Opacity.index()];
            c.target = [to_opacity, 0.0, 0.0];
            c.base = c.target;
        }
        self.show(Prop::Opacity, [to_opacity, 0.0, 0.0])?;
        let total = delay + seconds;
        let fade = self.0.motion.keyframes(
            total,
            &[(0.0, from), (delay / total, from), (1.0, to_opacity)],
        )?;
        self.0.fades.set(self.0.fades.get() + 1);
        let me = Rc::downgrade(&self.0);
        let visual = self.0.visual.clone();
        self.0.motion.batch(
            move || visual.StartAnimation(&HSTRING::from("Opacity"), &fade),
            move || {
                if let Some(inner) = me.upgrade() {
                    inner.fades.set(inner.fades.get().saturating_sub(1));
                    Animated(inner).check_still();
                }
            },
        )
    }

    fn spring(&self, prop: Prop, to: Value, spring: Spring, delay: f32) -> Result<()> {
        let i = prop.index();
        let order = self.0.order.get();
        self.0.order.set(order + 1);
        let (k, delta, generation, attach, landed, base) = {
            let mut channels = self.0.channels.borrow_mut();
            let c = &mut channels[i];
            let delta = minus(to, c.target);
            if delta == [0.0; 3] {
                return Ok(());
            }
            let attach = !c.moving;
            if attach {
                c.base = c.target;
            }
            c.target = to;
            let k = match c.slots.iter().position(|s| !s.busy) {
                Some(k) => k,
                None => {
                    // The oldest change lands where it goes.
                    let (k, _) = c
                        .slots
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, s)| s.order)
                        .unwrap_or((0, &c.slots[0]));
                    c.base = plus(c.base, c.slots[k].delta);
                    k
                }
            };
            let landed = c.slots[k].busy;
            let slot = &mut c.slots[k];
            slot.delta = delta;
            slot.busy = true;
            slot.generation = slot.generation.wrapping_add(1);
            slot.order = order;
            c.moving = true;
            (k, delta, slot.generation, attach, landed, c.base)
        };
        let props = &self.0.props;
        if landed {
            props.StopAnimation(&progress(prop, k))?;
        }
        if attach || landed {
            self.put(prop, &base_name(prop), base)?;
        }
        if attach {
            for j in 0..SLOTS {
                if j != k {
                    self.put(prop, &delta_name(prop, j), [0.0; 3])?;
                    props.InsertScalar(&progress(prop, j), 0.0)?;
                }
            }
        }
        self.put(prop, &delta_name(prop, k), delta.map(|d| d / STEPS))?;
        props.InsertScalar(&progress(prop, k), 0.0)?;
        if attach {
            let sum = self.sum(prop)?;
            self.0
                .visual
                .StartAnimation(&HSTRING::from(prop.name()), &sum)?;
            self.0.motion.expression_started();
        }
        let animation = self.0.motion.spring(spring, Some(0.0), STEPS)?;
        if delay > 0.0 {
            animation.SetDelayTime(Duration::from_secs_f32(delay).into())?;
            animation.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        }
        let me = Rc::downgrade(&self.0);
        let props = props.clone();
        self.0.motion.batch(
            move || props.StartAnimation(&progress(prop, k), &animation),
            move || {
                if let Some(inner) = me.upgrade() {
                    tell(Animated(inner).landed(prop, k, generation));
                }
            },
        )
    }

    /// The change in slot `k` of `prop` has arrived.
    fn landed(&self, prop: Prop, k: usize, generation: u32) -> Result<()> {
        let i = prop.index();
        let (rest, base) = {
            let mut channels = self.0.channels.borrow_mut();
            let c = &mut channels[i];
            let slot = c.slots[k];
            if !slot.busy || slot.generation != generation {
                return Ok(());
            }
            c.base = plus(c.base, slot.delta);
            c.slots[k].busy = false;
            c.slots[k].delta = [0.0; 3];
            let rest = c.slots.iter().all(|s| !s.busy);
            if rest {
                // Exactly where it goes, whatever the sums rounded.
                c.base = c.target;
                c.moving = false;
            }
            (rest, c.base)
        };
        if rest {
            self.show(prop, base)?;
            self.0.visual.StopAnimation(&HSTRING::from(prop.name()))?;
            self.0.motion.expression_ended();
            self.check_still();
        } else {
            self.put(prop, &base_name(prop), base)?;
            self.put(prop, &delta_name(prop, k), [0.0; 3])?;
            self.0.props.InsertScalar(&progress(prop, k), 0.0)?;
        }
        Ok(())
    }

    /// The expression showing `prop`: its base plus every change times
    /// how far it has come.
    fn sum(&self, prop: Prop) -> Result<ExpressionAnimation> {
        let i = prop.index();
        if let Some(e) = &self.0.channels.borrow()[i].expression {
            return Ok(e.clone());
        }
        let key = prop.key();
        let mut text = format!("p.{key}b");
        for k in 0..SLOTS {
            text.push_str(&format!(" + p.{key}d{k} * p.{key}p{k}"));
        }
        let props: CompositionObject = self.0.props.cast()?;
        let e = self.0.motion.expression(&text, &[("p", &props)])?;
        self.0.channels.borrow_mut()[i].expression = Some(e.clone());
        Ok(e)
    }

    fn put(&self, prop: Prop, name: &HSTRING, v: Value) -> Result<()> {
        let props = &self.0.props;
        match prop {
            Prop::Offset | Prop::Scale => props.InsertVector3(
                name,
                Vector3 {
                    X: v[0],
                    Y: v[1],
                    Z: v[2],
                },
            ),
            Prop::Size => props.InsertVector2(name, Vector2 { X: v[0], Y: v[1] }),
            Prop::Opacity => props.InsertScalar(name, v[0]),
        }
    }

    /// Sets `prop` on the visual as it is.
    fn show(&self, prop: Prop, v: Value) -> Result<()> {
        show(&self.0.visual, prop, v)
    }

    fn check_still(&self) {
        if self.moving() {
            return;
        }
        let waiting = std::mem::take(&mut *self.0.still.borrow_mut());
        for f in waiting {
            f();
        }
    }
}

impl Drop for Inner {
    /// What still moves lands where it goes: no animation is left running
    /// for a visual nothing moves any more.
    fn drop(&mut self) {
        let channels = self.channels.get_mut();
        for prop in Prop::ALL {
            let c = &mut channels[prop.index()];
            if std::mem::take(&mut c.moving) {
                let _ = self.visual.StopAnimation(&HSTRING::from(prop.name()));
                let _ = show(&self.visual, prop, c.target);
                self.motion.expression_ended();
            }
        }
    }
}

/// Sets `prop` on `visual` as it is.
fn show(visual: &Visual, prop: Prop, v: Value) -> Result<()> {
    match prop {
        Prop::Offset => visual.SetOffset(Vector3 {
            X: v[0],
            Y: v[1],
            Z: v[2],
        }),
        Prop::Size => visual.SetSize(Vector2 { X: v[0], Y: v[1] }),
        Prop::Opacity => visual.SetOpacity(v[0]),
        Prop::Scale => visual.SetScale(Vector3 {
            X: v[0],
            Y: v[1],
            Z: v[2],
        }),
    }
}

fn base_name(prop: Prop) -> HSTRING {
    HSTRING::from(format!("{}b", prop.key()))
}

fn delta_name(prop: Prop, k: usize) -> HSTRING {
    HSTRING::from(format!("{}d{k}", prop.key()))
}

fn progress(prop: Prop, k: usize) -> HSTRING {
    HSTRING::from(format!("{}p{k}", prop.key()))
}

thread_local! {
    static ENDLESS_HELD: Cell<bool> = const { Cell::new(false) };
}

/// From now, the endless animations this thread starts (a spinner's turn,
/// a skeleton's pulse, a caret's blink) stand at their first frame
/// (`true`), or run again: pictures that must come out the same each time
/// (the golden-image tests).
pub fn hold_endless(held: bool) {
    ENDLESS_HELD.with(|h| h.set(held));
}

/// Starts `animation`, which runs without end, on `property` of `object`;
/// it stands at its first frame while [`hold_endless`] says so.
pub fn start_endless(
    object: &CompositionObject,
    property: &str,
    animation: &CompositionAnimation,
) -> Result<()> {
    let property = HSTRING::from(property);
    object.StartAnimation(&property, animation)?;
    if ENDLESS_HELD.with(Cell::get) {
        if let Ok(c) = object.TryGetAnimationController(&property) {
            c.Pause()?;
            c.SetProgress(0.0)?;
        }
    }
    Ok(())
}

/// When item `index` of a list starts, in seconds.
pub fn stagger(index: usize) -> f32 {
    index.min(STAGGER_ITEMS - 1) as f32 * STAGGER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::motion::POP;

    const TOKENS: [Spring; 4] = [SNAP, MOVE, POP, GENTLE];

    #[test]
    fn a_spring_starts_at_rest_and_ends_on_its_target() {
        for s in TOKENS {
            assert_eq!(s.progress(0.0), 0.0);
            assert!(s.state(1.0, 0.0, 0.0).1.abs() < 1e-6);
            assert!((s.progress(3.0) - 1.0).abs() < 1e-4, "{s:?}");
        }
    }

    #[test]
    fn the_state_solves_the_spring_equation() {
        // x'' = -2ζω x' - ω² x, checked by differences, under, at and over
        // critical damping, with a push.
        for s in [
            MOVE,
            SNAP,
            Spring {
                damping: 1.4,
                period: 0.3,
            },
        ] {
            let (w, z) = (s.omega(), s.damping);
            let h = 1e-3;
            for i in 1..200 {
                let t = i as f32 * 0.002;
                let (x, v) = s.state(1.0, -3.0, t);
                let (_, v1) = s.state(1.0, -3.0, t + h);
                let (_, v0) = s.state(1.0, -3.0, t - h);
                let a = (v1 - v0) / (2.0 * h);
                let want = -2.0 * z * w * v - w * w * x;
                assert!(
                    (a - want).abs() < 0.02 * want.abs().max(w * w),
                    "{s:?} at {t}: {a} vs {want}"
                );
                let (x1, _) = s.state(1.0, -3.0, t + h);
                let (x0, _) = s.state(1.0, -3.0, t - h);
                assert!(((x1 - x0) / (2.0 * h) - v).abs() < 0.01 * v.abs().max(1.0));
            }
        }
    }

    #[test]
    fn only_springs_under_critical_damping_overshoot() {
        let peak = |s: Spring| {
            (0..2000)
                .map(|i| s.progress(i as f32 * 0.0005))
                .fold(0.0, f32::max)
        };
        assert!(peak(SNAP) <= 1.0);
        assert!(peak(GENTLE) <= 1.0);
        // e^(-ζπ/√(1-ζ²)): 0.86 → 0.43 %, 0.72 → 3.8 %.
        assert!((peak(MOVE) - 1.0043).abs() < 0.001, "{}", peak(MOVE));
        assert!((peak(POP) - 1.0385).abs() < 0.001, "{}", peak(POP));
    }

    #[test]
    fn the_tokens_settle_in_about_their_period() {
        // Within 2 % of the target: none is still visibly moving after
        // 420 ms, and the order of the tokens is kept.
        let at = TOKENS.map(|s| s.settles(0.02));
        assert!(at.iter().all(|&t| t <= 0.42), "{at:?}");
        assert!(at[0] < at[1] && at[1] < at[3], "{at:?}");
    }

    #[test]
    fn a_spring_scaled_takes_that_share_of_the_time() {
        let s = POP.scaled(LEAVE_SHARE);
        for i in 0..50 {
            let t = i as f32 * 0.01;
            assert!((s.progress(t * 0.6) - POP.progress(t)).abs() < 1e-5);
        }
    }

    #[test]
    fn composition_gets_one_over_omega() {
        let p: Duration = SNAP.composition_period().into();
        assert!((p.as_secs_f32() - 0.120 / TAU).abs() < 1e-6);
    }

    #[test]
    fn lists_stagger_their_first_eight_items() {
        assert_eq!(stagger(0), 0.0);
        assert!((stagger(3) - 0.054).abs() < 1e-6);
        assert_eq!(stagger(7), stagger(20));
    }
}
