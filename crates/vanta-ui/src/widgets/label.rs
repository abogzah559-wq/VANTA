//! A text on its own: a page's title or description, a line over what
//! follows. One style and one colour, wrapped at the width it is given,
//! with an icon before it if it has one ([`Label::icon`]); to assistive
//! technology a text, or a heading ([`Label::heading`]).
//! [`Value`]: a line that changes (a reading).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::UI::Composition::SpriteVisual;

use super::{Access, Context, Drawing, Role, Widget};
use crate::icon::Icon;
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use crate::scene::Scene;
use crate::text::{Style, TextAlign};
use crate::tokens::icon::BOX;
use crate::tokens::widget::ICON_GAP;
use crate::tokens::Token;

/// A text (see the module). Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Label(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    /// The text's node: the label's own when it has no icon.
    node: NodeId,
    /// Its icon, the icon's node and the row that holds both: the label's
    /// node when it has an icon.
    icon: Cell<Option<(Icon, NodeId, NodeId)>>,
    text: String,
    style: Style,
    colour: Token,
    role: Cell<Role>,
    /// Read by the row it ends, not by itself ([`Label::unread`]).
    unread: Cell<bool>,
    align: Cell<TextAlign>,
    shown: RefCell<Option<Shown>>,
}

struct Shown {
    _sprite: SpriteVisual,
    drawing: Drawing,
    /// The icon's sprite (its drawing is the context's, shared).
    _icon: Option<SpriteVisual>,
}

impl Label {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        text: impl Into<String>,
        style: Style,
        colour: Token,
    ) -> Self {
        let text = text.into();
        let node = tree.add(
            crate::layout::Kind::Leaf(cx.text.leaf(text.clone(), style, cx.para())),
            Props::default(),
        );
        Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            icon: Cell::new(None),
            text,
            style,
            colour,
            role: Cell::new(Role::Text),
            unread: Cell::new(false),
            align: Cell::new(TextAlign::Start),
            shown: RefCell::default(),
        }))
    }

    /// Not read by itself: the row it ends reads it as its value
    /// ([`super::frame::SettingRow::fact`]).
    pub fn unread(self) -> Self {
        self.0.unread.set(true);
        self
    }

    /// `icon` before the text, in the text's colour, as a button's leading
    /// icon (`02` §6, §7): the label's node is then a row of the two
    /// (append that one). Before it is shown, once.
    pub fn icon(self, tree: &mut Tree, icon: Icon) -> Self {
        if self.0.icon.get().is_some() {
            return self;
        }
        let row = tree.add(
            Kind::Stack(Stack::row().gap(ICON_GAP).align(Align::Center)),
            Props::default(),
        );
        let mark = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(BOX, BOX))),
            Props::default(),
        );
        tree.append(row, mark);
        tree.append(row, self.0.node);
        self.0.icon.set(Some((icon, mark, row)));
        self
    }

    /// To assistive technology a heading (a page's title).
    pub fn heading(self) -> Self {
        self.0.role.set(Role::Heading);
        self
    }

    /// Each of its lines in the middle of its room (words under a mark).
    /// Before it is shown.
    pub fn centred(self) -> Self {
        self.0.align.set(TextAlign::Center);
        self
    }

    pub fn text(&self) -> &str {
        &self.0.text
    }
}

impl Widget for Label {
    fn node(&self) -> NodeId {
        self.0.icon.get().map_or(self.0.node, |(_, _, row)| row)
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let r = tree.frame(me.node);
        let sprite = cx.ui.compositor().CreateSpriteVisual()?;
        let (text, style, colour) = (me.text.clone(), me.style, cx.colour(me.colour));
        let para = cx.para().align(me.align.get());
        let fonts = Rc::clone(&cx.text);
        let drawing = Drawing::new(
            cx,
            &sprite.cast()?,
            (r.w, r.h),
            Box::new(move |dc, size| {
                fonts
                    .layout(&text, style, para, size.Width)?
                    .draw(dc, 0.0, 0.0, colour)
            }),
        )?;
        scene.show(tree, me.node, &sprite.cast()?)?;
        let icon = match me.icon.get() {
            Some((icon, mark, _)) => {
                let s = cx.ui.compositor().CreateSpriteVisual()?;
                s.SetBrush(&cx.icon(icon, cx.colour(me.colour), BOX)?)?;
                scene.show(tree, mark, &s.cast()?)?;
                Some(s)
            }
            None => None,
        };
        *me.shown.borrow_mut() = Some(Shown {
            _sprite: sprite,
            drawing,
            _icon: icon,
        });
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        if let Some(s) = me.shown.borrow().as_ref() {
            let r = tree.frame(me.node);
            s.drawing.resize(&me.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        if self.0.unread.get() {
            return;
        }
        out.push(Access::new(
            self.node(),
            self.0.role.get(),
            self.0.text.clone(),
        ));
    }
}

/// A line that changes: a reading, or the name of what a reading is of.
/// One line in one style, as wide as its column (when nothing bounds it, as
/// wide as its first text) and as high as the style's line; drawn again
/// when its text or colour changes, never laid out again. Its text stands
/// at the start edge, in the middle ([`Value::centred`]) or at the end
/// ([`Value::at_end`]); what does not fit ends in an ellipsis. To assistive technology a text.
#[derive(Clone)]
pub struct Value(Rc<ValueInner>);

struct ValueInner {
    cx: Rc<Context>,
    node: NodeId,
    style: Style,
    colour: Rc<Cell<Token>>,
    /// How much of the room left over is before its text: 0 to 1.
    before: Rc<Cell<f32>>,
    text: Rc<RefCell<String>>,
    /// Read as a status (a live region) rather than a text.
    status: Cell<bool>,
    /// Read by the row it ends, not by itself ([`Value::unread`]).
    unread: Cell<bool>,
    shown: RefCell<Option<(SpriteVisual, Drawing)>>,
}

impl Value {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        text: impl Into<String>,
        style: Style,
        colour: Token,
    ) -> Self {
        let text = text.into();
        let h = super::line_height(cx, style);
        let first = cx.measure(&text, style).ceil();
        let node = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
                Size::new(if space.w.is_finite() { space.w } else { first }, h)
            }))),
            Props::default(),
        );
        Self(Rc::new(ValueInner {
            cx: Rc::clone(cx),
            node,
            style,
            colour: Rc::new(Cell::new(colour)),
            before: Rc::new(Cell::new(0.0)),
            text: Rc::new(RefCell::new(text)),
            status: Cell::new(false),
            unread: Cell::new(false),
            shown: RefCell::default(),
        }))
    }

    /// Not read by itself: the row it ends reads it as its value, told
    /// as it changes ([`super::frame::SettingRow::set_fact`]).
    pub fn unread(self) -> Self {
        self.0.unread.set(true);
        self
    }

    /// Read by assistive technology as a status, its changes told as they
    /// come (WAI-ARIA's `status`: how many results a search found).
    pub fn status(self) -> Self {
        self.0.status.set(true);
        self
    }

    /// Its text at the end edge (a figure in a column of figures).
    pub fn at_end(self) -> Self {
        self.0.before.set(1.0);
        self
    }

    /// Its text in the middle (the name under an icon).
    pub fn centred(self) -> Self {
        self.0.before.set(0.5);
        self
    }

    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    /// Shows `text`; drawn again only when it differs.
    pub fn set_text(&self, text: &str) -> Result<()> {
        if *self.0.text.borrow() == text {
            return Ok(());
        }
        text.clone_into(&mut self.0.text.borrow_mut());
        self.repaint()
    }

    /// Draws it in `colour`; drawn again only when it differs.
    pub fn set_colour(&self, colour: Token) -> Result<()> {
        if self.0.colour.replace(colour) == colour {
            return Ok(());
        }
        self.repaint()
    }

    fn repaint(&self) -> Result<()> {
        match self.0.shown.borrow().as_ref() {
            Some((_, drawing)) => drawing.repaint(),
            None => Ok(()),
        }
    }
}

impl Widget for Value {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let r = tree.frame(me.node);
        let sprite = me.cx.ui.compositor().CreateSpriteVisual()?;
        let cx = Rc::clone(&me.cx);
        let (text, style, colour, before) = (
            Rc::clone(&me.text),
            me.style,
            Rc::clone(&me.colour),
            Rc::clone(&me.before),
        );
        let drawing = Drawing::new(
            &me.cx,
            &sprite.cast()?,
            (r.w, r.h),
            Box::new(move |dc, size| {
                let text = text.borrow();
                let (w, h) = (size.Width, size.Height);
                let left = || (w - cx.measure(&text, style)).max(0.0);
                let x = match before.get() {
                    0.0 => 0.0,
                    share => left() * share,
                };
                let colour = cx.colour(colour.get());
                super::line(&cx, dc, &text, style, colour, x, h / 2.0, w - x, w)
            }),
        )?;
        scene.show(tree, me.node, &sprite.cast()?)?;
        *me.shown.borrow_mut() = Some((sprite, drawing));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        if let Some((_, drawing)) = me.shown.borrow().as_ref() {
            let r = tree.frame(me.node);
            drawing.resize(&me.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        if self.0.unread.get() {
            return;
        }
        let role = if self.0.status.get() {
            Role::Status
        } else {
            Role::Text
        };
        out.push(Access::new(self.0.node, role, self.text()));
    }
}
