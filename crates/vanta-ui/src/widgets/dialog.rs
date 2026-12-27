//! Surfaces over the page that hold the app's content or ask it something
//! (`02` §7), on `bg.overlay` (`02` §1), in the window's [`Layer`]:
//!
//! - a [`Popover`] under the element it opens from (over it when there is
//!   no room), `r.md`, closed by a press outside it or Escape;
//! - a [`Dialog`] in the middle of the window, `r.lg`, modal over the
//!   scrim (`02` §4: the window's content blurred 8 DIP under `#000` at
//!   50 %): a title (`title`), a body and up to three actions as wide as
//!   each other, between 320 and 548 DIP wide (Windows 11's content
//!   dialogs). A danger action is held for 700 ms to confirm. Escape or an
//!   action closes it; the focus goes to its last action that is not a
//!   danger one (its "cancel");
//! - a [`Sheet`] along the window's end edge, 420 DIP wide, as tall as the
//!   window, `r.lg`, over the scrim, closed by a press outside it or
//!   Escape.
//!
//! The focus goes back to where it was when any of them closes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::Result;
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::ContainerVisual;

use super::button::{Button, Variant};
use super::layer::{Layer, Modality, Place, Popup, Style as PopupStyle};
use super::{Access, Context, Drawing, Handler, Role, Widget};
use crate::glass::{Kind as GlassKind, Material};
use crate::input::{Event, Interactive};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::widget::{
    DIALOG_ACTIONS, DIALOG_ACTIONS_GAP, DIALOG_MAX, DIALOG_MIN, DIALOG_TITLE_GAP, SHEET,
};
use crate::tokens::{radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::window::Window;

fn solid() -> Material {
    Material::new(GlassKind::Solid)
}

/// A popover (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Popover(Rc<SurfaceInner>);

/// A sheet (see the module). Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Sheet(Rc<SurfaceInner>);

struct SurfaceInner {
    popup: Popup,
    name: String,
}

impl Popover {
    /// A popover in `layer` holding `content` (a node not in the tree yet);
    /// `name` is what it is to assistive technology.
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        content: NodeId,
        name: &str,
    ) -> Result<Self> {
        let popup = Popup::new(
            cx,
            layer,
            tree,
            content,
            PopupStyle {
                pad: Insets::all(space::CARD_PADDING),
                modality: Modality::Light,
                scrim: false,
                material: solid(),
                radius: radius::MD,
                // In the window, as WinUI's flyouts.
                apart: false,
            },
        )?;
        Ok(Self(Rc::new(SurfaceInner {
            popup,
            name: name.to_owned(),
        })))
    }

    /// A bar of controls beside what the user works on in the window
    /// ([`Modality::Free`]): only the app closes it, and what is around it
    /// stays usable. Its content is `pad` in from its edges; it opens and
    /// moves with [`Popover::stand`].
    pub fn free(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        content: NodeId,
        name: &str,
        pad: f32,
    ) -> Result<Self> {
        let popup = Popup::new(
            cx,
            layer,
            tree,
            content,
            PopupStyle {
                pad: Insets::all(pad),
                modality: Modality::Free,
                scrim: false,
                material: solid(),
                radius: radius::MD,
                apart: false,
            },
        )?;
        Ok(Self(Rc::new(SurfaceInner {
            popup,
            name: name.to_owned(),
        })))
    }

    /// Its plate lets the pointer through to what is under it; what it
    /// holds still takes it.
    pub fn let_through(&self) {
        self.0.popup.let_through();
    }

    /// Opens it at `place`, or, open, moves it there; the focus stays
    /// where it is.
    pub fn stand(&self, window: &Window, place: Place) {
        if self.is_open() {
            self.0.popup.move_to(place);
        } else {
            self.0.popup.open(window, place, None, false);
        }
    }

    /// Opens it under `anchor` (DIPs, in the window); the focus goes to
    /// `focus`, shown when opened from the keyboard.
    pub fn open(&self, window: &Window, anchor: Rect, focus: Option<NodeId>, keyboard: bool) {
        self.0
            .popup
            .open(window, Place::Below(anchor), focus, keyboard);
    }

    pub fn close(&self) -> Result<()> {
        self.0.popup.close()
    }

    pub fn is_open(&self) -> bool {
        self.0.popup.is_open()
    }

    /// `f` is called when it closes.
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.popup.on_close(f);
    }

    pub fn popup(&self) -> &Popup {
        &self.0.popup
    }
}

impl Sheet {
    /// A sheet in `layer` holding `content` (a node not in the tree yet),
    /// which is given the sheet's width; `name` is what it is to assistive
    /// technology.
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        content: NodeId,
        name: &str,
    ) -> Result<Self> {
        let pad = space::CARD_PADDING;
        let inner = SHEET - 2.0 * pad;
        // As tall as the sheet: what it holds may give a part of it the
        // room left (`Props::flex`), a scroll view under a fixed head.
        let column = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props {
                min: Size::new(inner, 0.0),
                max: Size::new(inner, f32::INFINITY),
                align: Some((Align::Stretch, Align::Stretch)),
                ..Props::default()
            },
        );
        tree.append(column, content);
        let popup = Popup::new(
            cx,
            layer,
            tree,
            column,
            PopupStyle {
                pad: Insets::all(pad),
                modality: Modality::Light,
                scrim: true,
                material: solid(),
                radius: radius::LG,
                apart: false,
            },
        )?;
        Ok(Self(Rc::new(SurfaceInner {
            popup,
            name: name.to_owned(),
        })))
    }

    /// Opens it; the focus goes to `focus`, shown when opened from the
    /// keyboard.
    pub fn open(&self, window: &Window, focus: Option<NodeId>, keyboard: bool) {
        self.0.popup.open(window, Place::End, focus, keyboard);
    }

    /// Opens it standing there at once: it was open when its window was
    /// built again ([`Popup::open_still`]).
    pub fn open_still(&self, window: &Window, focus: Option<NodeId>) {
        self.0.popup.open_still(window, Place::End, focus, false);
    }

    pub fn close(&self) -> Result<()> {
        self.0.popup.close()
    }

    pub fn is_open(&self) -> bool {
        self.0.popup.is_open()
    }

    /// `f` is called when it closes.
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.popup.on_close(f);
    }

    pub fn popup(&self) -> &Popup {
        &self.0.popup
    }
}

impl SurfaceInner {
    fn access(&self, role: Role, out: &mut Vec<Access>) {
        if self.popup.is_open() {
            out.push(Access::new(self.popup.frame(), role, self.name.clone()));
        }
    }
}

macro_rules! surface_widget {
    ($t:ty, $role:expr) => {
        impl Widget for $t {
            fn node(&self) -> NodeId {
                self.0.popup.surface()
            }

            fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
                self.0.popup.show(tree, scene)
            }

            fn place(&self, tree: &Tree) -> Result<()> {
                self.0.popup.place(tree)
            }

            fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
                self.0.popup.interactive(map);
            }

            fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
                self.0.popup.input(event)
            }

            fn access(&self, out: &mut Vec<Access>) {
                self.0.access($role, out);
            }
        }
    };
}

surface_widget!(Popover, Role::Group);
surface_widget!(Sheet, Role::Dialog);

/// A dialog (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Dialog(Rc<DialogInner>);

struct DialogInner {
    me: Weak<DialogInner>,
    cx: Rc<Context>,
    popup: Popup,
    /// The text over the actions: as wide as [`DialogInner::size`] says.
    column: NodeId,
    text: NodeId,
    /// What it holds between its text and its actions ([`Dialog::holding`]).
    held: std::cell::Cell<Option<NodeId>>,
    title: String,
    body: String,
    actions: Vec<Button>,
    shown: RefCell<Option<(ContainerVisual, Drawing)>>,
    picked: Handler<usize>,
}

impl Dialog {
    /// A dialog in `layer` asking `title`, saying `body`, with `actions`
    /// (at most three, the danger ones held to confirm).
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        title: &str,
        body: &str,
        actions: &[(&str, Variant)],
    ) -> Result<Self> {
        let column = tree.add(
            Kind::Stack(Stack {
                gap: DIALOG_ACTIONS_GAP,
                ..Stack::column().align(Align::Stretch)
            }),
            Props::default(),
        );
        let text = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        tree.append(column, text);
        let row = tree.add(
            Kind::Stack(Stack {
                gap: space::SCALE[2],
                ..Stack::row().align(Align::Stretch)
            }),
            Props::default(),
        );
        tree.append(column, row);
        let mut buttons = Vec::new();
        for &(label, variant) in actions.iter().take(DIALOG_ACTIONS) {
            let mut button = Button::new(cx, tree, label, variant)?;
            if variant == Variant::Danger {
                button = button.hold();
            }
            let node = button.node();
            let props = tree.props(node);
            tree.set_props(node, Props { flex: 1.0, ..props });
            tree.append(row, node);
            buttons.push(button);
        }
        let popup = Popup::new(
            cx,
            layer,
            tree,
            column,
            PopupStyle {
                pad: Insets::all(space::CARD_PADDING),
                modality: Modality::Modal,
                scrim: true,
                material: solid(),
                radius: radius::LG,
                apart: false,
            },
        )?;
        popup.set_min_width(DIALOG_MIN);
        let inner = Rc::new_cyclic(|me| DialogInner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            popup,
            column,
            text,
            held: std::cell::Cell::new(None),
            title: title.to_owned(),
            body: body.to_owned(),
            actions: buttons,
            shown: RefCell::default(),
            picked: Handler::default(),
        });
        let weak = Weak::clone(&inner.me);
        tree.set_kind(
            text,
            Kind::Leaf(Leaf::Measured(Rc::new(move |space| {
                weak.upgrade().map_or(Size::ZERO, |me| me.measure(space.w))
            }))),
        );
        for (i, button) in inner.actions.iter().enumerate() {
            let weak = Weak::clone(&inner.me);
            button.on_invoke(move || {
                if let Some(me) = weak.upgrade() {
                    me.pick(i);
                }
            });
        }
        Ok(Self(inner))
    }

    /// Holds `node` between its text and its actions, as wide as they
    /// are (a list to tick, `07` P2); its widgets are the app's. Before
    /// it opens.
    #[must_use]
    pub fn holding(self, tree: &mut Tree, node: NodeId) -> Self {
        tree.insert(self.0.column, 1, node);
        let props = tree.props(node);
        tree.set_props(
            node,
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..props
            },
        );
        self.0.held.set(Some(node));
        self
    }

    /// Opens it; the focus goes to its last action that is not a danger
    /// one, shown when opened from the keyboard.
    pub fn open(&self, window: &Window, keyboard: bool) -> Result<()> {
        let me = &self.0;
        for b in &me.actions {
            b.reset_hold()?;
        }
        let focus = me
            .actions
            .iter()
            .rev()
            .find(|b| !b.holds())
            .or(me.actions.last())
            .map(Widget::node);
        // Sized before it is placed.
        let weak = Weak::clone(&me.me);
        me.cx.change_tree(move |tree| {
            if let Some(me) = weak.upgrade() {
                me.size(tree);
            }
        });
        me.popup.open(window, Place::Centre, focus, keyboard);
        Ok(())
    }

    pub fn close(&self) -> Result<()> {
        self.0.popup.close()
    }

    pub fn is_open(&self) -> bool {
        self.0.popup.is_open()
    }

    /// `f` is called with the action the user chose, once it has closed.
    pub fn on_pick(&self, f: impl Fn(usize) + 'static) {
        self.0.picked.set(f);
    }

    /// `f` is called when it closes, however it does.
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.popup.on_close(f);
    }

    /// Action `i`.
    pub fn action(&self, i: usize) -> &Button {
        &self.0.actions[i]
    }

    pub fn popup(&self) -> &Popup {
        &self.0.popup
    }
}

impl DialogInner {
    /// As wide as its text and its actions need, between a dialog's least
    /// and greatest widths (as Windows' content dialogs); the actions share
    /// that width.
    fn size(&self, tree: &mut Tree) {
        let pad = 2.0 * space::CARD_PADDING;
        let most = DIALOG_MAX - pad;
        let text = tree.desired(self.text, Size::new(most, f32::INFINITY)).w;
        let any = Size::new(f32::INFINITY, f32::INFINITY);
        let gaps = space::SCALE[2] * self.actions.len().saturating_sub(1) as f32;
        let actions = self
            .actions
            .iter()
            .map(|b| tree.desired(b.node(), any).w)
            .sum::<f32>()
            + gaps;
        let held = self
            .held
            .get()
            .map_or(0.0, |n| tree.desired(n, Size::new(most, f32::INFINITY)).w);
        let w = text.max(actions).max(held).clamp(DIALOG_MIN - pad, most);
        let props = tree.props(self.column);
        tree.set_props(
            self.column,
            Props {
                min: Size::new(w, props.min.h),
                max: Size::new(w, f32::INFINITY),
                ..props
            },
        );
    }

    /// The text's width in `room`: at most the dialog's greatest, less its
    /// padding.
    fn width(&self, room: f32) -> f32 {
        room.clamp(0.0, DIALOG_MAX - 2.0 * space::CARD_PADDING)
    }

    /// Its title over its body, wrapped in `room`.
    fn measure(&self, room: f32) -> Size {
        let cx = &self.cx;
        let w = self.width(room);
        let para = cx.para();
        let title = cx.text.layout(&self.title, Style::TITLE, para, w);
        let body = cx.text.layout(&self.body, Style::BODY, para, w);
        match (title, body) {
            (Ok(t), Ok(b)) => {
                let (t, b) = (t.size(), b.size());
                Size::new(
                    t.w.max(b.w).min(w).ceil(),
                    (t.h + DIALOG_TITLE_GAP + b.h).ceil(),
                )
            }
            _ => Size::ZERO,
        }
    }

    fn paint(&self, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let cx = &self.cx;
        let w = size.Width;
        let para = cx.para();
        let title = cx.text.layout(&self.title, Style::TITLE, para, w)?;
        title.draw(dc, 0.0, 0.0, cx.colour(TEXT_PRIMARY))?;
        let y = cx.snap(title.size().h + DIALOG_TITLE_GAP);
        let body = cx.text.layout(&self.body, Style::BODY, para, w)?;
        body.draw(dc, 0.0, y, cx.colour(TEXT_SECONDARY))
    }

    /// Action `i` was chosen: it closes, then tells the app.
    fn pick(&self, i: usize) {
        if let Err(e) = self.popup.close() {
            self.cx.ui.report(&e);
        }
        self.picked.call(i);
    }
}

impl Widget for Dialog {
    fn node(&self) -> NodeId {
        self.0.popup.surface()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        me.popup.show(tree, scene)?;
        let visual = cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, me.text, &visual)?;
        let r = tree.frame(me.text);
        let weak = Weak::clone(&me.me);
        let drawing = Drawing::new(
            cx,
            &visual,
            (r.w, r.h),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => me.paint(dc, size),
                None => Ok(()),
            }),
        )?;
        *me.shown.borrow_mut() = Some((visual, drawing));
        for b in &me.actions {
            b.show(tree, scene)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.popup.place(tree)?;
        if let Some((_, drawing)) = me.shown.borrow().as_ref() {
            let r = tree.frame(me.text);
            drawing.resize(&me.cx, (r.w, r.h))?;
        }
        for b in &me.actions {
            b.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        me.popup.interactive(map);
        for b in &me.actions {
            b.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.popup.is_open() {
            return Ok(false);
        }
        if me.popup.input(event)? {
            return Ok(true);
        }
        for b in &me.actions {
            if b.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        let mut a = Access::new(me.popup.frame(), Role::Dialog, me.title.clone());
        a.description = me.body.clone();
        out.push(a);
        for b in &me.actions {
            b.access(out);
        }
    }
}
