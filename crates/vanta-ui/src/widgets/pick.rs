//! One of a row (`02` §7): [`Segmented`] (a travelling pill on a well)
//! and [`Tabs`] (a travelling underline); one of a column: a page's
//! [`SectionRail`] (`02` §8), its sections' names along a line on their
//! leading side, the chosen one marked on the line as the sidebar marks
//! its page. Selection indicators travel between items with `m.move`;
//! they never fade out and in (`02` §5).
//!
//! WAI-ARIA's radio group and tab list: the row is one tab stop, the item
//! chosen; the arrows move along the row and choose as they go (the way
//! they point, right to left too; up and down in a rail), Home and End go
//! to the ends.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

use super::{
    line, muted, Access, Base, Context, Drawing, Handler, Look, Pin, Plate, Role, Widget, CLEAR,
};
use crate::input::{By, Event, Interactive, Key, Mods};
use crate::layout::{Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, MOVE};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::sidebar::{BAR, BAR_HEIGHT};
use crate::tokens::widget::{
    RAIL_GAP, RAIL_ITEM, SEGMENTED, SEGMENT_INSET, SEGMENT_PAD, TABS, TAB_PAD, UNDERLINE,
};
use crate::tokens::{
    radius, BG_INSET, BG_OVERLAY, FILL_STRONG, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::window::Window;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Segmented,
    Tabs,
    Rail,
}

/// A segmented control: a well holding a few choices of equal width, the
/// chosen one on a pill that travels. Cloning gives another handle to the
/// same one.
#[derive(Clone)]
pub struct Segmented(Pick);

/// Tabs: a row of names over a hairline, an underline under the chosen
/// one that travels. Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Tabs(Pick);

/// A page's section rail (`02` §8: a page of more than seven groups has
/// one on its trailing side): its sections' names one above another, the
/// one in view marked. Choosing one is the app's to act on (scrolling to
/// it); [`SectionRail::select`] marks the one the page scrolled to.
/// Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct SectionRail(Pick);

/// A rail not kept alive by its holder ([`SectionRail::downgrade`]).
#[derive(Clone)]
pub struct WeakRail(Weak<Inner>);

impl WeakRail {
    /// The rail, while its window keeps it.
    pub fn upgrade(&self) -> Option<SectionRail> {
        self.0.upgrade().map(|i| SectionRail(Pick(i)))
    }
}

#[derive(Clone)]
struct Pick(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    shape: Shape,
    name: String,
    /// The node shown with the well or the hairline.
    node: NodeId,
    /// Where the items' frames are measured from.
    origin: Cell<Rect>,
    root: ContainerVisual,
    items: Vec<Item>,
    selected: Cell<usize>,
    shown: RefCell<Option<Shown>>,
    on_change: Handler<usize>,
}

struct Item {
    base: Base,
    label: String,
    /// Its label's width.
    width: f32,
    plate: RefCell<Option<Plate>>,
    drawing: RefCell<Option<Drawing>>,
}

struct Shown {
    /// The well (segmented) or the hairline (tabs, a rail).
    ground: SpriteVisual,
    /// The pill or the underline, and what moves it.
    mark: SpriteVisual,
    indicator: Animated,
}

impl Segmented {
    /// A segmented control named `name` with `options`, `selected` chosen.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        options: &[&str],
        selected: usize,
    ) -> Result<Self> {
        Pick::new(cx, tree, Shape::Segmented, name, options, selected).map(Self)
    }
}

impl Tabs {
    /// Tabs named `name`, one for each of `names`, `selected` chosen.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        names: &[&str],
        selected: usize,
    ) -> Result<Self> {
        Pick::new(cx, tree, Shape::Tabs, name, names, selected).map(Self)
    }
}

impl SectionRail {
    /// A rail named `name`, one item for each of `names`, `selected`
    /// marked.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        names: &[&str],
        selected: usize,
    ) -> Result<Self> {
        Pick::new(cx, tree, Shape::Rail, name, names, selected).map(Self)
    }

    /// A handle that does not keep it.
    pub fn downgrade(&self) -> WeakRail {
        WeakRail(Rc::downgrade(&self.0 .0))
    }
}

macro_rules! pick_api {
    ($t:ident) => {
        impl $t {
            pub fn selected(&self) -> usize {
                self.0 .0.selected.get()
            }

            /// The items' nodes, in order.
            pub fn items(&self) -> Vec<NodeId> {
                self.0 .0.items.iter().map(|i| i.base.node).collect()
            }

            /// Runs `f` when the user chooses another item.
            pub fn on_change(&self, f: impl Fn(usize) + 'static) {
                self.0 .0.on_change.set(f);
            }

            /// Chooses item `i` (the app's doing: no change is reported).
            pub fn select(&self, i: usize) -> Result<()> {
                self.0 .0.choose(i, true, false)
            }

            /// Enables or disables item `i`.
            pub fn set_enabled(&self, i: usize, on: bool) -> Result<()> {
                self.0 .0.set_enabled(i, on)
            }

            /// The indicator's frame in the row (DIPs), where it is going.
            pub fn indicator(&self) -> Option<(f32, f32, f32, f32)> {
                self.0 .0.indicator()
            }

            /// Pins a state on item `i`.
            pub fn pin_one(&self, i: usize, pin: Option<Pin>) -> Result<()> {
                self.0 .0.pin_one(i, pin)
            }
        }

        impl Widget for $t {
            fn node(&self) -> NodeId {
                self.0 .0.node
            }

            fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
                self.0 .0.show(tree, scene)
            }

            fn place(&self, tree: &Tree) -> Result<()> {
                self.0 .0.place(tree)
            }

            fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
                self.0 .0.interactive(map)
            }

            fn input(&self, window: &Window, event: &Event) -> Result<bool> {
                self.0 .0.input(window, event)
            }

            fn access(&self, out: &mut Vec<Access>) {
                self.0 .0.access(out)
            }

            fn pin(&self, pin: Option<Pin>) -> Result<()> {
                for i in 0..self.0 .0.items.len() {
                    self.0 .0.pin_one(i, pin)?;
                }
                Ok(())
            }
        }
    };
}

pick_api!(Segmented);
pick_api!(Tabs);
pick_api!(SectionRail);

impl Pick {
    fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        shape: Shape,
        name: &str,
        labels: &[&str],
        selected: usize,
    ) -> Result<Self> {
        let widths: Vec<f32> = labels.iter().map(|l| cx.measure(l, Style::BODY)).collect();
        let row = match shape {
            Shape::Rail => tree.add(Kind::Stack(Stack::column()), Props::default()),
            _ => tree.add(Kind::Stack(Stack::row()), Props::default()),
        };
        let (node, item_size): (NodeId, Box<dyn Fn(f32) -> Size>) = match shape {
            Shape::Segmented => {
                let well = tree.add(Kind::Padding(Insets::all(SEGMENT_INSET)), Props::default());
                tree.append(well, row);
                // Equal segments, as wide as the widest.
                let widest = widths.iter().copied().fold(0.0, f32::max);
                let h = SEGMENTED - 2.0 * SEGMENT_INSET;
                (
                    well,
                    Box::new(move |_| Size::new(widest + 2.0 * SEGMENT_PAD, h)),
                )
            }
            Shape::Tabs => (row, Box::new(|w| Size::new(w + 2.0 * TAB_PAD, TABS))),
            Shape::Rail => {
                // The line and its mark, then the names, as wide as the
                // widest.
                let lined = tree.add(
                    Kind::Padding(Insets {
                        start: BAR + RAIL_GAP,
                        ..Insets::default()
                    }),
                    Props::default(),
                );
                tree.append(lined, row);
                let widest = widths.iter().copied().fold(0.0, f32::max);
                (
                    lined,
                    Box::new(move |_| Size::new(widest + 2.0 * TAB_PAD, RAIL_ITEM)),
                )
            }
        };
        let mut items = Vec::new();
        for (&label, &width) in labels.iter().zip(&widths) {
            let leaf = tree.add(Kind::Leaf(Leaf::Fixed(item_size(width))), Props::default());
            tree.append(row, leaf);
            let corner = match shape {
                Shape::Segmented => radius::SM - SEGMENT_INSET,
                Shape::Tabs | Shape::Rail => radius::SM,
            };
            items.push(Item {
                base: Base::new(cx, leaf, corner)?,
                label: label.to_owned(),
                width,
                plate: RefCell::default(),
                drawing: RefCell::default(),
            });
        }
        Ok(Self(Rc::new(Inner {
            root: cx.ui.compositor().CreateContainerVisual()?,
            cx: Rc::clone(cx),
            shape,
            name: name.to_owned(),
            node,
            origin: Cell::new(Rect::default()),
            items,
            selected: Cell::new(selected.min(labels.len().saturating_sub(1))),
            shown: RefCell::default(),
            on_change: Handler::default(),
        })))
    }
}

impl Inner {
    /// The indicator's frame for item `i`, in the row's visual.
    fn target(&self, i: usize) -> (Vector3, Vector2) {
        let Some(item) = self.items.get(i) else {
            return (Vector3::default(), Vector2::default());
        };
        let o = self.origin.get();
        let r = item.base.frame();
        let (x, y) = (r.x - o.x, r.y - o.y);
        match self.shape {
            Shape::Segmented => (Vector3 { X: x, Y: y, Z: 0.0 }, Vector2 { X: r.w, Y: r.h }),
            Shape::Tabs => {
                let w = item.width;
                let cx = &self.cx;
                (
                    Vector3 {
                        X: cx.snap(x + (r.w - w) / 2.0),
                        Y: y + r.h - UNDERLINE,
                        Z: 0.0,
                    },
                    Vector2 { X: w, Y: UNDERLINE },
                )
            }
            Shape::Rail => (
                Vector3 {
                    X: self.lead(BAR),
                    Y: y + (r.h - BAR_HEIGHT) / 2.0,
                    Z: 0.0,
                },
                Vector2 {
                    X: BAR,
                    Y: BAR_HEIGHT,
                },
            ),
        }
    }

    /// Where a thing `w` wide starts on the rail's leading edge, in its
    /// visual (the right edge in a right-to-left page).
    fn lead(&self, w: f32) -> f32 {
        if self.cx.rtl() {
            self.origin.get().w - w
        } else {
            0.0
        }
    }

    fn show(self: &Rc<Self>, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.cx);
        scene.show(tree, self.node, &self.root)?;
        self.origin.set(tree.absolute(self.node));
        let (ground, indicator) = match self.shape {
            Shape::Segmented => {
                let well = Look::new(
                    radius::SM,
                    cx.colour(BG_INSET),
                    Some(cx.colour(LINE_SUBTLE)),
                );
                let ground = cx.layer(&self.root, &cx.plate(well, false)?)?;
                let pill = cx.sprite(&self.root, &cx.plate(self.mark(), false)?, (0.0, 0.0))?;
                (ground, pill)
            }
            Shape::Tabs => {
                let hair = Look::new(0.0, cx.colour(LINE_SUBTLE), None);
                let ground = cx.sprite(&self.root, &cx.plate(hair, false)?, (0.0, 0.0))?;
                let bar = cx.sprite(&self.root, &cx.plate(self.mark(), false)?, (0.0, 0.0))?;
                (ground, bar)
            }
            Shape::Rail => {
                // The line, under the middle of its mark.
                let hair = Look::new(0.0, cx.colour(LINE_SUBTLE), None);
                let ground = cx.sprite(&self.root, &cx.plate(hair, false)?, (0.0, 0.0))?;
                let bar = cx.sprite(&self.root, &cx.plate(self.mark(), false)?, (0.0, 0.0))?;
                (ground, bar)
            }
        };
        *self.shown.borrow_mut() = Some(Shown {
            ground,
            indicator: Animated::new(cx.motion(), &indicator.cast()?)?,
            mark: indicator,
        });
        for (i, item) in self.items.iter().enumerate() {
            item.base.show(tree, scene)?;
            // Under the pointer an item takes a soft fill and no edge, so
            // it never looks chosen (Windows 11's subtle items).
            let plate = Plate::new(
                &cx,
                &item.base.root,
                Look::new(item.base_radius(), CLEAR, None).flat(),
            )?;
            *item.plate.borrow_mut() = Some(plate);
            let me = Rc::downgrade(self);
            let drawing = Drawing::new(
                &cx,
                &item.base.root,
                item.base.size(),
                Box::new(move |dc, s| {
                    let Some(me) = me.upgrade() else {
                        return Ok(());
                    };
                    let it = &me.items[i];
                    let colour = if !it.base.enabled() {
                        muted(&me.cx)
                    } else if me.selected.get() == i || it.base.hovered() {
                        me.cx.colour(TEXT_PRIMARY)
                    } else {
                        me.cx.colour(TEXT_SECONDARY)
                    };
                    let y = match me.shape {
                        Shape::Segmented | Shape::Rail => s.Height / 2.0,
                        // Above the underline.
                        Shape::Tabs => (s.Height - UNDERLINE) / 2.0,
                    };
                    // Names centred in a row, from the leading edge in a
                    // rail: by the size it has now, which it had not when
                    // its page was made and not shown.
                    let pad = match me.shape {
                        Shape::Rail => TAB_PAD,
                        _ => (s.Width - it.width) / 2.0,
                    };
                    line(
                        &me.cx,
                        dc,
                        &it.label,
                        Style::BODY,
                        colour,
                        pad,
                        y,
                        it.width + 1.0,
                        s.Width,
                    )
                }),
            )?;
            *item.drawing.borrow_mut() = Some(drawing);
        }
        self.lay_ground()?;
        let (offset, size) = self.target(self.selected.get());
        if let Some(s) = self.shown.borrow().as_ref() {
            s.indicator.offset(offset, None)?;
            s.indicator.size(size, None)?;
        }
        Ok(())
    }

    /// The hairline as long as the row or the rail is now: nothing while
    /// its page is not shown.
    fn lay_ground(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let o = self.origin.get();
        let hair = 1.0 / self.cx.scale;
        let ((w, h), (x, y)) = match self.shape {
            // The well fills it.
            Shape::Segmented => return Ok(()),
            Shape::Tabs => ((o.w, hair), (0.0, o.h - hair)),
            // Under the middle of its mark.
            Shape::Rail => ((hair, o.h), (self.lead(BAR) + (BAR - hair) / 2.0, 0.0)),
        };
        s.ground.SetSize(Vector2 { X: w, Y: h })?;
        s.ground.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.origin.set(tree.absolute(self.node));
        self.lay_ground()?;
        for item in &self.items {
            item.base.place(tree)?;
            if let Some(d) = item.drawing.borrow().as_ref() {
                d.resize(&self.cx, item.base.size())?;
            }
        }
        let (offset, size) = self.target(self.selected.get());
        let is = Some((offset.X, offset.Y, size.X, size.Y));
        if self.indicator() == is {
            // On its way there: what the choice changed laid the page out.
            return Ok(());
        }
        if let Some(s) = self.shown.borrow().as_ref() {
            s.indicator.offset(offset, None)?;
            s.indicator.size(size, None)?;
        }
        Ok(())
    }

    fn indicator(&self) -> Option<(f32, f32, f32, f32)> {
        let shown = self.shown.borrow();
        let s = shown.as_ref()?;
        let o = s.indicator.target(crate::motion::Prop::Offset);
        let z = s.indicator.target(crate::motion::Prop::Size);
        Some((o[0], o[1], z[0], z[1]))
    }

    /// Item `i` is chosen: the indicator travels to it with `m.move` when
    /// `animate`; `report` it to the app.
    fn choose(&self, i: usize, animate: bool, report: bool) -> Result<()> {
        if i >= self.items.len() {
            return Ok(());
        }
        let before = self.selected.replace(i);
        if let Some(s) = self.shown.borrow().as_ref() {
            let (offset, size) = self.target(i);
            let spring = animate.then_some(MOVE);
            s.indicator.offset(offset, spring)?;
            s.indicator.size(size, spring)?;
        }
        if before != i {
            for k in [before, i] {
                if let Some(d) = self.items[k].drawing.borrow().as_ref() {
                    d.repaint()?;
                }
            }
            self.restyle_mark()?;
            self.cx.remap();
            if report {
                self.on_change.call(i);
            }
        }
        Ok(())
    }

    fn set_enabled(&self, i: usize, on: bool) -> Result<()> {
        if let Some(item) = self.items.get(i) {
            if item.base.set_enabled(on)? {
                if let Some(d) = item.drawing.borrow().as_ref() {
                    d.repaint()?;
                }
                if i == self.selected.get() {
                    self.restyle_mark()?;
                }
            }
        }
        Ok(())
    }

    /// The pill or the underline for the chosen item. While that item is
    /// off it is quiet, as the item's text is (`02` §5): a pill of
    /// `line.strong` with no edge, a muted underline.
    fn mark(&self) -> Look {
        let cx = &self.cx;
        let on = self
            .items
            .get(self.selected.get())
            .is_none_or(|item| item.base.enabled());
        match (self.shape, on) {
            (Shape::Segmented, true) => Look::new(
                radius::SM - SEGMENT_INSET,
                cx.colour(BG_OVERLAY),
                Some(cx.colour(LINE_SUBTLE)),
            ),
            (Shape::Segmented, false) => {
                Look::new(radius::SM - SEGMENT_INSET, cx.colour(FILL_STRONG), None)
            }
            (Shape::Tabs, true) => Look::new(UNDERLINE / 2.0, cx.accent, None),
            (Shape::Tabs, false) => Look::new(UNDERLINE / 2.0, muted(cx), None),
            (Shape::Rail, true) => Look::new(BAR / 2.0, cx.accent, None),
            (Shape::Rail, false) => Look::new(BAR / 2.0, muted(cx), None),
        }
    }

    fn restyle_mark(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            s.mark.SetBrush(&self.cx.plate(self.mark(), false)?)?;
        }
        Ok(())
    }

    fn pin_one(&self, i: usize, pin: Option<Pin>) -> Result<()> {
        if let Some(item) = self.items.get(i) {
            if item.base.set_pin(pin)? {
                item.hover(i == self.selected.get())?;
            }
        }
        Ok(())
    }

    /// The item that takes Tab: the one chosen, else the first enabled.
    fn stop(&self) -> Option<usize> {
        let s = self.selected.get();
        if self.items.get(s).is_some_and(|i| i.base.enabled()) {
            return Some(s);
        }
        self.items.iter().position(|i| i.base.enabled())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let stop = self.stop();
        for (i, item) in self.items.iter().enumerate() {
            map.insert(
                item.base.node,
                Interactive {
                    focusable: Some(i) == stop,
                    group: Some(self.node),
                    ..item.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Invoke(n, _)
            | Event::Key(Some(n), _) => n,
            _ => return Ok(false),
        };
        let Some(i) = self.items.iter().position(|it| it.base.node == node) else {
            return Ok(false);
        };
        let item = &self.items[i];
        if !item.base.enabled() {
            return Ok(true);
        }
        let selected = i == self.selected.get();
        if item.base.pointer(event, |_| item.hover(selected))? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(_, by) => {
                self.choose(i, true, true)?;
                // Clicked, it takes the focus (it was not a tab stop), its
                // ring hidden.
                if by == By::Pointer {
                    window.focus(Some(item.base.node), Some(false));
                }
            }
            Event::Key(_, chord) if chord.mods == Mods::NONE => {
                let rtl = self.cx.rtl();
                let n = self.items.len();
                let enabled = |k: usize| self.items[k].base.enabled();
                let walk = |step: isize| -> usize {
                    let mut k = i as isize;
                    for _ in 0..n {
                        k = (k + step).rem_euclid(n as isize);
                        if enabled(k as usize) {
                            return k as usize;
                        }
                    }
                    i
                };
                let rail = self.shape == Shape::Rail;
                let k = match chord.key {
                    Key::UP if rail => walk(-1),
                    Key::DOWN if rail => walk(1),
                    Key::LEFT if !rail => walk(if rtl { 1 } else { -1 }),
                    Key::RIGHT if !rail => walk(if rtl { -1 } else { 1 }),
                    Key::HOME => (0..n).find(|&k| enabled(k)).unwrap_or(i),
                    Key::END => (0..n).rev().find(|&k| enabled(k)).unwrap_or(i),
                    _ => return Ok(false),
                };
                self.choose(k, true, true)?;
                window.focus(Some(self.items[k].base.node), Some(true));
            }
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let (group, role) = match self.shape {
            Shape::Segmented => (Role::RadioGroup, Role::RadioButton),
            Shape::Tabs | Shape::Rail => (Role::TabList, Role::Tab),
        };
        out.push(Access::new(self.node, group, self.name.clone()));
        for (i, item) in self.items.iter().enumerate() {
            let mut a = Access::new(item.base.node, role, item.label.clone());
            a.enabled = item.base.enabled();
            a.selected = Some(i == self.selected.get());
            out.push(a);
        }
    }
}

impl Item {
    fn base_radius(&self) -> f32 {
        // The ring's radius is the plate's.
        self.base.interactive().radius
    }

    /// Shows hovered or not: the plate (not on the chosen segment, which
    /// sits on its pill) and the label's colour.
    fn hover(&self, selected: bool) -> Result<()> {
        let on = self.base.hovered();
        if let Some(p) = self.plate.borrow().as_ref() {
            p.hover(on && !selected, true)?;
        }
        if let Some(d) = self.drawing.borrow().as_ref() {
            d.repaint()?;
        }
        Ok(())
    }
}
