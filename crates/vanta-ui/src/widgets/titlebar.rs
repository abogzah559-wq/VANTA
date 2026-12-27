//! The title bar of a window that draws its own (`02` §7, §8): [`HEIGHT`]
//! high across the window's top, the app's mark and the window's title at
//! its start edge, and the caption buttons (minimize, maximize or
//! restore, close) at its end, [`BUTTON`] wide and as high as the bar, as
//! Windows 11 has them. Right to left they are at the left, close
//! outermost, as Windows mirrors them.
//!
//! The window does the rest ([`Window::set_title_bar`]): it moves where
//! the bar holds nothing that takes input, and tells Windows when the
//! pointer is over a caption button (`WM_NCHITTEST`), so Windows 11 shows
//! its snap layouts over the maximize button. A click on a button asks
//! Windows for what its own button would do ([`Window::caption`]).
//!
//! Under the pointer a button takes the soft fill plain buttons take, and
//! the close button turns `danger` with its glyph in the text on it; held,
//! the glyph dims. While the window is inactive, the title and the glyphs
//! are `text.tertiary` (Windows 11 greys them). The glyphs are Lucide's
//! minus, square, copy (restore) and x.
//!
//! Minimize and close show their names in tooltips; over maximize Windows
//! 11 shows its snap layouts in place of one. The buttons are not in the
//! Tab order (Windows' are not; Alt+Space opens the window's menu). UI
//! Automation: the bar is a title bar named by the title, the buttons are
//! buttons named by the app.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::tip::Tips;
use super::{line, muted, v2, Access, Base, Context, Drawing, Pin, Role, Widget};
use crate::icon::{draw, Icon};
use crate::input::{Caption, Event, Interactive};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use crate::motion::{Animated, SNAP};
use crate::scene::Scene;
use crate::surface::{ui_color, Paint};
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::title_bar::{BUTTON, HEIGHT, MARK, PAD};
use crate::tokens::{
    status, text_on, Color, DANGER, HOVER_LIFT, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};
use crate::window::Window;

/// What the bar says, in the app's language.
#[derive(Clone, Copy, Debug)]
pub struct Words<'a> {
    /// The window's title (empty: none).
    pub title: &'a str,
    pub minimize: &'a str,
    pub maximize: &'a str,
    /// The maximize button's name while the window is maximized.
    pub restore: &'a str,
    pub close: &'a str,
}

/// A caption button: its node, what it does, its fill under the pointer
/// and its glyph.
struct Button {
    base: Base,
    caption: Caption,
    fill: RefCell<Option<(SpriteVisual, Animated)>>,
    glyph: RefCell<Option<Drawing>>,
}

struct Inner {
    cx: Rc<Context>,
    me: Weak<Inner>,
    node: NodeId,
    root: ContainerVisual,
    mark_node: Option<NodeId>,
    mark_root: ContainerVisual,
    mark: RefCell<Option<Paint>>,
    mark_drawing: RefCell<Option<Drawing>>,
    title_node: NodeId,
    title_root: ContainerVisual,
    title: RefCell<Option<Drawing>>,
    buttons: Vec<Button>,
    words: (String, String, String, String, String),
    /// What names it to assistive technology when it shows no title.
    name: RefCell<String>,
    maximized: Cell<bool>,
    active: Cell<bool>,
    tips: RefCell<Option<Tips>>,
}

/// A window's own title bar (see the module).
#[derive(Clone)]
pub struct TitleBar(Rc<Inner>);

impl TitleBar {
    /// Its nodes in `tree`; `mark` draws the app's mark ([`MARK`] square),
    /// none for no mark.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &Words,
        mark: Option<Paint>,
    ) -> Result<Self> {
        let all = [Caption::Minimize, Caption::Maximize, Caption::Close];
        Self::with(cx, tree, words, mark, &all)
    }

    /// Of a window of one size ([`crate::window::WindowOptions::fixed`]):
    /// nothing to maximize it with.
    pub fn fixed(cx: &Rc<Context>, tree: &mut Tree, words: &Words) -> Result<Self> {
        Self::with(cx, tree, words, None, &[Caption::Minimize, Caption::Close])
    }

    fn with(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &Words,
        mark: Option<Paint>,
        captions: &[Caption],
    ) -> Result<Self> {
        let c = cx.ui.compositor();
        let node = tree.add(
            Kind::Stack(Stack::row().align(Align::Center)),
            Props {
                min: Size::new(0.0, HEIGHT),
                max: Size::new(f32::INFINITY, HEIGHT),
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        // Room before the mark and the title; none before nothing (a bar of
        // buttons alone, as a table of their states shows them).
        let start = tree.add(
            Kind::Padding(Insets {
                start: if mark.is_some() || !words.title.is_empty() {
                    PAD
                } else {
                    0.0
                },
                top: 0.0,
                end: 0.0,
                bottom: 0.0,
            }),
            Props::default(),
        );
        tree.append(node, start);
        let mark_node = mark.is_some().then(|| {
            let n = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(MARK + PAD, MARK))),
                Props::default(),
            );
            tree.append(start, n);
            n
        });
        // The title takes the room the buttons leave, cut short with an
        // ellipsis when there is not enough.
        let title_node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(0.0, HEIGHT))),
            Props::flex(1.0),
        );
        tree.append(node, title_node);
        let button = |tree: &mut Tree, caption| -> Result<Button> {
            let n = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(BUTTON, HEIGHT))),
                Props::default(),
            );
            tree.append(node, n);
            let base = Base::new(cx, n, 0.0)?;
            // Flush with the window's edges: nothing shrinks or rings.
            base.without_shrink();
            base.without_ring();
            Ok(Button {
                base,
                caption,
                fill: RefCell::default(),
                glyph: RefCell::default(),
            })
        };
        let buttons = captions
            .iter()
            .map(|&c| button(tree, c))
            .collect::<Result<Vec<_>>>()?;
        let root = c.CreateContainerVisual()?;
        let mark_root = c.CreateContainerVisual()?;
        let title_root = c.CreateContainerVisual()?;
        Ok(Self(Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            me: Weak::clone(me),
            node,
            root,
            mark_node,
            mark_root,
            mark: RefCell::new(mark),
            mark_drawing: RefCell::default(),
            title_node,
            title_root,
            title: RefCell::default(),
            buttons,
            words: (
                words.title.to_owned(),
                words.minimize.to_owned(),
                words.maximize.to_owned(),
                words.restore.to_owned(),
                words.close.to_owned(),
            ),
            name: RefCell::default(),
            maximized: Cell::new(false),
            active: Cell::new(true),
            tips: RefCell::default(),
        })))
    }

    /// What names it to assistive technology while it shows no title of
    /// its own (the window's title, which a sidebar beside it shows).
    pub fn set_name(&self, name: &str) {
        *self.0.name.borrow_mut() = name.to_owned();
    }

    /// Whether the close button closes: off, it looks and answers so (work
    /// that must not be left half done).
    pub fn set_closes(&self, on: bool) -> Result<()> {
        let close = self.0.buttons.iter().find(|b| b.caption == Caption::Close);
        let Some(b) = close else {
            return Ok(());
        };
        if b.base.set_enabled(on)? {
            self.0.hover(b, true)?;
        }
        Ok(())
    }

    /// The window is maximized or not, active or not ([`Event::Frame`]
    /// says so when it changes, and when a view is built again).
    pub fn set_frame(&self, maximized: bool, active: bool) -> Result<()> {
        self.0.set_frame(maximized, active)
    }

    pub fn maximized(&self) -> bool {
        self.0.maximized.get()
    }

    pub fn active(&self) -> bool {
        self.0.active.get()
    }

    /// The caption buttons' nodes: minimize, maximize (where there is
    /// one), close.
    pub fn buttons(&self) -> Vec<NodeId> {
        self.0.buttons.iter().map(|b| b.base.node).collect()
    }

    /// Shows minimize's and close's names in `tips` (Windows shows its
    /// caption buttons' names so; over maximize, its snap layouts).
    pub fn use_tips(&self, tips: &Tips) -> Result<()> {
        *self.0.tips.borrow_mut() = Some(tips.clone());
        self.0.note_tips();
        Ok(())
    }
}

impl Inner {
    fn name(&self, caption: Caption) -> &str {
        let (_, minimize, maximize, restore, close) = &self.words;
        match caption {
            Caption::Minimize => minimize,
            Caption::Maximize if self.maximized.get() => restore,
            Caption::Maximize => maximize,
            Caption::Close => close,
        }
    }

    /// The names of minimize and close in tooltips. Over maximize Windows
    /// 11 shows its snap layouts in place of one.
    fn note_tips(&self) {
        if let Some(tips) = self.tips.borrow().as_ref() {
            for b in &self.buttons {
                if b.caption != Caption::Maximize {
                    tips.add(b.base.node, self.name(b.caption));
                }
            }
        }
    }

    fn set_frame(&self, maximized: bool, active: bool) -> Result<()> {
        let was = (
            self.maximized.replace(maximized),
            self.active.replace(active),
        );
        if was == (maximized, active) {
            return Ok(());
        }
        self.note_tips();
        if let Some(d) = self.title.borrow().as_ref() {
            d.repaint()?;
        }
        for b in &self.buttons {
            if let Some(d) = b.glyph.borrow().as_ref() {
                d.repaint()?;
            }
        }
        Ok(())
    }

    /// The colour of the title, and of a glyph at rest.
    fn ink(&self) -> Color {
        if self.active.get() {
            self.cx.colour(TEXT_PRIMARY)
        } else {
            self.cx.colour(TEXT_TERTIARY)
        }
    }

    fn danger(&self) -> Color {
        status(DANGER, self.cx.theme)
    }

    /// Hovered or not: its fill comes or goes with `m.snap`, and its glyph
    /// takes its colour.
    fn hover(&self, b: &Button, animate: bool) -> Result<()> {
        let on = b.base.hovered() || b.base.pressed();
        if let Some((_, fade)) = b.fill.borrow().as_ref() {
            let spring = (animate && !self.cx.motion().reduced()).then_some(SNAP);
            fade.opacity(if on { 1.0 } else { 0.0 }, spring)?;
        }
        if let Some(d) = b.glyph.borrow().as_ref() {
            d.repaint()?;
        }
        Ok(())
    }

    fn paint_glyph(
        &self,
        i: usize,
        dc: &ID2D1DeviceContext,
        s: windows::Foundation::Size,
    ) -> Result<()> {
        let cx = &self.cx;
        let b = &self.buttons[i];
        let (on, held) = (b.base.hovered() || b.base.pressed(), b.base.pressed());
        let colour = match b.caption {
            _ if !b.base.enabled() => muted(cx),
            Caption::Close if on => {
                let ink = text_on(self.danger());
                if held {
                    ink.with_alpha(0.7)
                } else {
                    ink
                }
            }
            _ if held => cx.colour(TEXT_SECONDARY),
            _ if on => cx.colour(TEXT_PRIMARY),
            _ => self.ink(),
        };
        let icon = match b.caption {
            Caption::Minimize => Icon::Minus,
            Caption::Maximize if self.maximized.get() => Icon::Copy,
            Caption::Maximize => Icon::Square,
            Caption::Close => Icon::X,
        };
        draw(
            dc,
            icon,
            (
                cx.snap((s.Width - BOX) / 2.0),
                cx.snap((s.Height - BOX) / 2.0),
            ),
            BOX,
            colour,
            cx.direction,
        )
    }

    fn paint_title(&self, dc: &ID2D1DeviceContext, s: windows::Foundation::Size) -> Result<()> {
        let title = &self.words.0;
        if title.is_empty() {
            return Ok(());
        }
        let cx = &self.cx;
        let room = (s.Width - PAD).max(0.0);
        line(
            cx,
            dc,
            title,
            Style::CAPTION,
            self.ink(),
            0.0,
            s.Height / 2.0,
            room,
            s.Width,
        )
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.cx);
        let c = cx.ui.compositor();
        scene.show(tree, self.node, &self.root)?;
        if let Some(n) = self.mark_node {
            scene.show(tree, n, &self.mark_root)?;
            if let Some(paint) = self.mark.borrow_mut().take() {
                let d = Drawing::new(&cx, &self.mark_root, (MARK, MARK), paint)?;
                // Its square from the start edge, the space after it.
                if cx.rtl() {
                    d.visual().SetOffset(windows_numerics::Vector3 {
                        X: PAD,
                        Y: 0.0,
                        Z: 0.0,
                    })?;
                }
                *self.mark_drawing.borrow_mut() = Some(d);
            }
        }
        scene.show(tree, self.title_node, &self.title_root)?;
        let r = tree.frame(self.title_node);
        let me = Weak::clone(&self.me);
        *self.title.borrow_mut() = Some(Drawing::new(
            &cx,
            &self.title_root,
            (r.w, r.h),
            Box::new(move |dc, s| match me.upgrade() {
                Some(me) => me.paint_title(dc, s),
                None => Ok(()),
            }),
        )?);
        for (i, b) in self.buttons.iter().enumerate() {
            b.base.show(tree, scene)?;
            let fill = c.CreateSpriteVisual()?;
            let colour = match b.caption {
                Caption::Close => self.danger(),
                _ => cx.colour(HOVER_LIFT),
            };
            fill.SetBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
            fill.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            fill.SetOpacity(0.0)?;
            b.base.root.Children()?.InsertAtBottom(&fill)?;
            let fade = Animated::new(cx.motion(), &fill.cast()?)?;
            *b.fill.borrow_mut() = Some((fill, fade));
            let me = Weak::clone(&self.me);
            *b.glyph.borrow_mut() = Some(Drawing::new(
                &cx,
                &b.base.root,
                (BUTTON, HEIGHT),
                Box::new(move |dc, s| match me.upgrade() {
                    Some(me) => me.paint_glyph(i, dc, s),
                    None => Ok(()),
                }),
            )?);
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.title_node);
        if let Some(d) = self.title.borrow().as_ref() {
            d.resize(&self.cx, (r.w, r.h))?;
        }
        for b in &self.buttons {
            b.base.place(tree)?;
        }
        Ok(())
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        if let Event::Frame { maximized, active } = *event {
            self.set_frame(maximized, active)?;
            // Others may follow the window too.
            return Ok(false);
        }
        let node = match *event {
            Event::Hover(n, _) | Event::Press(n, _) | Event::Invoke(n, _) => n,
            _ => return Ok(false),
        };
        let Some(b) = self.buttons.iter().find(|b| b.base.node == node) else {
            return Ok(false);
        };
        if b.base.pointer(event, |_| self.hover(b, true))? {
            if matches!(event, Event::Press(..)) {
                self.hover(b, true)?;
            }
            return Ok(true);
        }
        if let Event::Invoke(..) = event {
            window.caption(b.caption);
            return Ok(true);
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let name = if self.words.0.is_empty() {
            self.name.borrow().clone()
        } else {
            self.words.0.clone()
        };
        out.push(Access::new(self.node, Role::TitleBar, name));
        for b in &self.buttons {
            let name = self.name(b.caption).to_owned();
            let mut a = Access::new(b.base.node, Role::Button, name);
            a.enabled = b.base.enabled();
            out.push(a);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        for b in &self.buttons {
            if b.base.set_pin(pin)? || matches!(pin, Some(Pin::Press) | None) {
                self.hover(b, false)?;
            }
        }
        Ok(())
    }
}

impl Widget for TitleBar {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.0.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for b in &self.0.buttons {
            map.insert(
                b.base.node,
                Interactive {
                    focusable: false,
                    ring: false,
                    caption: Some(b.caption),
                    ..b.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        self.0.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.0.access(out)
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.pin(pin)
    }
}
