//! Virtual lists (`02` §7): [`VirtualList`], many rows of one height in a
//! scroll view, and its grid ([`VirtualList::grid`]), many cells of one
//! size in lines across its width (as WinUI's GridView: as many to a line
//! as fit, from the start edge). Its rows stand a little in from its edges,
//! where their focus rings show.
//!
//! Only the rows on show and a viewport's worth before and after them are
//! made, as WinUI's ItemsRepeater does (its cache is a viewport each way):
//! a row that leaves that span becomes one that comes into it, and the app
//! fills it again. Rows are made the first time they are needed, those on
//! show first, and kept.
//!
//! As a WinUI ListView or GridView, it is one tab stop: its current row
//! (the first, then the last one clicked or moved to) takes the focus, and
//! stays made wherever the view goes. With the focus in it, the arrow keys
//! move to the row before or after (in a grid, Left and Right follow the
//! way they point right to left; Up and Down go a line), Page Up and Page
//! Down a page of rows, Home and End to the first and the last, each
//! brought into view.
//!
//! The app's rows are widgets of one kind: `make` adds one to the tree,
//! `fill` gives it the row at an index.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range as Span;
use std::rc::{Rc, Weak};

use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::scroll::ScrollView;
use super::{Access, Context, Range, Role, Widget};
use crate::input::{By, Chord, Event, Interactive, Key, Mods, WHEEL_LINE};
use crate::layout::{Align, Insets, Kind, NodeId, Props, Size, Tree};
use crate::scene::Scene;
use crate::tokens::space;
use crate::window::Window;

/// How far the rows stand in from the view's edges: room for a row's
/// focus ring, which the view would cut (WinUI's list items stand in from
/// their list's edges too).
const EDGE: f32 = space::SCALE[1];

/// What its rows are.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    /// Rows this high, as wide as the list.
    Rows(f32),
    /// Cells this size, as many to a line as fit with the gap between
    /// them (across and down).
    Cells(Size, f32),
}

type Make<R> = Box<dyn Fn(&mut Tree) -> Result<R>>;
type Fill<R> = Box<dyn Fn(&R, usize) -> Result<()>>;

/// A virtual list (see the module). Cloning gives another handle to the
/// same one.
pub struct VirtualList<R: Widget + Clone + 'static>(Rc<Inner<R>>);

impl<R: Widget + Clone + 'static> Clone for VirtualList<R> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

/// A made row and where it goes.
struct Slot<R> {
    /// A padding whose insets put the row at its place in the content.
    holder: NodeId,
    row: R,
    /// The row it shows; none: hidden.
    index: Cell<Option<usize>>,
    visual: RefCell<Option<ContainerVisual>>,
}

struct Inner<R: Widget + Clone + 'static> {
    me: Weak<Inner<R>>,
    cx: Rc<Context>,
    view: ScrollView,
    /// What the rows are placed in: as tall as all of them.
    content: NodeId,
    name: String,
    shape: Shape,
    count: Cell<usize>,
    /// Cells to a line, as last laid out (1 for rows).
    columns: Cell<usize>,
    slots: RefCell<Vec<Rc<Slot<R>>>>,
    /// The slot each node of a made row is in.
    owner: RefCell<HashMap<NodeId, usize>>,
    current: Cell<usize>,
    shown: Cell<bool>,
    /// A change of the rows is asked for and has not run: the view's offset
    /// to make them for (none: as laid out), and whether those made are
    /// filled again.
    asked: Cell<Option<(Option<f32>, bool)>>,
    make: Make<R>,
    fill: Fill<R>,
}

impl<R: Widget + Clone + 'static> VirtualList<R> {
    /// A list of `count` rows `height` high; `name` says what it holds,
    /// for assistive technology. Give its node its place.
    pub fn rows(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        height: f32,
        count: usize,
        make: impl Fn(&mut Tree) -> Result<R> + 'static,
        fill: impl Fn(&R, usize) -> Result<()> + 'static,
    ) -> Result<Self> {
        Self::new(cx, tree, name, Shape::Rows(height), count, make, fill)
    }

    /// A grid of `count` cells of `cell`'s size, `gap` apart.
    #[allow(clippy::too_many_arguments)]
    pub fn grid(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        cell: Size,
        gap: f32,
        count: usize,
        make: impl Fn(&mut Tree) -> Result<R> + 'static,
        fill: impl Fn(&R, usize) -> Result<()> + 'static,
    ) -> Result<Self> {
        Self::new(cx, tree, name, Shape::Cells(cell, gap), count, make, fill)
    }

    fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        shape: Shape,
        count: usize,
        make: impl Fn(&mut Tree) -> Result<R> + 'static,
        fill: impl Fn(&R, usize) -> Result<()> + 'static,
    ) -> Result<Self> {
        let content = tree.add(Kind::Overlay, Props::default());
        let edge = tree.add(Kind::Padding(Insets::all(EDGE)), Props::default());
        tree.append(edge, content);
        let view = ScrollView::new(cx, tree, edge, name)?;
        let inner = Rc::new_cyclic(|me| Inner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            view,
            content,
            name: name.to_owned(),
            shape,
            count: Cell::new(count),
            columns: Cell::new(1),
            slots: RefCell::default(),
            owner: RefCell::default(),
            current: Cell::new(0),
            shown: Cell::new(false),
            asked: Cell::new(None),
            make: Box::new(make),
            fill: Box::new(fill),
        });
        inner.size_content(tree);
        Ok(Self(inner))
    }

    pub fn count(&self) -> usize {
        self.0.count.get()
    }

    /// It has `count` rows from now on; those made are filled again.
    pub fn set_count(&self, count: usize) {
        self.0.count.set(count);
        if self.0.current.get() >= count {
            self.0.current.set(count.saturating_sub(1));
        }
        self.0.ask(None, true);
    }

    /// What its rows show changed: those made are filled again now.
    pub fn refill(&self) -> Result<()> {
        for s in self.0.slots.borrow().clone() {
            if let Some(i) = s.index.get() {
                (self.0.fill)(&s.row, i)?;
            }
        }
        Ok(())
    }

    /// The rows made now, in their order.
    pub fn made(&self) -> Vec<(usize, R)> {
        let mut made: Vec<(usize, R)> = self
            .0
            .slots
            .borrow()
            .iter()
            .filter_map(|s| s.index.get().map(|i| (i, s.row.clone())))
            .collect();
        made.sort_by_key(|&(i, _)| i);
        made
    }

    /// The row that takes the focus (see the module).
    pub fn current(&self) -> usize {
        self.0.current.get()
    }

    /// Cells to a line (1 in a list).
    pub fn columns(&self) -> usize {
        self.0.columns.get()
    }

    /// The scroll view it is in.
    pub fn view(&self) -> &ScrollView {
        &self.0.view
    }

    /// Scrolls row `index` into view, with a spring when `smooth`.
    pub fn bring_into_view(&self, index: usize, smooth: bool) {
        let me = &self.0;
        let y = me.reveal(index);
        if y != me.view.state().offset.1 {
            me.view.scroll_to((0.0, y), smooth);
        }
        me.ask(Some(y), false);
    }
}

impl<R: Widget + Clone + 'static> Inner<R> {
    /// From one row's place to the next one's (across, down).
    fn pitch(&self) -> (f32, f32) {
        match self.shape {
            Shape::Rows(h) => (0.0, h),
            Shape::Cells(c, gap) => (c.w + gap, c.h + gap),
        }
    }

    /// A row's size; a list's are as wide as it (none: its width).
    fn size(&self) -> (Option<f32>, f32) {
        match self.shape {
            Shape::Rows(h) => (None, h),
            Shape::Cells(c, _) => (Some(c.w), c.h),
        }
    }

    fn lines(&self) -> usize {
        self.count.get().div_ceil(self.columns.get().max(1))
    }

    /// How tall all the rows are.
    fn extent(&self) -> f32 {
        let lines = self.lines() as f32;
        match self.shape {
            Shape::Rows(h) => lines * h,
            Shape::Cells(c, gap) => (lines * (c.h + gap) - gap).max(0.0),
        }
    }

    /// Row `index`'s place in the content (from the start edge).
    fn at(&self, index: usize) -> (f32, f32) {
        let columns = self.columns.get().max(1);
        let (px, py) = self.pitch();
        ((index % columns) as f32 * px, (index / columns) as f32 * py)
    }

    /// The rows whose lines meet `top..bottom` of the view's content (the
    /// rows' and their edge).
    fn between(&self, top: f32, bottom: f32) -> Span<usize> {
        let (top, bottom) = (top - EDGE, bottom - EDGE);
        let count = self.count.get();
        let (_, py) = self.pitch();
        if count == 0 || py <= 0.0 {
            return 0..0;
        }
        let columns = self.columns.get().max(1);
        let first = (top.max(0.0) / py).floor() as usize;
        let last = ((bottom / py).ceil() as usize).max(first + 1);
        (first * columns).min(count)..(last * columns).min(count)
    }

    /// The rows to make with the view at `y`: those on show and a
    /// viewport's worth before and after.
    fn span(&self, y: f32) -> Span<usize> {
        let viewport = self.view.state().viewport.h;
        self.between(y - viewport, y + 2.0 * viewport)
    }

    /// The view's offset that shows row `index` whole with its ring (the
    /// edge round it), moving it least.
    fn reveal(&self, index: usize) -> f32 {
        let s = self.view.state();
        let (_, y) = self.at(index);
        let (_, h) = self.size();
        let room = (self.extent() + 2.0 * EDGE - s.viewport.h).max(0.0);
        let top = s.offset.1;
        let bottom = y + h + 2.0 * EDGE;
        let to = if y < top {
            y
        } else if bottom > top + s.viewport.h {
            bottom - s.viewport.h
        } else {
            top
        };
        to.clamp(0.0, room)
    }

    /// The content as tall as the rows.
    fn size_content(&self, tree: &mut Tree) {
        let extent = self.extent();
        let props = tree.props(self.content);
        if props.min.h != extent || props.max.h != extent {
            tree.set_props(
                self.content,
                Props {
                    min: Size::new(props.min.w, extent),
                    max: Size::new(props.max.w, extent),
                    ..props
                },
            );
        }
    }

    /// Asks for the rows to be made where the view is going (`y`; none:
    /// where it is when the change runs), and those made filled again
    /// when `refill`.
    fn ask(&self, y: Option<f32>, refill: bool) {
        let before = self.asked.get();
        let refill = refill || before.is_some_and(|(_, r)| r);
        let y = y.or(before.and_then(|(y, _)| y));
        self.asked.set(Some((y, refill)));
        if before.is_some() {
            return;
        }
        let weak = Weak::clone(&self.me);
        self.cx
            .change_scene(move |tree, scene| match weak.upgrade() {
                Some(me) => me.realise(tree, scene),
                None => Ok(()),
            });
    }

    /// Makes and fills the rows asked for (see [`Inner::ask`]).
    fn realise(&self, tree: &mut Tree, scene: &mut Scene) -> Result<()> {
        let Some((y, refill)) = self.asked.take() else {
            return Ok(());
        };
        if let Shape::Cells(c, gap) = self.shape {
            let width = tree.frame(self.content).w;
            self.columns.set(fit(width, c.w, gap));
        }
        self.size_content(tree);
        let count = self.count.get();
        let current = self.current.get().min(count.saturating_sub(1));
        self.current.set(current);
        let y = y.unwrap_or(self.view.state().offset.1);
        let span = self.span(y);
        let viewport = self.view.state().viewport.h;
        let on_show = self.between(y, y + viewport);
        let wanted = |i: usize| i < count && (span.contains(&i) || i == current);

        let mut slots = self.slots.borrow().clone();
        let mut have = HashSet::new();
        let mut free = Vec::new();
        for (k, s) in slots.iter().enumerate() {
            match s.index.get() {
                Some(i) if wanted(i) => {
                    have.insert(i);
                }
                _ => free.push(k),
            }
        }
        // Those far from the span are taken first.
        let away = |i: Option<usize>| i.map_or(usize::MAX, |i| distance(i, &span));
        free.sort_by_key(|&k| away(slots[k].index.get()));
        let mut missing: Vec<usize> = span.clone().filter(|i| !have.contains(i)).collect();
        if count > 0 && !have.contains(&current) && !span.contains(&current) {
            missing.push(current);
        }
        // Those on show first.
        missing.sort_by_key(|&i| distance(i, &on_show));
        for i in missing {
            let k = match free.pop() {
                Some(k) => k,
                None => {
                    slots.push(self.make_slot(tree, scene)?);
                    slots.len() - 1
                }
            };
            slots[k].index.set(Some(i));
            (self.fill)(&slots[k].row, i)?;
        }
        if refill {
            for s in &slots {
                if let Some(i) = s.index.get().filter(|i| have.contains(i)) {
                    (self.fill)(&s.row, i)?;
                }
            }
        }
        // A spare one keeps showing its row, unless that row is gone.
        for &k in &free {
            if slots[k].index.get().is_some_and(|i| i >= count) {
                slots[k].index.set(None);
            }
        }
        // In the tree in the order of their rows: Tab and the window's map
        // follow it.
        let mut order: Vec<usize> = (0..slots.len()).collect();
        order.sort_by_key(|&k| slots[k].index.get().unwrap_or(usize::MAX));
        for (at, &k) in order.iter().enumerate() {
            let s = &slots[k];
            if tree.children(self.content).get(at) != Some(&s.holder) {
                tree.detach(s.holder);
                tree.insert(self.content, at, s.holder);
            }
            self.put(tree, s)?;
        }
        *self.slots.borrow_mut() = slots;
        Ok(())
    }

    /// Makes a row's slot (shown when the list is).
    fn make_slot(&self, tree: &mut Tree, scene: &mut Scene) -> Result<Rc<Slot<R>>> {
        let row = (self.make)(tree)?;
        let across = match self.shape {
            Shape::Rows(_) => Align::Stretch,
            Shape::Cells(..) => Align::Start,
        };
        let holder = tree.add(
            Kind::Padding(Insets::default()),
            Props::aligned(across, Align::Start),
        );
        tree.append(holder, row.node());
        tree.append(self.content, holder);
        let slot = Rc::new(Slot {
            holder,
            row,
            index: Cell::new(None),
            visual: RefCell::default(),
        });
        if self.shown.get() {
            self.show_slot(tree, scene, &slot)?;
        }
        Ok(slot)
    }

    fn show_slot(&self, tree: &Tree, scene: &mut Scene, slot: &Slot<R>) -> Result<()> {
        let visual = self.cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, slot.holder, &visual)?;
        slot.row.show(tree, scene)?;
        visual.SetIsVisible(slot.index.get().is_some())?;
        *slot.visual.borrow_mut() = Some(visual);
        Ok(())
    }

    /// Puts a slot's row at its place, one size (hidden: none).
    fn put(&self, tree: &mut Tree, s: &Slot<R>) -> Result<()> {
        let shows = s.index.get().is_some();
        if let Some(v) = s.visual.borrow().as_ref() {
            if v.IsVisible()? != shows {
                v.SetIsVisible(shows)?;
            }
        }
        let ((x, y), (w, h)) = match s.index.get() {
            Some(i) => (self.at(i), self.size()),
            None => ((0.0, 0.0), (Some(0.0), 0.0)),
        };
        let insets = Insets {
            start: x,
            top: y,
            end: 0.0,
            bottom: 0.0,
        };
        if !matches!(tree.kind(s.holder), Kind::Padding(i) if *i == insets) {
            tree.set_kind(s.holder, Kind::Padding(insets));
        }
        let node = s.row.node();
        let props = tree.props(node);
        let want = Props {
            min: Size::new(w.unwrap_or(0.0), h),
            max: Size::new(w.unwrap_or(f32::INFINITY), h),
            ..props
        };
        if props != want {
            tree.set_props(node, want);
        }
        Ok(())
    }

    /// Whether rows are to be made: where the view is now, or a grid's
    /// lines for its width.
    fn check(&self, tree: &Tree) {
        if self.asked.get().is_some() {
            return;
        }
        let relines = match self.shape {
            Shape::Cells(c, gap) => fit(tree.frame(self.content).w, c.w, gap) != self.columns.get(),
            Shape::Rows(_) => false,
        };
        let made: HashSet<usize> = self
            .slots
            .borrow()
            .iter()
            .filter_map(|s| s.index.get())
            .collect();
        let y = self.view.state().offset.1;
        let missing = self.span(y).any(|i| !made.contains(&i));
        if relines || missing {
            self.ask(None, relines);
        }
    }

    /// The made row node `node` is in, and its index.
    fn row_of(&self, node: NodeId) -> Option<(usize, Rc<Slot<R>>)> {
        let k = *self.owner.borrow().get(&node)?;
        let slot = Rc::clone(self.slots.borrow().get(k)?);
        slot.index.get().map(|i| (i, slot))
    }

    /// Row `index` becomes the current one: the window's map follows.
    fn set_current(&self, index: usize) {
        if self.current.replace(index) != index {
            self.cx.remap();
        }
    }

    /// The node of row `index`'s widget, when it is made.
    fn node_of(&self, index: usize) -> Option<NodeId> {
        self.slots
            .borrow()
            .iter()
            .find(|s| s.index.get() == Some(index))
            .map(|s| s.row.node())
    }

    /// A key for the current row: whether it moved.
    fn key(&self, window: &Window, chord: Chord) -> bool {
        let count = self.count.get();
        let ends = chord.mods == Mods::CTRL && matches!(chord.key, Key::HOME | Key::END);
        if count == 0 || (chord.mods != Mods::NONE && !ends) {
            return false;
        }
        let grid = matches!(self.shape, Shape::Cells(..));
        let columns = self.columns.get().max(1) as isize;
        let (_, py) = self.pitch();
        let viewport = self.view.state().viewport.h;
        let page = ((viewport / py).floor() as isize - 1).max(1) * columns;
        let i = self.current.get() as isize;
        let last = count as isize - 1;
        let forward = if self.cx.rtl() { -1 } else { 1 };
        let to = match chord.key {
            Key::UP => i - columns,
            Key::DOWN => i + columns,
            Key::LEFT if grid => i - forward,
            Key::RIGHT if grid => i + forward,
            Key::PAGE_UP => (i - page).max(0),
            Key::PAGE_DOWN => (i + page).min(last),
            Key::HOME => 0,
            Key::END => last,
            _ => return false,
        };
        if (0..=last).contains(&to) && to != i {
            self.go_to(window, to as usize);
        }
        true
    }

    /// Moves to row `index`: made where the view goes, brought into view,
    /// then focused with its ring. Until that row is made the focus stays
    /// on the row it was on (still the tab stop), so keys that come before
    /// go on from `index`.
    fn go_to(&self, window: &Window, index: usize) {
        self.current.set(index);
        let y = self.reveal(index);
        if y != self.view.state().offset.1 {
            self.view.scroll_to((0.0, y), true);
        }
        self.ask(Some(y), false);
        if let Some(node) = self.node_of(index) {
            self.cx.remap();
            window.focus(Some(node), Some(true));
            return;
        }
        let weak = Weak::clone(&self.me);
        let window = window.clone();
        self.cx.when_laid_out(move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            if me.current.get() != index {
                return;
            }
            me.cx.remap();
            if let Some(node) = me.node_of(index) {
                window.focus(Some(node), Some(true));
            }
        });
    }
}

/// Cells of `cell` wide, `gap` apart, to a line `width` wide (one at
/// least).
fn fit(width: f32, cell: f32, gap: f32) -> usize {
    if width <= 0.0 || cell <= 0.0 {
        return 1;
    }
    (((width + gap) / (cell + gap)).floor() as usize).max(1)
}

/// How far `i` is from `span` (0 inside).
fn distance(i: usize, span: &Span<usize>) -> usize {
    if i < span.start {
        span.start - i
    } else if i >= span.end {
        i + 1 - span.end
    } else {
        0
    }
}

impl<R: Widget + Clone + 'static> Widget for VirtualList<R> {
    fn node(&self) -> NodeId {
        self.0.view.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.view.show(tree, scene)?;
        for s in me.slots.borrow().clone() {
            me.show_slot(tree, scene, &s)?;
        }
        me.shown.set(true);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.view.place(tree)?;
        let mut owner = HashMap::new();
        for (k, s) in me.slots.borrow().clone().iter().enumerate() {
            if s.index.get().is_some() {
                s.row.place(tree)?;
            }
            let mut stack = vec![s.row.node()];
            while let Some(n) = stack.pop() {
                owner.insert(n, k);
                stack.extend_from_slice(tree.children(n));
            }
        }
        *me.owner.borrow_mut() = owner;
        me.check(tree);
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        me.view.interactive(map);
        let current = me.current.get();
        for s in me.slots.borrow().iter() {
            let Some(i) = s.index.get() else {
                continue;
            };
            let mut row = HashMap::new();
            s.row.interactive(&mut row);
            for (n, mut what) in row {
                // One tab stop: the current row's.
                what.focusable &= i == current;
                map.insert(n, what);
            }
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        match *event {
            Event::Focus(n, true) => {
                if let Some((i, _)) = me.row_of(n) {
                    me.set_current(i);
                }
            }
            // Clicked, a row becomes the current one and takes the focus
            // (it was not a tab stop), its ring hidden.
            Event::Invoke(n, By::Pointer) => {
                if let Some((i, s)) = me.row_of(n) {
                    me.set_current(i);
                    window.focus(Some(s.row.node()), Some(false));
                }
            }
            _ => {}
        }
        let made: Vec<R> = me
            .slots
            .borrow()
            .iter()
            .filter(|s| s.index.get().is_some())
            .map(|s| s.row.clone())
            .collect();
        for row in made {
            if row.input(window, event)? {
                return Ok(true);
            }
        }
        if let Event::Key(Some(n), chord) = *event {
            if me.row_of(n).is_some() && me.key(window, chord) {
                return Ok(true);
            }
        }
        me.view.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let s = me.view.state();
        let mut a = Access::new(me.view.scroll_node(), Role::List, me.name.clone());
        a.range = Some(Range {
            min: 0.0,
            max: f64::from((s.extent.h - s.viewport.h).max(0.0)),
            value: f64::from(s.offset.1),
            step: f64::from(WHEEL_LINE),
        });
        out.push(a);
        for (_, row) in self.made() {
            row.access(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_fit_a_line() {
        assert_eq!(fit(0.0, 40.0, 8.0), 1);
        assert_eq!(fit(40.0, 40.0, 8.0), 1);
        assert_eq!(fit(87.0, 40.0, 8.0), 1);
        assert_eq!(fit(88.0, 40.0, 8.0), 2);
        assert_eq!(fit(472.0, 40.0, 8.0), 10);
    }

    #[test]
    fn distance_from_a_span() {
        assert_eq!(distance(5, &(3..8)), 0);
        assert_eq!(distance(1, &(3..8)), 2);
        assert_eq!(distance(8, &(3..8)), 1);
        assert_eq!(distance(10, &(3..8)), 3);
    }
}
