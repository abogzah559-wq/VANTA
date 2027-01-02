//! Tooltips (`02` §7): a short note under an element, once the pointer has
//! rested on it [`TOOLTIP_DELAY`], or at once when the keyboard brings the
//! focus to it. While one shows, moving to a neighbour that has one moves
//! it there with `m.move` and changes its words: it does not go and come
//! back. A press of either button, Escape, or the pointer leaving for longer
//! than [`TOOLTIP_LINGER`] hides it.
//!
//! It is a plate of the overlay's elevation (`02` §4: two shadows) in a
//! window of its own that lets the pointer through ([`crate::popup`]),
//! inside the work area of its element's monitor; in the window, above
//! the page, if that window cannot be made. Its window going inactive
//! hides it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::UI::Composition::ContainerVisual;

use super::{v3, Context, Drawing};
use crate::glass::{Backdrop, Kind as GlassKind, Material, Plate as GlassPlate};
use crate::input::{Event, Key};
use crate::layout::{NodeId, Rect, Size, Tree};
use crate::motion::{Animated, MOVE, SNAP};
use crate::popup::{self, Anchor, Band, Pass, PopupWindow};
use crate::text::Style;
use crate::tokens::widget::{
    TOOLTIP_DELAY, TOOLTIP_GAP, TOOLTIP_LINGER, TOOLTIP_PAD, TOOLTIP_WIDTH,
};
use crate::tokens::{radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

/// The tooltips of a window's elements (see the module). Cloning gives
/// another handle to the same ones.
#[derive(Clone)]
pub struct Tips(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    layer: ContainerVisual,
    notes: RefCell<HashMap<NodeId, String>>,
    rects: RefCell<HashMap<NodeId, Rect>>,
    bounds: Cell<Size>,
    shown: RefCell<Option<Shown>>,
    /// The element it shows for.
    on: Cell<Option<NodeId>>,
    /// A card shows ([`Tips::show_card`]).
    card: Cell<bool>,
    /// The element the pointer rests on.
    over: Cell<Option<NodeId>>,
    /// Tells a timer that still holds from one that was overtaken.
    generation: Cell<u64>,
    /// The window whose elements they are, as its input first said.
    window: RefCell<Option<Window>>,
    /// Its own window, made the first time it shows; `layer` is in the
    /// window until then, or if it cannot be made.
    float: RefCell<Option<PopupWindow>>,
    /// What that window holds, DIPs in the window: where it shows, and
    /// where it came from while it moves.
    held: Cell<Option<Rect>>,
}

struct Shown {
    plate: GlassPlate,
    moved: Animated,
    text: Rc<RefCell<String>>,
    title: Rc<RefCell<Option<String>>>,
    drawing: Drawing,
}

impl Tips {
    /// Tooltips shown in `parent`, above what it holds.
    pub fn new(cx: &Rc<Context>, parent: &ContainerVisual) -> Result<Self> {
        let layer = cx.ui.compositor().CreateContainerVisual()?;
        parent.Children()?.InsertAtTop(&layer)?;
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            layer,
            notes: RefCell::default(),
            rects: RefCell::default(),
            bounds: Cell::new(Size::ZERO),
            shown: RefCell::default(),
            on: Cell::new(None),
            card: Cell::new(false),
            over: Cell::new(None),
            generation: Cell::new(0),
            window: RefCell::default(),
            float: RefCell::default(),
            held: Cell::new(None),
        })))
    }

    /// `node` shows `text` as its tooltip.
    pub fn add(&self, node: NodeId, text: &str) {
        self.0.notes.borrow_mut().insert(node, text.to_owned());
    }

    /// What `node`'s tooltip says; none while it has none.
    pub fn text(&self, node: NodeId) -> Option<String> {
        self.0.notes.borrow().get(&node).cloned()
    }

    /// `node` shows no tooltip from now on; the one it shows goes.
    pub fn remove(&self, node: NodeId) -> Result<()> {
        self.0.notes.borrow_mut().remove(&node);
        if self.0.over.get() == Some(node) {
            self.0.over.set(None);
            self.0.next();
        }
        if self.0.on.get() == Some(node) {
            self.0.hide()?;
        }
        Ok(())
    }

    /// Forgets the elements `tree` no longer has (see [`Tips::remove`]).
    pub fn forget(&self, tree: &Tree) -> Result<()> {
        let gone: Vec<NodeId> = {
            let notes = self.0.notes.borrow();
            notes
                .keys()
                .copied()
                .filter(|&n| !tree.contains(n))
                .collect()
        };
        for n in gone {
            self.remove(n)?;
        }
        Ok(())
    }

    /// Takes where the elements are from the last layout, and the window's
    /// size from the tree's root.
    pub fn place(&self, tree: &Tree) {
        let mut rects = self.0.rects.borrow_mut();
        rects.clear();
        for &n in self.0.notes.borrow().keys() {
            if tree.contains(n) {
                rects.insert(n, tree.absolute(n));
            }
        }
        if let Some(root) = tree.root() {
            let r = tree.frame(root);
            self.0.bounds.set(Size::new(r.w, r.h));
        }
    }

    /// Shows a card by `r` (DIPs, in `window`): `title` over `text`, as a
    /// tooltip shows by its element (a tray icon's hover card, whose icon is
    /// not in the window). It stays until [`Tips::hide_now`].
    pub fn show_card(&self, window: &Window, r: Rect, title: &str, text: &str) -> Result<()> {
        let me = &self.0;
        *me.window.borrow_mut() = Some(window.clone());
        me.next();
        me.on.set(None);
        me.card.set(true);
        me.show_words(None, Some(title.to_owned()), text.to_owned(), r)
    }

    /// Hides what shows, at once.
    pub fn hide_now(&self) -> Result<()> {
        self.0.next();
        self.0.hide()
    }

    /// A card shows.
    pub fn card_showing(&self) -> bool {
        self.0.card.get()
    }

    /// The element whose tooltip shows.
    pub fn showing(&self) -> Option<NodeId> {
        self.0.on.get()
    }

    /// Where it shows (DIPs, in the window), where it is going.
    pub fn frame(&self) -> Option<Rect> {
        if self.0.on.get().is_none() && !self.0.card.get() {
            return None;
        }
        let shown = self.0.shown.borrow();
        let s = shown.as_ref()?;
        let o = s.moved.target(crate::motion::Prop::Offset);
        let z = s.plate.visual().Size().ok()?;
        Some(Rect::new(o[0], o[1], z.X, z.Y))
    }

    /// Its own window, once it has shown in one.
    pub fn window(&self) -> Option<PopupWindow> {
        self.0.float.borrow().clone()
    }

    /// Hears the window's input (it takes none of it).
    pub fn input(&self, window: &Window, event: &Event) -> Result<()> {
        let me = &self.0;
        if me.window.borrow().is_none() {
            *me.window.borrow_mut() = Some(window.clone());
        }
        let noted = |n: NodeId| me.notes.borrow().contains_key(&n);
        match *event {
            Event::Hover(n, true) if noted(n) => {
                me.over.set(Some(n));
                let generation = me.next();
                if me.on.get().is_some() {
                    // One shows: it moves to this one now.
                    me.show(n)?;
                } else {
                    let weak = Rc::downgrade(&self.0);
                    me.cx
                        .ui
                        .after(Duration::from_secs_f32(TOOLTIP_DELAY), move || {
                            if let Some(me) = weak.upgrade() {
                                if me.generation.get() == generation && me.over.get() == Some(n) {
                                    tell(me.show(n));
                                }
                            }
                        })?;
                }
            }
            Event::Hover(n, false) if me.over.get() == Some(n) => {
                me.over.set(None);
                let generation = me.next();
                let weak = Rc::downgrade(&self.0);
                me.cx
                    .ui
                    .after(Duration::from_secs_f32(TOOLTIP_LINGER), move || {
                        if let Some(me) = weak.upgrade() {
                            if me.generation.get() == generation && me.over.get().is_none() {
                                tell(me.hide());
                            }
                        }
                    })?;
            }
            // A menu opens there: a name does not come over it.
            Event::Press(_, true) | Event::ContextMenu(..) => {
                me.next();
                me.hide()?;
            }
            Event::Focus(n, true) if noted(n) && window.focus_shown() => {
                me.next();
                me.show(n)?;
            }
            Event::Focus(n, false) if me.on.get() == Some(n) && me.over.get() != Some(n) => {
                me.next();
                me.hide()?;
            }
            Event::Key(_, chord) if chord.key == Key::ESCAPE => {
                me.next();
                me.hide()?;
            }
            // Its window was left: it goes, as it floats over other apps.
            Event::Frame { active: false, .. } => {
                me.next();
                me.hide()?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl Inner {
    fn next(&self) -> u64 {
        let g = self.generation.get() + 1;
        self.generation.set(g);
        g
    }

    /// Its own window, made the first time it shows: its layer goes in
    /// it. None (it stays in the window) when it cannot be made.
    fn float(&self) -> Option<PopupWindow> {
        if let Some(f) = self.float.borrow().as_ref() {
            return Some(f.clone());
        }
        let window = self.window.borrow().clone()?;
        let made = PopupWindow::new(&window, Band::Tip, Pass::Through).and_then(|f| {
            if let Ok(parent) = self.layer.Parent() {
                parent.Children()?.Remove(&self.layer)?;
            }
            f.host().Children()?.InsertAtTop(&self.layer)?;
            Ok(f)
        });
        match made {
            Ok(f) => {
                *self.float.borrow_mut() = Some(f.clone());
                Some(f)
            }
            Err(e) => {
                self.cx.ui.report(&e);
                None
            }
        }
    }

    /// Its plate, made the first time it shows: its glass over what is
    /// behind its own window, or the window's content in it.
    fn made(&self, own: bool) -> Result<()> {
        if self.shown.borrow().is_some() {
            return Ok(());
        }
        let cx = &self.cx;
        let plate = GlassPlate::new(
            &cx.ui,
            Material::new(GlassKind::Solid),
            if own {
                Backdrop::Host
            } else {
                Backdrop::Window
            },
            radius::XS,
            cx.theme,
            cx.scale,
        )?;
        let visual = plate.visual().clone();
        visual.SetOpacity(0.0)?;
        self.layer.Children()?.InsertAtTop(&visual)?;
        let text = Rc::new(RefCell::new(String::new()));
        let words = Rc::clone(&text);
        let title = Rc::new(RefCell::new(None::<String>));
        let heading = Rc::clone(&title);
        let paint = Rc::clone(cx);
        let drawing = Drawing::new(
            cx,
            plate.content(),
            (1.0, 1.0),
            Box::new(move |dc, s| {
                let w = s.Width - 2.0 * TOOLTIP_PAD.0;
                let mut colour = paint.colour(TEXT_PRIMARY);
                let mut y = TOOLTIP_PAD.1;
                if let Some(title) = heading.borrow().as_deref() {
                    let layout = paint
                        .text
                        .layout(title, Style::BODY_STRONG, paint.para(), w)?;
                    layout.draw(dc, TOOLTIP_PAD.0, y, colour)?;
                    y += layout.size().h;
                    // Under a title the words are its detail, as a menu
                    // header's status line.
                    colour = paint.colour(TEXT_SECONDARY);
                }
                paint
                    .text
                    .layout(&words.borrow(), Style::CAPTION, paint.para(), w)?
                    .draw(dc, TOOLTIP_PAD.0, y, colour)
            }),
        )?;
        *self.shown.borrow_mut() = Some(Shown {
            moved: Animated::new(cx.motion(), &visual.cast()?)?,
            plate,
            text,
            title,
            drawing,
        });
        Ok(())
    }

    /// Shows the tooltip of `n`: in from nothing, or moved from where it
    /// showed.
    fn show(&self, n: NodeId) -> Result<()> {
        let Some(words) = self.notes.borrow().get(&n).cloned() else {
            return Ok(());
        };
        let Some(r) = self.rects.borrow().get(&n).copied() else {
            return Ok(());
        };
        self.card.set(false);
        self.show_words(Some(n), None, words, r)
    }

    /// Shows `words` (under `title`) by `r`, for `n` or as a card.
    fn show_words(
        &self,
        n: Option<NodeId>,
        title: Option<String>,
        words: String,
        r: Rect,
    ) -> Result<()> {
        let float = self.float();
        self.made(float.is_some())?;
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let room = TOOLTIP_WIDTH - 2.0 * TOOLTIP_PAD.0;
        let m = cx.text.measure(&words, Style::CAPTION, cx.para(), room)?;
        let m = match &title {
            Some(t) => {
                let t = cx.text.measure(t, Style::BODY_STRONG, cx.para(), room)?;
                Size::new(m.w.max(t.w), m.h + t.h)
            }
            None => m,
        };
        let (w, h) = (
            m.w.ceil() + 2.0 * TOOLTIP_PAD.0,
            m.h.ceil() + 2.0 * TOOLTIP_PAD.1,
        );
        // Under its element, in its middle; over it when there is no room
        // under it: in its own window, inside the work area of the
        // element's monitor, as Windows places it; else inside the window.
        let window = self.window.borrow().clone();
        let placed = match (&float, &window) {
            (Some(_), Some(window)) => popup::place(
                window,
                Anchor::Centred(r),
                Size::new(w, h),
                TOOLTIP_GAP,
                cx.rtl(),
            )
            .map(|p| (p.frame.x, p.frame.y)),
            _ => None,
        };
        let (x, y) = placed.unwrap_or_else(|| {
            let bounds = self.bounds.get();
            let margin = space::SCALE[2];
            let x = (r.x + r.w / 2.0 - w / 2.0)
                .min(bounds.w - margin - w)
                .max(margin);
            let below = r.y + r.h + TOOLTIP_GAP;
            let y = if below + h > bounds.h - margin {
                r.y - TOOLTIP_GAP - h
            } else {
                below
            };
            (x, y)
        });
        let at = v3(cx.snap(x), cx.snap(y));
        *s.text.borrow_mut() = words;
        *s.title.borrow_mut() = title;
        s.plate.set_size(&cx.ui, w, h)?;
        s.drawing.resize(cx, (w, h))?;
        s.drawing.repaint()?;
        let was = self.on.replace(n);
        let moving = was.is_some() && n.is_some();
        if let Some(float) = &float {
            // While it moves its window holds where it was and where it
            // goes.
            let to = Rect::new(at.X, at.Y, w, h);
            let held = match (moving, self.held.get()) {
                (true, Some(from)) => union(from, to),
                _ => to,
            };
            self.held.set(Some(held));
            float.place(held)?;
            float.show();
        }
        if moving {
            s.moved.offset(at, Some(MOVE))?;
        } else {
            s.moved.offset(at, None)?;
        }
        s.moved.opacity(1.0, Some(SNAP))
    }

    fn hide(self: &Rc<Self>) -> Result<()> {
        let card = self.card.replace(false);
        if self.on.take().is_none() && !card {
            return Ok(());
        }
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        s.moved.opacity(0.0, Some(SNAP))?;
        // Its window goes once it has faded, unless it shows again.
        if self.float.borrow().is_some() {
            let generation = self.generation.get();
            let weak = Rc::downgrade(self);
            self.cx
                .ui
                .after(Duration::from_secs_f32(SNAP.settles(1e-3)), move || {
                    if let Some(me) = weak.upgrade() {
                        if me.generation.get() == generation
                            && me.on.get().is_none()
                            && !me.card.get()
                        {
                            if let Some(f) = me.float.borrow().as_ref() {
                                f.hide();
                            }
                            me.held.set(None);
                        }
                    }
                })?;
        }
        Ok(())
    }
}

/// The smallest frame that holds both.
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        (a.x + a.w).max(b.x + b.w) - x,
        (a.y + a.h).max(b.y + b.h) - y,
    )
}
