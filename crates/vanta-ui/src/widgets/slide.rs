//! Slide to confirm (`02` §5): a track with a thumb at its start edge, for
//! an action that cannot be taken back ("Reset everything", the
//! uninstaller). Dragged to the end of the track, or moved there with the
//! arrow keys a quarter of the way at a time, the action is confirmed;
//! let go short of it, the thumb springs back ([`Slide`]). The words on the
//! track fade as the thumb leaves the start, gone halfway, so that it
//! never runs over them. A click, Enter
//! or Space alone does nothing but shake the thumb: a refused action. Once
//! confirmed it stays at the end, saying so, until the app starts it again
//! ([`SlideConfirm::reset`]).
//!
//! To assistive technology it is a slider from 0 to 100, how far along the
//! thumb is, named by what it does: set to 100 it confirms, as a drag to
//! the end does.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{h, Interface, Result};
use windows::UI::Composition::{CompositionPropertySet, ContainerVisual, SpriteVisual};

use super::{
    disabled, muted, pixel, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin, Plate,
    Range, Role, Widget,
};
use crate::icon::Icon;
use crate::input::{Event, Interactive, Key, Mods, Value};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::micro::{shake, Slide};
use crate::scene::Scene;
use crate::text::{Style, TextAlign};
use crate::tokens::icon::BOX;
use crate::tokens::widget::{BUTTON_LARGE, BUTTON_PAD_LARGE, ICON_GAP, SLIDE_INSET, SLIDE_WIDTH};
use crate::tokens::{status, text_on, BG_INSET, DANGER, LINE_SUBTLE, TEXT_SECONDARY};
use crate::window::Window;

/// The thumb's side: the track's height less its inset at either side.
const THUMB: f32 = BUTTON_LARGE - 2.0 * SLIDE_INSET;

/// A slide to confirm (see the module). Cloning gives another handle to
/// the same one.
#[derive(Clone)]
pub struct SlideConfirm(Rc<Inner>);

struct Inner {
    base: Base,
    /// What it does, to assistive technology ("Reset everything").
    name: String,
    /// What the track says: what to do ("Slide to reset"), and that it is
    /// done ("Confirmed").
    label: String,
    done: String,
    description: RefCell<String>,
    /// It reached the end of its track.
    confirmed: Cell<bool>,
    shown: RefCell<Option<Shown>>,
    on_confirm: Handler<()>,
}

struct Shown {
    plate: Plate,
    texts: Drawing,
    /// The thumb: its holder (moved along the track by `slide`), and in it
    /// the knob (shaken when a click is refused) with its plate and arrow.
    knob: ContainerVisual,
    disc: SpriteVisual,
    arrow: SpriteVisual,
    slide: Slide,
    /// What the words' fade reads: where the thumb starts (`start`), half
    /// its travel (`half`), and whether it is confirmed (`done`, 0 or 1).
    fade: CompositionPropertySet,
}

impl SlideConfirm {
    /// A slide named `name` whose track says `label`, and `done` once it
    /// is confirmed; 240 DIP long, 40 high.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        label: &str,
        done: &str,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(SLIDE_WIDTH, BUTTON_LARGE))),
            Props::default(),
        );
        let base = Base::new(cx, node, BUTTON_LARGE / 2.0)?;
        // A drag moves the thumb: the track stays where the pointer found
        // it (a slider's way).
        base.without_shrink();
        Ok(Self(Rc::new(Inner {
            base,
            name: name.to_owned(),
            label: label.to_owned(),
            done: done.to_owned(),
            description: RefCell::default(),
            confirmed: Cell::new(false),
            shown: RefCell::default(),
            on_confirm: Handler::default(),
        })))
    }

    /// Said of it to assistive technology after its name.
    pub fn describe(self, description: &str) -> Self {
        *self.0.description.borrow_mut() = description.to_owned();
        self
    }

    /// Runs `f` when it is confirmed.
    pub fn on_confirm(&self, f: impl Fn() + 'static) {
        self.0.on_confirm.set(move |()| f());
    }

    /// Whether it reached the end of its track.
    pub fn confirmed(&self) -> bool {
        self.0.confirmed.get()
    }

    /// How far along its track the thumb is, 0 to 1.
    pub fn progress(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map_or(0.0, |s| s.slide.progress())
    }

    /// The thumb goes back to the start, not confirmed.
    pub fn reset(&self) -> Result<()> {
        let me = &self.0;
        let was = me.confirmed.replace(false);
        if let Some(s) = me.shown.borrow().as_ref() {
            s.slide.reset()?;
            s.fade.InsertScalar(h!("done"), 0.0)?;
            if was {
                s.texts.repaint()?;
            }
        }
        Ok(())
    }

    /// Shakes the thumb, as a click on it does: the app's answer to a
    /// press beside it (its row's), which cannot confirm it either.
    pub fn refuse(&self) -> Result<()> {
        if self.0.confirmed.get() || !self.0.base.enabled() {
            return Ok(());
        }
        self.0.refuse()
    }

    pub fn enabled(&self) -> bool {
        self.0.base.enabled()
    }

    /// Enables or disables it; the app gives the window a new map.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }
}

impl Inner {
    /// The thumb's plate and its arrow's colour.
    fn thumb(&self) -> (Look, crate::tokens::Color) {
        let cx = &self.base.cx;
        if !self.base.enabled() {
            return (disabled(cx, THUMB / 2.0), muted(cx));
        }
        let fill = status(DANGER, cx.theme);
        (Look::new(THUMB / 2.0, fill, None).flat(), text_on(fill))
    }

    /// The track's plate.
    fn track(&self) -> Look {
        let cx = &self.base.cx;
        Look::new(
            BUTTON_LARGE / 2.0,
            cx.colour(BG_INSET),
            Some(cx.colour(LINE_SUBTLE)),
        )
    }

    /// Draws it again for a new state.
    fn restyle(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        s.plate.set_look(cx, self.track())?;
        s.plate.hover(self.base.hovered(), false)?;
        let (look, colour) = self.thumb();
        s.disc.SetBrush(&cx.plate(look, false)?)?;
        s.arrow.SetBrush(&cx.icon(Icon::ArrowRight, colour, BOX)?)?;
        s.texts.repaint()
    }

    /// Where the thumb rests and how far it travels, for its size now.
    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        s.texts.resize(cx, (w, h))?;
        let start = cx.snap(cx.x(SLIDE_INSET, THUMB, w));
        let travel = (w - 2.0 * SLIDE_INSET - THUMB).max(0.0);
        s.fade.InsertScalar(h!("start"), start)?;
        s.fade.InsertScalar(h!("half"), (travel / 2.0).max(1.0))?;
        s.slide.set_track(v3(start, cx.snap(SLIDE_INSET)), travel)
    }

    /// The words on the track, clear of the thumb: after it at the start,
    /// before it at the end once confirmed.
    fn paint(
        me: &Weak<Inner>,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        size: windows::Foundation::Size,
    ) -> Result<()> {
        let Some(me) = me.upgrade() else {
            return Ok(());
        };
        let cx = &me.base.cx;
        let (w, h) = (size.Width, size.Height);
        let done = me.confirmed.get();
        let thumb = SLIDE_INSET + THUMB + ICON_GAP;
        let (from_start, from_end) = if done {
            (BUTTON_PAD_LARGE, thumb)
        } else {
            (thumb, BUTTON_PAD_LARGE)
        };
        let room = (w - from_start - from_end).max(0.0);
        let text = if done { &me.done } else { &me.label };
        let colour = if me.base.enabled() {
            cx.colour(TEXT_SECONDARY)
        } else {
            muted(cx)
        };
        let layout = cx.text.layout(
            text,
            Style::BODY_STRONG,
            cx.para().single_line().align(TextAlign::Center),
            room,
        )?;
        let px = pixel(dc);
        let snap = |v: f32| (v / px).round() * px;
        layout.draw(
            dc,
            snap(cx.x(from_start, room, w)),
            snap((h - layout.size().h) / 2.0),
            colour,
        )
    }

    /// The thumb moved: at the end it is confirmed, the track says so and
    /// the app is told.
    fn moved(this: &Rc<Inner>, confirmed: bool) -> Result<()> {
        if confirmed && !this.confirmed.replace(true) {
            if let Some(s) = this.shown.borrow().as_ref() {
                s.fade.InsertScalar(h!("done"), 1.0)?;
                s.texts.repaint()?;
            }
            this.on_confirm.call(());
        }
        Ok(())
    }

    /// A click, Enter or Space alone: the thumb shakes.
    fn refuse(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            shake(self.base.cx.motion(), &s.knob.cast()?)?;
        }
        Ok(())
    }
}

impl Widget for SlideConfirm {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, me.track())?;
        let weak = Rc::downgrade(me);
        let texts = Drawing::new(
            &cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| Inner::paint(&weak, dc, size)),
        )?;
        let holder = cx.ui.compositor().CreateContainerVisual()?;
        holder.SetSize(v2(THUMB, THUMB))?;
        me.base.root.Children()?.InsertAtTop(&holder)?;
        let knob = cx.container(&holder)?;
        let (look, colour) = me.thumb();
        let disc = cx.layer(&knob, &cx.plate(look, false)?)?;
        let arrow = cx.sprite(&knob, &cx.icon(Icon::ArrowRight, colour, BOX)?, (BOX, BOX))?;
        let inset = (THUMB - BOX) / 2.0;
        arrow.SetOffset(v3(inset, inset))?;
        let slide = Slide::new(
            cx.motion(),
            &holder.cast()?,
            v3(0.0, 0.0),
            0.0,
            cx.direction,
        )?;
        // The words follow the thumb on the compositor: whole at the start,
        // gone halfway, whole again once confirmed.
        let fade = cx.ui.compositor().CreatePropertySet()?;
        fade.InsertScalar(h!("start"), 0.0)?;
        fade.InsertScalar(h!("half"), 1.0)?;
        fade.InsertScalar(h!("done"), 0.0)?;
        let words = cx.motion().expression(
            "Max(p.done, 1 - Clamp(Abs(h.Offset.X - p.start) / p.half, 0, 1))",
            &[("h", &holder.cast()?), ("p", &fade.cast()?)],
        )?;
        texts.visual().StartAnimation(h!("Opacity"), &words)?;
        *me.shown.borrow_mut() = Some(Shown {
            plate,
            texts,
            knob,
            disc,
            arrow,
            slide,
            fade,
        });
        me.restyle()?;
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

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = me.base.node;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        let slide = |f: &dyn Fn(&Slide) -> Result<bool>| -> Result<bool> {
            match me.shown.borrow().as_ref() {
                Some(s) => f(&s.slide),
                None => Ok(false),
            }
        };
        match *event {
            Event::DragStart(n) if n == node => {
                slide(&|s| {
                    s.grab();
                    Ok(false)
                })?;
            }
            Event::Drag(n, (dx, _)) if n == node => {
                slide(&|s| s.drag(dx).map(|_| false))?;
            }
            Event::DragEnd(n, cancelled) if n == node => {
                let confirmed = slide(&|s| {
                    if !cancelled {
                        return s.release();
                    }
                    if !s.confirmed() {
                        s.reset()?;
                    }
                    Ok(s.confirmed())
                })?;
                Inner::moved(me, confirmed)?;
            }
            Event::Key(Some(n), chord)
                if n == node
                    && chord.mods == Mods::NONE
                    && (chord.key == Key::LEFT || chord.key == Key::RIGHT) =>
            {
                let forward = (chord.key == Key::RIGHT) != me.base.cx.rtl();
                let confirmed = slide(&|s| s.step(forward))?;
                Inner::moved(me, confirmed)?;
            }
            // As a drag there would: from assistive technology.
            Event::SetValue(n, Value::Number(v)) if n == node => {
                let confirmed = slide(&|s| s.set((v / 100.0) as f32))?;
                Inner::moved(me, confirmed)?;
            }
            Event::Invoke(n, _) if n == node => {
                if !me.confirmed.get() {
                    me.refuse()?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        a.description = me.description.borrow().clone();
        a.enabled = me.base.enabled();
        let at = me
            .shown
            .borrow()
            .as_ref()
            .map_or(0.0, |s| s.slide.progress());
        a.range = Some(Range {
            min: 0.0,
            max: 100.0,
            value: f64::from(at * 100.0).round(),
            step: 25.0,
        });
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}
