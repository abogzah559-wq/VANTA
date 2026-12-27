//! [`PreviewStage`] (`02` §7, §8): the surface a page shows its live
//! preview on.
//!
//! A well of `bg.inset`, `r.xl` (in a card, the card's corners nested:
//! [`PreviewStage::nested`]), edged with `line.subtle`, as wide as its
//! place and 16:9. What the app shows in it is clipped to its corners and
//! goes under its edge: the app's own visuals ([`PreviewStage::content`],
//! told the stage's size by [`PreviewStage::on_size`]) or a drawing
//! ([`PreviewStage::paint`]).
//!
//! A page keeps it in view while its options scroll (`02` §8) by putting
//! it above the page's scroll view, not in it.
//!
//! A preview that answers the pointer ([`PreviewStage::on_pointer`]) is
//! told where it is over the stage; the stage still takes no focus and no
//! press.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{CompositionRoundedRectangleGeometry, ContainerVisual};

use super::{v2, Access, Context, Drawing, Handler, Look, Role, Widget, CLEAR};
use crate::input::{Event, Interactive};
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Rect, Size, Tree};
use crate::scene::Scene;
use crate::tokens::widget::STAGE_WIDTH;
use crate::tokens::{radius, space, Theme, BG_INSET, LINE_SUBTLE};
use crate::window::Window;

/// How a stage is drawn when the app draws it: on its context, at its size
/// (DIPs).
pub type StagePaint = Rc<dyn Fn(&ID2D1DeviceContext, Size) -> Result<()>>;

/// A preview stage (see the module). Cloning gives another handle to the
/// same one.
#[derive(Clone)]
pub struct PreviewStage(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    name: String,
    root: ContainerVisual,
    /// What the preview goes in: clipped to the corners, under the edge.
    content: ContainerVisual,
    clip: CompositionRoundedRectangleGeometry,
    /// Its corners' radius: `r.xl`, or a nested stage's.
    corner: Cell<f32>,
    /// Dark in the light look too.
    dark: Cell<bool>,
    size: Cell<(f32, f32)>,
    paint: RefCell<Option<StagePaint>>,
    drawing: RefCell<Option<Drawing>>,
    shown: Cell<bool>,
    on_size: Handler<(f32, f32)>,
    /// Where it is in the window, for the pointer's place over it.
    origin: Cell<Rect>,
    /// The pointer's place over it, or `None` when it leaves: set by
    /// [`PreviewStage::on_pointer`].
    on_pointer: Handler<Option<(f32, f32)>>,
    follows: Cell<bool>,
}

impl PreviewStage {
    /// A stage named `name` for assistive technology (what it previews).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(|space: Size| {
                let w = if space.w.is_finite() {
                    space.w
                } else {
                    STAGE_WIDTH
                };
                Size::new(w, w * 9.0 / 16.0)
            }))),
            Props::default(),
        );
        let c = cx.ui.compositor();
        let root = c.CreateContainerVisual()?;
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(radius::XL, radius::XL))?;
        let content = c.CreateContainerVisual()?;
        content.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        content.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            name: name.to_owned(),
            root,
            content,
            clip,
            corner: Cell::new(radius::XL),
            dark: Cell::new(false),
            size: Cell::new((0.0, 0.0)),
            paint: RefCell::default(),
            drawing: RefCell::default(),
            shown: Cell::new(false),
            on_size: Handler::default(),
            origin: Cell::new(Rect::default()),
            on_pointer: Handler::default(),
            follows: Cell::new(false),
        })))
    }

    /// In a card: its corners the card's less the card's padding (`02` §4
    /// nests corners so), none where that leaves nothing.
    pub fn nested(self) -> Result<Self> {
        self.rounded((radius::LG - space::CARD_PADDING).max(0.0))
    }

    /// Its corners at radius `r`: among controls in a sheet, theirs.
    pub fn rounded(self, r: f32) -> Result<Self> {
        self.0.corner.set(r);
        self.0.clip.SetCornerRadius(v2(r, r))?;
        Ok(self)
    }

    /// Dark in the light look too: round a video, as in any player.
    pub fn dark(self) -> Self {
        self.0.dark.set(true);
        self
    }

    /// As large as the room there is, whatever its shape: a player's
    /// picture, in a window of any size.
    pub fn filling(self, tree: &mut Tree) -> Self {
        let node = self.0.node;
        tree.set_kind(node, Kind::Leaf(Leaf::Fixed(Size::new(0.0, 0.0))));
        tree.set_props(
            node,
            Props {
                flex: 1.0,
                ..Props::aligned(Align::Stretch, Align::Stretch)
            },
        );
        self
    }

    /// The visual the app's preview goes in (its top left is the stage's).
    pub fn content(&self) -> &ContainerVisual {
        &self.0.content
    }

    /// Its size, DIPs, once laid out.
    pub fn size(&self) -> (f32, f32) {
        self.0.size.get()
    }

    /// `f` is told the stage's size whenever it changes (and when shown).
    pub fn on_size(&self, f: impl Fn((f32, f32)) + 'static) {
        self.0.on_size.set(f);
    }

    /// `f` is told where the pointer is over the stage (DIPs from its top
    /// left) as it moves, and `None` when it leaves.
    pub fn on_pointer(&self, f: impl Fn(Option<(f32, f32)>) + 'static) {
        self.0.follows.set(true);
        self.0.on_pointer.set(f);
    }

    /// Draws the preview with `paint`, under what the app put in
    /// [`PreviewStage::content`]; drawn again when its size changes and on
    /// [`PreviewStage::repaint`].
    pub fn paint(
        &self,
        paint: impl Fn(&ID2D1DeviceContext, Size) -> Result<()> + 'static,
    ) -> Result<()> {
        *self.0.paint.borrow_mut() = Some(Rc::new(paint));
        if self.0.shown.get() && self.0.drawing.borrow().is_none() {
            self.0.draw()?;
        }
        self.repaint()
    }

    /// What `paint` draws changed.
    pub fn repaint(&self) -> Result<()> {
        if let Some(d) = self.0.drawing.borrow().as_ref() {
            d.repaint()?;
        }
        Ok(())
    }
}

impl Inner {
    /// Makes the drawing, at the bottom of the content.
    fn draw(&self) -> Result<()> {
        let Some(paint) = self.paint.borrow().clone() else {
            return Ok(());
        };
        let (w, h) = self.size.get();
        let drawing = Drawing::new(
            &self.cx,
            &self.content,
            (w, h),
            Box::new(move |dc, size| paint(dc, Size::new(size.Width, size.Height))),
        )?;
        // Under the app's visuals.
        let sprite = drawing.visual().clone();
        self.content.Children()?.Remove(&sprite)?;
        self.content.Children()?.InsertAtBottom(&sprite)?;
        *self.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }
}

impl Widget for PreviewStage {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        scene.show(tree, me.node, &me.root)?;
        let inset = if me.dark.get() {
            BG_INSET.get(Theme::Dark)
        } else {
            cx.colour(BG_INSET)
        };
        let well = Look::new(me.corner.get(), inset, None).flat();
        cx.layer(&me.root, &cx.plate(well, false)?)?;
        me.root.Children()?.InsertAtTop(&me.content)?;
        let edge = Look::new(me.corner.get(), CLEAR, Some(cx.colour(LINE_SUBTLE))).flat();
        cx.layer(&me.root, &cx.plate(edge, false)?)?;
        me.shown.set(true);
        me.origin.set(tree.absolute(me.node));
        let r = tree.frame(me.node);
        me.size.set((r.w, r.h));
        me.clip.SetSize(v2(r.w, r.h))?;
        me.draw()?;
        me.on_size.call((r.w, r.h));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.origin.set(tree.absolute(me.node));
        let r = tree.frame(me.node);
        if me.size.get() == (r.w, r.h) {
            return Ok(());
        }
        me.size.set((r.w, r.h));
        me.clip.SetSize(v2(r.w, r.h))?;
        if let Some(d) = me.drawing.borrow().as_ref() {
            d.resize(&me.cx, (r.w, r.h))?;
        }
        me.on_size.call((r.w, r.h));
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(self.0.node, Role::Group, self.0.name.clone()));
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        if self.0.follows.get() {
            map.insert(
                self.0.node,
                Interactive {
                    focusable: false,
                    follows_pointer: true,
                    ring: false,
                    ..Interactive::default()
                },
            );
        }
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        match *event {
            Event::Pointer(n, (x, y)) if n == me.node => {
                let o = me.origin.get();
                me.on_pointer.call(Some((x - o.x, y - o.y)));
                Ok(true)
            }
            Event::Hover(n, false) if n == me.node => {
                me.on_pointer.call(None);
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}
