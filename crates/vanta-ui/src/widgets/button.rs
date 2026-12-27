//! Buttons (`02` §7): [`Button`] (primary, secondary, ghost, danger; 32 or
//! 40 DIP high; a leading icon; a trailing slide arrow on a primary "go"
//! button) and [`IconButton`] (an icon alone, named for assistive
//! technology and its tooltip).
//!
//! WAI-ARIA's button: Enter and Space invoke it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::{
    centred, disabled, muted, neutral, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin,
    Plate, Role, Widget, CLEAR,
};
use crate::icon::{draw, Icon};
use crate::input::{By, Event, Interactive};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::micro::{Hold, SlideArrow};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::widget::{
    BUTTON_LARGE, BUTTON_PAD_LARGE, BUTTON_PAD_SMALL, BUTTON_SMALL, ICON_GAP,
};
use crate::tokens::{radius, status, text_on, Color, DANGER, TEXT_PRIMARY};
use crate::window::Window;

/// How a button looks (`02` §7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// The accent: the one action a surface is for.
    Primary,
    /// A neutral plate.
    Secondary,
    /// No plate until the pointer is over it.
    Ghost,
    /// `danger`: an action that removes or resets.
    Danger,
}

/// A button (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Button(Rc<Inner>);

/// A handle to a button that does not keep it (see [`Button::downgrade`]).
#[derive(Clone)]
pub struct WeakButton(Weak<Inner>);

impl WeakButton {
    /// The button, while its window keeps it.
    pub fn upgrade(&self) -> Option<Button> {
        self.0.upgrade().map(Button)
    }
}

struct Inner {
    base: Base,
    variant: Variant,
    large: Cell<bool>,
    label: RefCell<String>,
    icon: Cell<Option<Icon>>,
    /// An icon button: square, the icon alone; its name is for assistive
    /// technology.
    square: bool,
    arrow: Cell<bool>,
    description: RefCell<String>,
    /// Its name for assistive technology when not its label
    /// ([`Button::named`]).
    name: RefCell<Option<String>>,
    access_key: Cell<Option<char>>,
    /// It is held to confirm (see [`Button::hold`]).
    hold: Cell<bool>,
    /// The ring that fills while it is held, and the size it was made for.
    ring: RefCell<Option<(Hold, (f32, f32))>>,
    shown: RefCell<Option<Shown>>,
    on_invoke: Handler<()>,
}

struct Shown {
    plate: Plate,
    /// Its icon and label, drawn; none on an icon button.
    drawing: Option<Drawing>,
    /// An icon button's icon: the drawing every icon of its kind and
    /// colour shares ([`Context::icon`]), as the slide arrow's, not a
    /// surface of its own (on WARP each surface is about 130 KB of private
    /// bytes, whatever its size: a grid of icon buttons made one each).
    icon: Option<SpriteVisual>,
    /// The slide arrow: its holder (placed by the button), its sprite
    /// (moved by the arrow).
    arrow: Option<(ContainerVisual, SpriteVisual, SlideArrow)>,
}

impl Button {
    /// A button reading `label`, 32 DIP high.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, label: &str, variant: Variant) -> Result<Self> {
        Self::make(cx, tree, label, None, variant, false)
    }

    fn make(
        cx: &Rc<Context>,
        tree: &mut Tree,
        label: &str,
        icon: Option<Icon>,
        variant: Variant,
        square: bool,
    ) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        let inner = Rc::new(Inner {
            base: Base::control(cx, node, radius::SM)?,
            variant,
            large: Cell::new(false),
            label: RefCell::new(label.to_owned()),
            icon: Cell::new(icon),
            square,
            arrow: Cell::new(false),
            description: RefCell::default(),
            name: RefCell::default(),
            access_key: Cell::new(None),
            hold: Cell::new(false),
            ring: RefCell::default(),
            shown: RefCell::default(),
            on_invoke: Handler::default(),
        });
        let weak = Rc::downgrade(&inner);
        tree.set_kind(
            node,
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                weak.upgrade().map_or(Size::ZERO, |b| b.measure())
            }))),
        );
        Ok(Self(inner))
    }

    /// 40 DIP high.
    pub fn large(self) -> Self {
        self.0.large.set(true);
        self
    }

    /// With `icon` before its label.
    pub fn icon(self, icon: Icon) -> Self {
        self.0.icon.set(Some(icon));
        self
    }

    /// It is held for 700 ms to confirm (`02` §5, a destructive action): a
    /// ring fills along its edge while it is held down (with the pointer,
    /// or Space), and full, it is invoked; let go sooner, the ring empties
    /// and nothing happens. A click or Enter alone does nothing.
    pub fn hold(self) -> Self {
        self.0.hold.set(true);
        self
    }

    /// Whether it is held to confirm.
    pub fn holds(&self) -> bool {
        self.0.hold.get()
    }

    /// Its ring is empty again (a dialog opened again).
    pub fn reset_hold(&self) -> Result<()> {
        if let Some((ring, _)) = self.0.ring.borrow().as_ref() {
            ring.reset()?;
        }
        Ok(())
    }

    /// With an arrow after its label that steps forward while the pointer
    /// is over it (`02` §5: a primary "go" button).
    pub fn arrow(self) -> Self {
        self.0.arrow.set(true);
        self
    }

    /// Said of it to assistive technology, and shown as its tooltip.
    pub fn describe(self, description: &str) -> Self {
        *self.0.description.borrow_mut() = description.to_owned();
        self
    }

    pub fn description(&self) -> String {
        self.0.description.borrow().clone()
    }

    /// Its name for assistive technology, in place of its label: a button
    /// whose label others beside it share says what it is for ("Fix,
    /// Widgets panel"; axe-windows' SiblingUniqueAndFocusable).
    pub fn named(self, name: &str) -> Self {
        *self.0.name.borrow_mut() = Some(name.to_owned());
        self
    }

    /// The key that invokes it with Alt (`input`'s access keys).
    pub fn set_access_key(&self, key: Option<char>) {
        self.0.access_key.set(key);
    }

    /// A handle that does not keep the button: for what outlives its
    /// window (a mode whose button follows it from elsewhere).
    pub fn downgrade(&self) -> WeakButton {
        WeakButton(Rc::downgrade(&self.0))
    }

    /// Runs `f` when it is invoked.
    pub fn on_invoke(&self, f: impl Fn() + 'static) {
        self.0.on_invoke.set(move |()| f());
    }

    pub fn label(&self) -> String {
        self.0.label.borrow().clone()
    }

    /// Reads `label` from now on (laid out again).
    pub fn set_label(&self, label: &str) -> Result<()> {
        if *self.0.label.borrow() == label {
            return Ok(());
        }
        *self.0.label.borrow_mut() = label.to_owned();
        // A square one's label is its name alone: its size stays.
        if !self.0.square {
            let node = self.0.base.node;
            self.0.base.cx.change_tree(move |tree| {
                let props = tree.props(node);
                tree.set_props(node, props);
            });
        }
        if let Some(s) = self.0.shown.borrow().as_ref() {
            self.0.repaint(s, self.0.style().1)?;
        }
        Ok(())
    }

    /// Shows `icon` from now on (a virtual grid's cell filled again).
    pub fn set_icon(&self, icon: Icon) -> Result<()> {
        let had = self.0.icon.replace(Some(icon));
        if had == Some(icon) {
            return Ok(());
        }
        if had.is_none() && !self.0.square {
            let node = self.0.base.node;
            self.0.base.cx.change_tree(move |tree| {
                let props = tree.props(node);
                tree.set_props(node, props);
            });
        }
        if let Some(s) = self.0.shown.borrow().as_ref() {
            self.0.repaint(s, self.0.style().1)?;
        }
        Ok(())
    }

    /// What its tooltip shows and assistive technology reads after its
    /// name, from now on.
    pub fn set_description(&self, description: &str) {
        *self.0.description.borrow_mut() = description.to_owned();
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

    /// Whether its arrow is forward of its place, DIPs.
    pub fn arrow_step(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.arrow.as_ref())
            .map_or(0.0, |(_, _, a)| a.step())
    }

    /// Whether its plate shows hovered.
    pub fn shows_hover(&self) -> bool {
        self.0
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.plate.shows_hover())
    }

    fn invoke(&self) {
        self.0.on_invoke.call(());
    }
}

/// A button showing an icon alone (`02` §7), square, 32 or 40 DIP:
/// `name` is what assistive technology reads and its tooltip shows.
pub struct IconButton;

impl IconButton {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        icon: Icon,
        name: &str,
        variant: Variant,
    ) -> Result<Button> {
        let b = Button::make(cx, tree, name, Some(icon), variant, true)?;
        *b.0.description.borrow_mut() = name.to_owned();
        Ok(b)
    }
}

impl Inner {
    fn height(&self) -> f32 {
        if self.large.get() {
            BUTTON_LARGE
        } else {
            BUTTON_SMALL
        }
    }

    fn pad(&self) -> f32 {
        if self.large.get() {
            BUTTON_PAD_LARGE
        } else {
            BUTTON_PAD_SMALL
        }
    }

    /// What it holds, from its start edge: (its width, where the label
    /// starts).
    fn content(&self) -> (f32, f32) {
        if self.square {
            return (BOX, 0.0);
        }
        let cx = &self.base.cx;
        let label = cx.measure(&self.label.borrow(), Style::BODY_STRONG);
        let lead = if self.icon.get().is_some() {
            BOX + ICON_GAP
        } else {
            0.0
        };
        let trail = if self.arrow.get() {
            ICON_GAP + BOX
        } else {
            0.0
        };
        (lead + label + trail, lead)
    }

    fn measure(&self) -> Size {
        let h = self.height();
        if self.square {
            return Size::new(h, h);
        }
        Size::new(self.content().0 + 2.0 * self.pad(), h)
    }

    /// Its plate at rest, its text's colour.
    fn style(&self) -> (Look, Color) {
        let cx = &self.base.cx;
        let corner = radius::SM;
        let ghost = Look::new(corner, CLEAR, None);
        if !self.base.enabled() {
            let look = match self.variant {
                Variant::Ghost => ghost,
                Variant::Secondary => neutral(cx, corner, false),
                Variant::Primary | Variant::Danger => disabled(cx, corner),
            };
            return (look, muted(cx));
        }
        // A filled button takes the lift alone under the pointer: a grey
        // edge round a colour reads as a halo (Windows 11's accent
        // buttons change their fill only).
        match self.variant {
            Variant::Primary => (
                Look::new(corner, cx.accent, None).flat(),
                text_on(cx.accent),
            ),
            Variant::Secondary => (neutral(cx, corner, true), cx.colour(TEXT_PRIMARY)),
            Variant::Ghost => (ghost, cx.colour(TEXT_PRIMARY)),
            Variant::Danger => {
                let fill = status(DANGER, cx.theme);
                (Look::new(corner, fill, None).flat(), text_on(fill))
            }
        }
    }

    /// Draws it again for a new state.
    fn restyle(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (look, colour) = self.style();
        s.plate.set_look(cx, look)?;
        s.plate.hover(self.base.hovered(), false)?;
        self.repaint(s, colour)?;
        if let Some((_, sprite, _)) = &s.arrow {
            sprite.SetBrush(&cx.icon(Icon::ArrowRight, colour, BOX)?)?;
        }
        Ok(())
    }

    /// Shows its icon and label again, in `colour`: painted again, or an
    /// icon button's icon from the shared drawing of that colour.
    fn repaint(&self, s: &Shown, colour: Color) -> Result<()> {
        if let Some(drawing) = &s.drawing {
            drawing.repaint()?;
        }
        if let (Some(sprite), Some(icon)) = (&s.icon, self.icon.get()) {
            sprite.SetBrush(&self.base.cx.icon(icon, colour, BOX)?)?;
        }
        Ok(())
    }

    /// Where its parts go in a frame of `size`.
    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        if let Some(drawing) = &s.drawing {
            drawing.resize(cx, (w, h))?;
        }
        if let Some(sprite) = &s.icon {
            // Where `paint` would draw it: centred, on whole pixels.
            let x = cx.x(((w - BOX) / 2.0).max(0.0), BOX, w);
            sprite.SetOffset(v3(cx.snap(x), cx.snap((h - BOX) / 2.0)))?;
        }
        if self.hold.get() {
            let mut ring = self.ring.borrow_mut();
            if ring.as_ref().is_none_or(|(_, at)| *at != (w, h)) {
                if let Some((old, _)) = ring.take() {
                    self.base.root.Children()?.Remove(old.visual())?;
                }
                let (_, colour) = self.style();
                let hold = Hold::new(&cx.ui, v2(w, h), radius::SM, colour, cx.direction)?;
                self.base.root.Children()?.InsertAtTop(hold.visual())?;
                *ring = Some((hold, (w, h)));
            }
        }
        if let Some((holder, _, _)) = &s.arrow {
            let (content, _) = self.content();
            let start = ((w - content) / 2.0).max(0.0);
            let x = cx.x(start + content - BOX, BOX, w);
            holder.SetOffset(v3(cx.snap(x), cx.snap((h - BOX) / 2.0)))?;
        }
        Ok(())
    }

    fn paint(
        me: &Weak<Inner>,
        dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext,
        size: windows::Foundation::Size,
    ) -> Result<()> {
        let Some(me) = me.upgrade() else {
            return Ok(());
        };
        let cx = &me.base.cx;
        let (_, colour) = me.style();
        let (w, h) = (size.Width, size.Height);
        let (content, label_at) = me.content();
        let start = ((w - content) / 2.0).max(0.0);
        let snap = |v: f32| cx.snap(v);
        if let Some(icon) = me.icon.get() {
            let x = cx.x(start, BOX, w);
            draw(
                dc,
                icon,
                (snap(x), snap((h - BOX) / 2.0)),
                BOX,
                colour,
                cx.direction,
            )?;
        }
        if me.square {
            return Ok(());
        }
        let label = me.label.borrow();
        let lw = cx.measure(&label, Style::BODY_STRONG);
        let x = cx.x(start + label_at, lw, w);
        centred(
            cx,
            dc,
            &label,
            Style::BODY_STRONG,
            colour,
            (x + lw / 2.0, h / 2.0),
        )
    }
}

impl Widget for Button {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let (look, colour) = me.style();
        let plate = Plate::new(&cx, &me.base.root, look)?;
        let (drawing, icon) = match me.icon.get() {
            Some(icon) if me.square => {
                let brush = cx.icon(icon, colour, BOX)?;
                (None, Some(cx.sprite(&me.base.root, &brush, (BOX, BOX))?))
            }
            _ => {
                let weak = Rc::downgrade(me);
                let drawing = Drawing::new(
                    &cx,
                    &me.base.root,
                    me.base.size(),
                    Box::new(move |dc, size| Inner::paint(&weak, dc, size)),
                )?;
                (Some(drawing), None)
            }
        };
        let arrow = if me.arrow.get() && !me.square {
            let holder = cx.ui.compositor().CreateContainerVisual()?;
            me.base.root.Children()?.InsertAtTop(&holder)?;
            let (_, colour) = me.style();
            let sprite = cx.sprite(
                &holder,
                &cx.icon(Icon::ArrowRight, colour, BOX)?,
                (BOX, BOX),
            )?;
            let slide = SlideArrow::new(cx.motion(), &sprite.cast()?, v3(0.0, 0.0), cx.direction)?;
            Some((holder, sprite, slide))
        } else {
            None
        };
        *me.shown.borrow_mut() = Some(Shown {
            plate,
            drawing,
            icon,
            arrow,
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
                access_key: self.0.access_key.get(),
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        // Greyed while it was held, it is still let go of.
        let let_go = me.hold.get() && matches!(event, Event::Press(_, false));
        if !me.base.enabled() && !let_go {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
                if let Some((_, _, arrow)) = &s.arrow {
                    arrow.hover(on)?;
                }
            }
            Ok(())
        };
        if me.hold.get() {
            match *event {
                Event::Press(n, on) if n == me.base.node => {
                    me.base.press(on)?;
                    if let Some((ring, _)) = me.ring.borrow().as_ref() {
                        if !on && ring.confirmed() {
                            ring.reset()?;
                        } else {
                            let weak = Rc::downgrade(&self.0);
                            ring.press(on, move || {
                                if let Some(me) = weak.upgrade() {
                                    Button(me).invoke();
                                }
                            })?;
                        }
                    }
                    return Ok(true);
                }
                Event::Invoke(n, by) if n == me.base.node => {
                    // Asked for by name, not hit by a slip: there is nothing
                    // to hold.
                    if by == By::Automation {
                        self.invoke();
                    }
                    return Ok(true);
                }
                _ => {}
            }
        }
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Focus(n, on) if n == me.base.node => {
                // A "go" button's arrow comes forward with the focus ring
                // too, as with the pointer.
                if let Some(s) = me.shown.borrow().as_ref() {
                    if let Some((_, _, arrow)) = &s.arrow {
                        arrow.hover(on || me.base.hovered())?;
                    }
                }
                Ok(true)
            }
            Event::Invoke(n, _) if n == me.base.node => {
                self.invoke();
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let name = me.name.borrow().clone();
        let mut a = Access::new(
            me.base.node,
            Role::Button,
            name.unwrap_or_else(|| me.label.borrow().clone()),
        );
        a.description = if me.square {
            String::new()
        } else {
            me.description.borrow().clone()
        };
        a.enabled = me.base.enabled();
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
            if let Some((_, _, arrow)) = &s.arrow {
                arrow.hover(me.base.hovered() || pin == Some(Pin::Focus))?;
            }
        }
        Ok(())
    }
}
