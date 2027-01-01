//! Layout: a retained tree of nodes, laid out in DIPs.
//!
//! Containers are [`Stack`] (a row or a column, with gap, alignment and
//! wrapping), [`Grid`], `Overlay` (children on top of each other),
//! `Sides` (a bar's start, middle and end), `Scroll` and `Padding`; leaves
//! have a fixed or a measured size, and a spacer is an empty leaf that
//! takes the free space of a stack. Every node has [`Props`]: minimum and
//! maximum size, a flex factor (its share of a stack's free space), its own
//! alignment and its grid cell.
//!
//! Layout is logical: x runs from the start edge. Each container lays its
//! children out the same way in both directions, and each node's frame is
//! mirrored inside its parent at the end, so a right-to-left tree is the
//! exact mirror of the left-to-right one (`01` §3).
//!
//! Edges are snapped to physical pixels, relative to the parent, whose own
//! origin is on a pixel (from the root down): neighbours share their edges
//! and nothing is drawn between two pixels.
//!
//! Only dirty subtrees are laid out again. A change marks the node and its
//! ancestors; a clean node asked for a size it was asked before returns the
//! cached answer, and one whose box did not change keeps its children's
//! frames.

use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

/// No limit.
pub const INF: f32 = f32::INFINITY;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Size {
    pub const ZERO: Self = Self::new(0.0, 0.0);
    pub const INFINITE: Self = Self::new(INF, INF);

    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }

    fn main(self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.w,
            Axis::Vertical => self.h,
        }
    }

    fn cross(self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.h,
            Axis::Vertical => self.w,
        }
    }

    fn along(axis: Axis, main: f32, cross: f32) -> Self {
        match axis {
            Axis::Horizontal => Self::new(main, cross),
            Axis::Vertical => Self::new(cross, main),
        }
    }
}

/// A frame: position and size, DIPs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Wider than any screen: what a node shown apart ([`Tree::set_apart`])
    /// is cut to.
    pub const EVERYWHERE: Self = Self::new(-1.0e6, -1.0e6, 2.0e6, 2.0e6);

    fn along(axis: Axis, main: f32, cross: f32, main_len: f32, cross_len: f32) -> Self {
        match axis {
            Axis::Horizontal => Self::new(main, cross, main_len, cross_len),
            Axis::Vertical => Self::new(cross, main, cross_len, main_len),
        }
    }

    pub fn size(self) -> Size {
        Size::new(self.w, self.h)
    }
}

/// Which side lines start on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    #[default]
    Ltr,
    Rtl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// A row: children from the start edge to the end edge.
    Horizontal,
    /// A column: children from the top down.
    Vertical,
}

/// Where a child sits in the space it is given, on one axis. `Start` is the
/// start edge (left in a left-to-right tree, right in a right-to-left one)
/// or the top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    /// Fills the space, within the child's own minimum and maximum.
    #[default]
    Stretch,
}

/// How a stack spreads its free space along its axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    /// Between the children, none at the ends.
    SpaceBetween,
}

/// Space inside a padding node; `start` and `end` follow the direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub start: f32,
    pub top: f32,
    pub end: f32,
    pub bottom: f32,
}

impl Insets {
    pub const fn all(v: f32) -> Self {
        Self {
            start: v,
            top: v,
            end: v,
            bottom: v,
        }
    }

    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            start: horizontal,
            top: vertical,
            end: horizontal,
            bottom: vertical,
        }
    }
}

/// A row or a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    pub axis: Axis,
    /// Between neighbours along the axis.
    pub gap: f32,
    pub justify: Justify,
    /// Across the axis, for children without their own alignment.
    pub align: Align,
    /// Children that do not fit start a new line (flex is then ignored).
    pub wrap: bool,
    /// Between lines when wrapping.
    pub line_gap: f32,
}

impl Stack {
    pub const fn new(axis: Axis) -> Self {
        Self {
            axis,
            gap: 0.0,
            justify: Justify::Start,
            align: Align::Stretch,
            wrap: false,
            line_gap: 0.0,
        }
    }

    pub const fn row() -> Self {
        Self::new(Axis::Horizontal)
    }

    pub const fn column() -> Self {
        Self::new(Axis::Vertical)
    }

    /// The gap between neighbours and between lines.
    pub const fn gap(self, gap: f32) -> Self {
        Self {
            gap,
            line_gap: gap,
            ..self
        }
    }

    pub const fn justify(self, justify: Justify) -> Self {
        Self { justify, ..self }
    }

    pub const fn align(self, align: Align) -> Self {
        Self { align, ..self }
    }

    pub const fn wrap(self, line_gap: f32) -> Self {
        Self {
            wrap: true,
            line_gap,
            ..self
        }
    }
}

/// The size of a grid column or row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Track {
    Fixed(f32),
    /// As large as its largest child that spans it alone.
    Auto,
    /// A share of the space the other tracks leave; `Auto` when the space
    /// is unbounded.
    Flex(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub columns: Vec<Track>,
    /// Rows past the end are `Auto`.
    pub rows: Vec<Track>,
    pub column_gap: f32,
    pub row_gap: f32,
}

impl Grid {
    pub fn new(columns: Vec<Track>) -> Self {
        Self {
            columns,
            rows: Vec::new(),
            column_gap: 0.0,
            row_gap: 0.0,
        }
    }

    pub fn rows(self, rows: Vec<Track>) -> Self {
        Self { rows, ..self }
    }

    pub fn gaps(self, column_gap: f32, row_gap: f32) -> Self {
        Self {
            column_gap,
            row_gap,
            ..self
        }
    }
}

/// As many columns side by side as there is room for, each as wide as the
/// others: the children go down the first, then down the next, in their
/// order, so that the longest is as short as can be. One whose cell spans
/// more than one column has the whole width, and those after it begin anew
/// under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    /// No column is narrower, unless there is one only.
    pub least: f32,
    /// Nor wider, when there are too few children for more of them.
    pub largest: f32,
    /// No more columns than this.
    pub most: usize,
    pub column_gap: f32,
    pub row_gap: f32,
}

impl Columns {
    /// How many there are in `space` for `count` children.
    fn number(&self, space: f32, count: usize) -> usize {
        let room = (space + self.column_gap) / (self.least + self.column_gap);
        // An endless room has one: they would have no width.
        let room = if room.is_finite() { room as usize } else { 1 };
        room.min(self.most).min(count).max(1)
    }
}

/// Where each column begins when `heights` go down `count` of them in
/// their order, `gap` apart, the highest as low as can be: the first
/// columns take what they can, and none is left empty.
fn balance(heights: &[f32], count: usize, gap: f32) -> Vec<usize> {
    // The columns it takes when none is higher than `most`.
    let begins = |most: f32| {
        let (mut begins, mut high) = (vec![0], 0.0_f32);
        for (i, h) in heights.iter().enumerate() {
            let more = if i == begins[begins.len() - 1] {
                *h
            } else {
                high + gap + h
            };
            if more > most + 1e-3 && i > begins[begins.len() - 1] {
                begins.push(i);
                high = *h;
            } else {
                high = more;
            }
        }
        begins
    };
    // The highest column is one of these sums.
    let mut best = vec![0];
    let mut least = f32::INFINITY;
    for first in 0..heights.len() {
        let mut high = -gap;
        for h in &heights[first..] {
            high += gap + h;
            if high < least {
                let b = begins(high);
                let tallest = heights.iter().copied().fold(0.0, f32::max);
                if b.len() <= count && high + 1e-3 >= tallest {
                    (best, least) = (b, high);
                }
            }
        }
    }
    // A child higher than all the others together: what the first columns
    // took is enough for more of them.
    while best.len() < count.min(heights.len()) {
        let high = |from: usize, to: usize| heights[from..to].iter().map(|h| h + gap).sum::<f32>();
        let split = (1..heights.len())
            .filter(|i| !best.contains(i))
            .map(|i| {
                let from = best.iter().copied().filter(|b| *b < i).max().unwrap_or(0);
                let next = best.iter().copied().find(|b| *b > i);
                let to = next.unwrap_or(heights.len());
                // By how much the column gets lower.
                let halves = high(from, i).max(high(i, to));
                (i, high(from, to) - halves)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((at, _)) = split else { break };
        best.push(at);
        best.sort_unstable();
    }
    best
}

/// A child's place in a grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridCell {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
}

impl Default for GridCell {
    fn default() -> Self {
        Self::at(0, 0)
    }
}

impl GridCell {
    pub const fn at(row: usize, column: usize) -> Self {
        Self {
            row,
            column,
            row_span: 1,
            column_span: 1,
        }
    }

    pub const fn span(self, rows: usize, columns: usize) -> Self {
        Self {
            row_span: rows,
            column_span: columns,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
    Both,
}

impl ScrollAxis {
    /// Whether it scrolls sideways and up and down.
    pub fn scrolls(self) -> (bool, bool) {
        match self {
            Self::Vertical => (false, true),
            Self::Horizontal => (true, false),
            Self::Both => (true, true),
        }
    }
}

/// What a scroll node shows: its offset (from the start edge and the top,
/// within its content), the size of its content and of its viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollState {
    pub offset: (f32, f32),
    pub extent: Size,
    pub viewport: Size,
}

/// What measures a leaf: its size for the space it may take.
pub type Measure = Rc<dyn Fn(Size) -> Size>;

#[derive(Clone)]
pub enum Leaf {
    Fixed(Size),
    /// Text and other content whose size depends on the space.
    Measured(Measure),
}

impl Leaf {
    /// Its size; a measured one's rounded up to whole physical pixels at
    /// `scale`, which snapping keeps whole wherever it lands: its frame is
    /// never narrower than what it asked for (text would wrap).
    fn size(&self, available: Size, scale: f32) -> Size {
        match self {
            Self::Fixed(s) => *s,
            Self::Measured(f) => {
                let s = f(available);
                Size::new(whole(s.w, scale), whole(s.h, scale))
            }
        }
    }
}

/// `v` rounded up to whole physical pixels at `scale` (float error below a
/// thousandth of a pixel left out).
fn whole(v: f32, scale: f32) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        return v.max(0.0);
    }
    (v * scale - 1e-3).ceil() / scale
}

impl fmt::Debug for Leaf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(s) => write!(f, "Fixed({s:?})"),
            Self::Measured(_) => f.write_str("Measured"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Kind {
    Leaf(Leaf),
    Stack(Stack),
    Grid(Grid),
    Columns(Columns),
    /// Children on top of each other, each aligned in the whole box.
    Overlay,
    /// A bar's three parts, as wide as they ask: the first child at the
    /// start edge, the last at the end edge, and the second in the middle
    /// of the whole box, moved only as far as keeps it this far from the
    /// others. With no room for all three it starts after the first.
    Sides(f32),
    Scroll(ScrollAxis),
    /// Children on top of each other inside the insets.
    Padding(Insets),
}

/// A node's own constraints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Props {
    pub min: Size,
    pub max: Size,
    /// Its share of a stack's free space; 0 = its own size.
    pub flex: f32,
    /// Its alignment (horizontal, vertical) in an overlay, a padding, a
    /// scroll or a grid cell, and across a stack; the parent's when none.
    pub align: Option<(Align, Align)>,
    pub cell: GridCell,
}

impl Default for Props {
    fn default() -> Self {
        Self {
            min: Size::ZERO,
            max: Size::INFINITE,
            flex: 0.0,
            align: None,
            cell: GridCell::default(),
        }
    }
}

impl Props {
    /// Exactly this size.
    pub fn fixed(w: f32, h: f32) -> Self {
        Self {
            min: Size::new(w, h),
            max: Size::new(w, h),
            ..Self::default()
        }
    }

    pub fn flex(flex: f32) -> Self {
        Self {
            flex,
            ..Self::default()
        }
    }

    pub fn aligned(horizontal: Align, vertical: Align) -> Self {
        Self {
            align: Some((horizontal, vertical)),
            ..Self::default()
        }
    }

    pub fn in_cell(cell: GridCell) -> Self {
        Self {
            cell,
            ..Self::default()
        }
    }

    fn clamp(&self, s: Size) -> Size {
        Size::new(
            clamp(s.w, self.min.w, self.max.w),
            clamp(s.h, self.min.h, self.max.h),
        )
    }
}

/// `v` within `min`–`max`; the minimum wins when they cross.
fn clamp(v: f32, min: f32, max: f32) -> f32 {
    v.min(max).max(min)
}

/// A node of a [`Tree`]; stale once the node is removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

impl NodeId {
    /// Its slot in the tree and the slot's generation: with the tree's
    /// [`Tree::id`], what names it to assistive technology.
    pub fn parts(self) -> (u32, u32) {
        (self.index, self.generation)
    }
}

/// Sizes asked of a node and its answers, most recent last.
const CACHE: usize = 4;

struct Node {
    kind: Kind,
    props: Props,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    /// Its cached sizes are stale.
    dirty: bool,
    cache: Vec<(Size, Size)>,
    /// Measured again since its children were last placed.
    remeasured: bool,
    /// Snapped, logical (x from the start edge), relative to the parent.
    logical: Rect,
    parent_width: f32,
    /// What is shown: `logical` mirrored for a right-to-left tree.
    frame: Rect,
    /// The offset asked for; shown clamped to the content, so a layout
    /// depends only on the tree, not on earlier layouts.
    scroll_to: (f32, f32),
    scroll: ScrollState,
    /// Shown in a window of its own (see [`Tree::set_apart`]).
    apart: bool,
}

struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// A retained layout tree.
pub struct Tree {
    /// Unique in the process: what tells its nodes from another tree's.
    id: u32,
    slots: Vec<Slot>,
    free: Vec<u32>,
    root: Option<NodeId>,
    viewport: Size,
    scale: f32,
    direction: Direction,
    /// Every frame is placed again on the next layout (new scale or
    /// direction).
    force: bool,
    changed: Vec<NodeId>,
    measured: usize,
    /// The nodes added while they are noted ([`Tree::note_added`]).
    added: Option<Vec<NodeId>>,
}

impl Default for Tree {
    fn default() -> Self {
        Self::new()
    }
}

/// `v` on the pixel grid of `scale`.
pub fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

fn snap_rect(r: Rect, scale: f32) -> Rect {
    let (x0, y0) = (snap(r.x, scale), snap(r.y, scale));
    let (x1, y1) = (snap(r.x + r.w, scale), snap(r.y + r.h, scale));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The child's place in `slot` on one axis: (position, length).
fn fit(align: Align, start: f32, space: f32, desired: f32, min: f32, max: f32) -> (f32, f32) {
    let len = match align {
        Align::Stretch => clamp(space, min, max),
        _ => desired,
    };
    let offset = match align {
        Align::Start | Align::Stretch => 0.0,
        // Content larger than the space stays at the start.
        Align::Center => ((space - len) / 2.0).max(0.0),
        Align::End => (space - len).max(0.0),
    };
    (start + offset, len)
}

fn place(props: &Props, desired: Size, slot: Rect, h: Align, v: Align) -> Rect {
    let (x, w) = fit(h, slot.x, slot.w, desired.w, props.min.w, props.max.w);
    let (y, hh) = fit(v, slot.y, slot.h, desired.h, props.min.h, props.max.h);
    Rect::new(x, y, w, hh)
}

/// Where the first child starts and the extra space after each.
fn justify(j: Justify, free: f32, count: usize) -> (f32, f32) {
    match j {
        Justify::Start => (0.0, 0.0),
        Justify::Center => (free / 2.0, 0.0),
        Justify::End => (free, 0.0),
        Justify::SpaceBetween if count > 1 => (0.0, free / (count - 1) as f32),
        Justify::SpaceBetween => (0.0, 0.0),
    }
}

fn gaps(gap: f32, count: usize) -> f32 {
    gap * count.saturating_sub(1) as f32
}

impl Tree {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            slots: Vec::new(),
            free: Vec::new(),
            root: None,
            viewport: Size::ZERO,
            scale: 1.0,
            direction: Direction::Ltr,
            force: false,
            changed: Vec::new(),
            measured: 0,
            added: None,
        }
    }

    fn node(&self, id: NodeId) -> &Node {
        let slot = &self.slots[id.index as usize];
        match &slot.node {
            Some(n) if slot.generation == id.generation => n,
            _ => panic!("layout node {id:?} was removed"),
        }
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        let slot = &mut self.slots[id.index as usize];
        match &mut slot.node {
            Some(n) if slot.generation == id.generation => n,
            _ => panic!("layout node {id:?} was removed"),
        }
    }

    /// Tells this tree from every other of the process.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// True while `id` is in the tree's store (not removed).
    pub fn contains(&self, id: NodeId) -> bool {
        self.slots
            .get(id.index as usize)
            .is_some_and(|s| s.generation == id.generation && s.node.is_some())
    }

    /// A new node, not yet in the tree.
    pub fn add(&mut self, kind: Kind, props: Props) -> NodeId {
        let node = Node {
            kind,
            props,
            parent: None,
            children: Vec::new(),
            dirty: true,
            cache: Vec::new(),
            remeasured: true,
            logical: Rect::default(),
            parent_width: f32::NAN,
            frame: Rect::default(),
            scroll_to: (0.0, 0.0),
            scroll: ScrollState::default(),
            apart: false,
        };
        let id = if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.generation += 1;
            slot.node = Some(node);
            NodeId {
                index,
                generation: slot.generation,
            }
        } else {
            self.slots.push(Slot {
                generation: 0,
                node: Some(node),
            });
            NodeId {
                index: (self.slots.len() - 1) as u32,
                generation: 0,
            }
        };
        if let Some(added) = &mut self.added {
            added.push(id);
        }
        id
    }

    /// Notes each node added from now on, until [`Tree::take_added`]: all
    /// that a part of a view made, in the tree or not.
    pub fn note_added(&mut self) {
        self.added = Some(Vec::new());
    }

    /// The nodes added since [`Tree::note_added`], in order.
    pub fn take_added(&mut self) -> Vec<NodeId> {
        self.added.take().unwrap_or_default()
    }

    /// An empty leaf that takes a stack's free space.
    pub fn spacer(&mut self) -> NodeId {
        self.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0))
    }

    pub fn set_root(&mut self, id: NodeId) {
        self.root = Some(id);
        self.force = true;
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root
    }

    /// Adds `child` (not in the tree) after `parent`'s children.
    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        let at = self.node(parent).children.len();
        self.insert(parent, at, child);
    }

    /// Adds `child` (not in the tree) at `index` among `parent`'s children.
    pub fn insert(&mut self, parent: NodeId, index: usize, child: NodeId) {
        assert!(
            self.node(child).parent.is_none() && self.root != Some(child),
            "the node is already in the tree"
        );
        self.node_mut(child).parent = Some(parent);
        self.node_mut(parent).children.insert(index, child);
        self.mark(parent);
        self.changed.push(child);
    }

    /// Takes `id` out of its parent; it can be added again.
    pub fn detach(&mut self, id: NodeId) {
        if let Some(parent) = self.node_mut(id).parent.take() {
            self.node_mut(parent).children.retain(|&c| c != id);
            self.mark(parent);
            self.changed.push(id);
        }
        if self.root == Some(id) {
            self.root = None;
        }
    }

    /// Removes `id` and everything under it.
    pub fn remove(&mut self, id: NodeId) {
        self.detach(id);
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            stack.extend(self.node(n).children.iter().copied());
            self.slots[n.index as usize].node = None;
            self.free.push(n.index);
        }
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// Whether `a` comes before `b` in the tree, a parent before what it
    /// holds: what comes after is drawn over it. Not when they are not in
    /// one tree.
    pub fn is_before(&self, a: NodeId, b: NodeId) -> bool {
        let path = |id| {
            let mut path = vec![id];
            while let Some(p) = path.last().and_then(|&n| self.parent(n)) {
                path.push(p);
            }
            path.reverse();
            path
        };
        let (a, b) = (path(a), path(b));
        let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        match (shared, a.get(shared), b.get(shared)) {
            (0, ..) | (_, _, None) => false,
            (_, None, Some(_)) => true,
            (_, Some(x), Some(y)) => {
                let first = self
                    .children(a[shared - 1])
                    .iter()
                    .find(|n| *n == x || *n == y);
                first == Some(x)
            }
        }
    }

    /// True while `id` is under the root: laid out, and on show.
    pub fn attached(&self, id: NodeId) -> bool {
        let mut at = id;
        while let Some(parent) = self.parent(at) {
            at = parent;
        }
        self.root == Some(at)
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.node(id).children
    }

    pub fn kind(&self, id: NodeId) -> &Kind {
        &self.node(id).kind
    }

    pub fn props(&self, id: NodeId) -> Props {
        self.node(id).props
    }

    pub fn set_kind(&mut self, id: NodeId, kind: Kind) {
        self.node_mut(id).kind = kind;
        self.mark(id);
    }

    pub fn set_props(&mut self, id: NodeId, props: Props) {
        self.node_mut(id).props = props;
        self.mark(id);
    }

    /// `node` is shown in a window of its own beside the tree's (a menu that
    /// hangs out of its window): what it holds is laid out where it really
    /// is, and is not cut to the root's frame where it takes input or is
    /// read.
    pub fn set_apart(&mut self, id: NodeId, apart: bool) {
        self.node_mut(id).apart = apart;
    }

    /// Whether `node` is shown in a window of its own ([`Tree::set_apart`]).
    pub fn apart(&self, id: NodeId) -> bool {
        self.node(id).apart
    }

    /// Scrolls a scroll node to `offset` (from the start edge and the top);
    /// shown clamped to its content from the next layout on. Scrolling by
    /// a step starts from [`Tree::scroll`]'s offset, the one shown.
    pub fn scroll_to(&mut self, id: NodeId, offset: (f32, f32)) {
        self.node_mut(id).scroll_to = offset;
        self.mark(id);
    }

    pub fn scroll(&self, id: NodeId) -> ScrollState {
        self.node(id).scroll
    }

    /// The size `id` asks for in `available` (as the last layout's scale
    /// rounds it): where a floating surface goes depends on it.
    pub fn desired(&mut self, id: NodeId, available: Size) -> Size {
        self.measure(id, available)
    }

    /// The window's size at the last layout.
    pub fn viewport(&self) -> Size {
        self.viewport
    }

    /// How far a scroll node's content is moved where it shows (DIPs): up
    /// by its offset, and left by it, or right right to left.
    pub fn scroll_shift(&self, id: NodeId) -> (f32, f32) {
        let (x, y) = self.node(id).scroll.offset;
        match self.direction {
            Direction::Ltr => (-x, -y),
            Direction::Rtl => (x, -y),
        }
    }

    /// Marks `id` and its ancestors for layout.
    fn mark(&mut self, id: NodeId) {
        let mut at = Some(id);
        while let Some(n) = at {
            let node = self.node_mut(n);
            node.dirty = true;
            node.cache.clear();
            at = node.parent;
        }
    }

    /// Lays the tree out in `viewport` (DIPs) at `scale` (physical pixels
    /// per DIP) for `direction`. Only what changed is laid out again.
    pub fn layout(&mut self, viewport: Size, scale: f32, direction: Direction) {
        if scale != self.scale || direction != self.direction {
            self.scale = scale;
            self.direction = direction;
            self.force = true;
        }
        self.measured = 0;
        let Some(root) = self.root else {
            return;
        };
        let viewport = Size::new(snap(viewport.w, scale), snap(viewport.h, scale));
        self.viewport = viewport;
        let desired = self.measure(root, viewport);
        let props = self.node(root).props;
        let rect = place(
            &props,
            desired,
            Rect::new(0.0, 0.0, viewport.w, viewport.h),
            Align::Stretch,
            Align::Stretch,
        );
        self.arrange(root, rect, viewport.w);
        self.force = false;
    }

    /// The direction of the last layout.
    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// Nodes measured (not answered from the cache) by the last layout.
    pub fn measured(&self) -> usize {
        self.measured
    }

    /// The node's frame inside its parent, as shown.
    pub fn frame(&self, id: NodeId) -> Rect {
        self.node(id).frame
    }

    /// The node's frame in the root, as shown.
    pub fn absolute(&self, id: NodeId) -> Rect {
        let mut r = self.frame(id);
        let mut at = self.node(id).parent;
        while let Some(p) = at {
            let f = self.node(p).frame;
            r.x += f.x;
            r.y += f.y;
            at = self.node(p).parent;
        }
        r
    }

    /// Nodes whose frame changed since the last call, or that were put in
    /// a parent or taken out of one.
    pub fn take_changed(&mut self) -> Vec<NodeId> {
        let mut changed = std::mem::take(&mut self.changed);
        changed.retain(|&id| self.contains(id));
        changed.sort_by_key(|id| id.index);
        changed.dedup();
        changed
    }

    fn measure(&mut self, id: NodeId, available: Size) -> Size {
        {
            let n = self.node(id);
            if !n.dirty {
                if let Some(&(_, desired)) = n.cache.iter().rev().find(|(a, _)| *a == available) {
                    return desired;
                }
            }
        }
        self.measured += 1;
        let props = self.node(id).props;
        let inner = Size::new(available.w.min(props.max.w), available.h.min(props.max.h));
        let (content, _) = self.content(id, inner, false);
        let desired = props.clamp(content);
        let n = self.node_mut(id);
        n.dirty = false;
        n.remeasured = true;
        if n.cache.len() == CACHE {
            n.cache.remove(0);
        }
        n.cache.push((available, desired));
        desired
    }

    fn arrange(&mut self, id: NodeId, rect: Rect, parent_width: f32) {
        let snapped = snap_rect(rect, self.scale);
        let (same_box, same_size, remeasured) = {
            let n = self.node(id);
            (
                n.logical == snapped && n.parent_width == parent_width,
                n.logical.size() == snapped.size(),
                n.remeasured,
            )
        };
        let force = self.force;
        if same_box && !remeasured && !force {
            return;
        }
        let frame = match self.direction {
            Direction::Ltr => snapped,
            Direction::Rtl => Rect {
                x: parent_width - snapped.x - snapped.w,
                ..snapped
            },
        };
        let n = self.node_mut(id);
        n.logical = snapped;
        n.parent_width = parent_width;
        if n.frame != frame {
            n.frame = frame;
            self.changed.push(id);
        }
        if same_size && !remeasured && !force {
            // Only moved: the children's frames are relative to it.
            return;
        }
        let (_, rects) = self.content(id, snapped.size(), true);
        let children = self.node(id).children.clone();
        for (child, r) in children.into_iter().zip(rects) {
            self.arrange(child, r, snapped.w);
        }
        self.node_mut(id).remeasured = false;
    }

    /// The content's size in `available` and, when `place` is set, each
    /// child's frame (logical, relative to the node) for a node of exactly
    /// `available`.
    fn content(&mut self, id: NodeId, available: Size, place: bool) -> (Size, Vec<Rect>) {
        let kind = self.node(id).kind.clone();
        let children = self.node(id).children.clone();
        match kind {
            Kind::Leaf(leaf) => (leaf.size(available, self.scale), Vec::new()),
            Kind::Overlay => self.overlay(&children, available, Insets::default(), place),
            Kind::Sides(gap) => self.sides(&children, available, gap, place),
            Kind::Padding(insets) => self.overlay(&children, available, insets, place),
            Kind::Stack(s) if s.wrap => self.wrap(&children, available, s, place),
            Kind::Stack(s) => self.stack(&children, available, s, place),
            Kind::Grid(g) => self.grid(&children, available, &g, place),
            Kind::Columns(c) => self.columns(&children, available, c, place),
            Kind::Scroll(axis) => self.scrolled(id, &children, available, axis, place),
        }
    }

    fn own_align(&self, child: NodeId) -> (Align, Align) {
        self.node(child)
            .props
            .align
            .unwrap_or((Align::Stretch, Align::Stretch))
    }

    /// The child's alignment across a stack of `axis`.
    fn cross_align(&self, child: NodeId, axis: Axis, stack: Align) -> Align {
        match (self.node(child).props.align, axis) {
            (Some((_, v)), Axis::Horizontal) => v,
            (Some((h, _)), Axis::Vertical) => h,
            (None, _) => stack,
        }
    }

    fn overlay(
        &mut self,
        children: &[NodeId],
        available: Size,
        insets: Insets,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let inner = Size::new(
            (available.w - insets.start - insets.end).max(0.0),
            (available.h - insets.top - insets.bottom).max(0.0),
        );
        let mut content = Size::ZERO;
        let mut desired = Vec::with_capacity(children.len());
        for &c in children {
            let d = self.measure(c, inner);
            content = Size::new(content.w.max(d.w), content.h.max(d.h));
            desired.push(d);
        }
        let size = Size::new(
            content.w + insets.start + insets.end,
            content.h + insets.top + insets.bottom,
        );
        if !place_children {
            return (size, Vec::new());
        }
        let slot = Rect::new(insets.start, insets.top, inner.w, inner.h);
        let rects = children
            .iter()
            .zip(desired)
            .map(|(&c, d)| {
                let (h, v) = self.own_align(c);
                place(&self.node(c).props, d, slot, h, v)
            })
            .collect();
        (size, rects)
    }

    /// See [`Kind::Sides`].
    fn sides(
        &mut self,
        children: &[NodeId],
        available: Size,
        gap: f32,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let space = Size::new(INF, available.h);
        let sizes: Vec<Size> = children.iter().map(|&c| self.measure(c, space)).collect();
        let wide = sizes.iter().filter(|d| d.w > 0.0).count();
        let size = Size::new(
            sizes.iter().map(|d| d.w).sum::<f32>() + gaps(gap, wide),
            sizes.iter().map(|d| d.h).fold(0.0, f32::max),
        );
        if !place_children {
            return (size, Vec::new());
        }
        let last = children.len().saturating_sub(1);
        // What a part that shows nothing would be kept from.
        let beside = |i: usize| {
            sizes
                .get(i)
                .map_or(0.0, |d| if d.w > 0.0 { d.w + gap } else { 0.0 })
        };
        let rects = children
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let d = sizes[i];
                let x = if i == 0 {
                    0.0
                } else if i == last {
                    available.w - d.w
                } else {
                    clamp(
                        (available.w - d.w) / 2.0,
                        beside(0),
                        available.w - beside(last) - d.w,
                    )
                };
                let p = self.node(c).props;
                let (y, h) = fit(self.own_align(c).1, 0.0, available.h, d.h, p.min.h, p.max.h);
                Rect::new(x, y, d.w, h)
            })
            .collect();
        (size, rects)
    }

    fn stack(
        &mut self,
        children: &[NodeId],
        available: Size,
        s: Stack,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let ax = s.axis;
        let count = children.len();
        let (main_space, cross_space) = (available.main(ax), available.cross(ax));
        let gaps = gaps(s.gap, count);
        let flexes: Vec<f32> = children
            .iter()
            .map(|&c| self.node(c).props.flex.max(0.0))
            .collect();
        let total_flex: f32 = flexes.iter().sum();
        let flexing = total_flex > 0.0 && main_space.is_finite();
        let mut sizes = vec![Size::ZERO; count];
        let mut mains = vec![0.0; count];
        let mut used = 0.0;
        for i in 0..count {
            if !flexing || flexes[i] == 0.0 {
                let d = self.measure(children[i], Size::along(ax, INF, cross_space));
                sizes[i] = d;
                mains[i] = d.main(ax);
                used += mains[i];
            }
        }
        if flexing {
            let free = (main_space - used - gaps).max(0.0);
            for i in 0..count {
                if flexes[i] > 0.0 {
                    let share = free * flexes[i] / total_flex;
                    let d = self.measure(children[i], Size::along(ax, share, cross_space));
                    let p = self.node(children[i]).props;
                    sizes[i] = d;
                    mains[i] = clamp(share, p.min.main(ax), p.max.main(ax));
                    used += mains[i];
                }
            }
        }
        let main = used + gaps;
        let cross = sizes.iter().map(|d| d.cross(ax)).fold(0.0, f32::max);
        let size = Size::along(ax, main, cross);
        if !place_children {
            return (size, Vec::new());
        }
        let (mut at, extra) = justify(s.justify, (main_space - main).max(0.0), count);
        let mut rects = Vec::with_capacity(count);
        for i in 0..count {
            let c = children[i];
            let p = self.node(c).props;
            let align = self.cross_align(c, ax, s.align);
            let (pos, len) = fit(
                align,
                0.0,
                cross_space,
                sizes[i].cross(ax),
                p.min.cross(ax),
                p.max.cross(ax),
            );
            rects.push(Rect::along(ax, at, pos, mains[i], len));
            at += mains[i] + s.gap + extra;
        }
        (size, rects)
    }

    fn wrap(
        &mut self,
        children: &[NodeId],
        available: Size,
        s: Stack,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let ax = s.axis;
        let (main_space, cross_space) = (available.main(ax), available.cross(ax));
        let sizes: Vec<Size> = children
            .iter()
            .map(|&c| self.measure(c, Size::along(ax, main_space, cross_space)))
            .collect();
        // (first child, end, main length, cross length) of each line.
        let mut lines: Vec<(usize, usize, f32, f32)> = Vec::new();
        let (mut first, mut main, mut cross) = (0, 0.0_f32, 0.0_f32);
        for (i, d) in sizes.iter().enumerate() {
            let m = d.main(ax);
            if i > first && main + s.gap + m > main_space + 1e-3 {
                lines.push((first, i, main, cross));
                (first, main, cross) = (i, 0.0, 0.0);
            }
            main = if i == first { m } else { main + s.gap + m };
            cross = cross.max(d.cross(ax));
        }
        if !sizes.is_empty() {
            lines.push((first, sizes.len(), main, cross));
        }
        let size = Size::along(
            ax,
            lines.iter().map(|l| l.2).fold(0.0, f32::max),
            lines.iter().map(|l| l.3).sum::<f32>() + gaps(s.line_gap, lines.len()),
        );
        if !place_children {
            return (size, Vec::new());
        }
        let mut rects = Vec::with_capacity(children.len());
        let mut line_at = 0.0;
        for (first, end, line_main, line_cross) in lines {
            let (mut at, extra) =
                justify(s.justify, (main_space - line_main).max(0.0), end - first);
            for i in first..end {
                let c = children[i];
                let p = self.node(c).props;
                let align = self.cross_align(c, ax, s.align);
                let (pos, len) = fit(
                    align,
                    line_at,
                    line_cross,
                    sizes[i].cross(ax),
                    p.min.cross(ax),
                    p.max.cross(ax),
                );
                let m = sizes[i].main(ax);
                rects.push(Rect::along(ax, at, pos, m, len));
                at += m + s.gap + extra;
            }
            line_at += line_cross + s.line_gap;
        }
        (size, rects)
    }

    /// See [`Columns`].
    fn columns(
        &mut self,
        children: &[NodeId],
        available: Size,
        c: Columns,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let whole: Vec<bool> = children
            .iter()
            .map(|&n| self.node(n).props.cell.column_span > 1)
            .collect();
        let count = whole.iter().filter(|w| !**w).count();
        let number = c.number(available.w, count);
        // On whole pixels, as it is laid out: a text is as high as it was
        // measured.
        let width = (available.w - gaps(c.column_gap, number)) / number as f32;
        let width = if number == count {
            width.min(c.largest)
        } else {
            width
        };
        let width = (width * self.scale).floor() / self.scale;
        let sizes: Vec<Size> = (children.iter().zip(&whole))
            .map(|(&n, whole)| {
                let w = if *whole { available.w } else { width };
                self.measure(n, Size::new(w, INF))
            })
            .collect();
        let mut slots = vec![(0, 0.0_f32); children.len()];
        let (mut top, mut first, mut wide) = (0.0_f32, 0, 0.0_f32);
        while first < children.len() {
            if whole[first] {
                slots[first] = (0, top);
                wide = wide.max(sizes[first].w);
                top += sizes[first].h + c.row_gap;
                first += 1;
                continue;
            }
            let run = whole[first..].iter().take_while(|w| !**w).count();
            let heights: Vec<f32> = sizes[first..first + run].iter().map(|s| s.h).collect();
            let begins = balance(&heights, number, c.row_gap);
            let mut end = top;
            for (k, b) in begins.iter().enumerate() {
                let until = begins.get(k + 1).copied().unwrap_or(run);
                let mut y = top;
                for i in first + b..first + until {
                    slots[i] = (k, y);
                    y += sizes[i].h + c.row_gap;
                    let x = k as f32 * (width + c.column_gap);
                    wide = wide.max(x + sizes[i].w);
                }
                end = end.max(y);
            }
            top = end;
            first += run;
        }
        let size = Size::new(wide, (top - c.row_gap).max(0.0));
        if !place_children {
            return (size, Vec::new());
        }
        let rects = (children.iter().zip(&whole).zip(&sizes).zip(&slots))
            .map(|(((&n, whole), d), (k, y))| {
                let p = self.node(n).props;
                let x = *k as f32 * (width + c.column_gap);
                let w = if *whole { available.w } else { width };
                let (x, w) = fit(self.own_align(n).0, x, w, d.w, p.min.w, p.max.w);
                Rect::new(x, *y, w, d.h)
            })
            .collect();
        (size, rects)
    }

    fn grid(
        &mut self,
        children: &[NodeId],
        available: Size,
        g: &Grid,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let columns = g.columns.len().max(1);
        let cells: Vec<GridCell> = children
            .iter()
            .map(|&c| {
                let cell = self.node(c).props.cell;
                let column = cell.column.min(columns - 1);
                GridCell {
                    row: cell.row,
                    column,
                    row_span: cell.row_span.max(1),
                    column_span: cell.column_span.clamp(1, columns - column),
                }
            })
            .collect();
        let rows = cells
            .iter()
            .map(|c| c.row + c.row_span)
            .max()
            .unwrap_or(0)
            .max(g.rows.len())
            .max(1);
        let column_track = |i: usize| g.columns.get(i).copied().unwrap_or(Track::Auto);
        let row_track = |i: usize| g.rows.get(i).copied().unwrap_or(Track::Auto);

        let widths = {
            let flexing = available.w.is_finite();
            let tracks: Vec<Track> = (0..columns).map(column_track).collect();
            let mut auto = vec![0.0_f32; columns];
            for (i, &c) in children.iter().enumerate() {
                let cell = cells[i];
                let sized_by_content = match tracks[cell.column] {
                    Track::Auto => true,
                    Track::Flex(_) => !flexing,
                    Track::Fixed(_) => false,
                };
                if cell.column_span == 1 && sized_by_content {
                    let d = self.measure(c, Size::INFINITE);
                    auto[cell.column] = auto[cell.column].max(d.w);
                }
            }
            // A cell spanning columns sized by their content widens them
            // evenly where it needs more than they give (the narrower
            // spans first), as a grid does on the web and in WinUI.
            let by_content = |k: usize| match tracks[k] {
                Track::Auto => true,
                Track::Flex(_) => !flexing,
                Track::Fixed(_) => false,
            };
            let mut spans: Vec<(usize, f32)> = Vec::new();
            for (i, &c) in children.iter().enumerate() {
                let cell = cells[i];
                let range = cell.column..cell.column + cell.column_span;
                if cell.column_span > 1 && range.clone().all(by_content) {
                    spans.push((i, self.measure(c, Size::INFINITE).w));
                }
            }
            spans.sort_by_key(|&(i, _)| cells[i].column_span);
            for (i, w) in spans {
                let cell = cells[i];
                let range = cell.column..cell.column + cell.column_span;
                let have =
                    auto[range.clone()].iter().sum::<f32>() + gaps(g.column_gap, cell.column_span);
                if w > have {
                    let more = (w - have) / cell.column_span as f32;
                    for k in range {
                        auto[k] += more;
                    }
                }
            }
            tracks_sizes(&tracks, &auto, available.w, g.column_gap, flexing)
        };
        let span_width = |cell: GridCell| -> f32 {
            widths[cell.column..cell.column + cell.column_span]
                .iter()
                .sum::<f32>()
                + gaps(g.column_gap, cell.column_span)
        };
        let heights = {
            let flexing = available.h.is_finite();
            let tracks: Vec<Track> = (0..rows).map(row_track).collect();
            let mut auto = vec![0.0_f32; rows];
            for (i, &c) in children.iter().enumerate() {
                let cell = cells[i];
                let sized_by_content = match tracks[cell.row] {
                    Track::Auto => true,
                    Track::Flex(_) => !flexing,
                    Track::Fixed(_) => false,
                };
                if cell.row_span == 1 && sized_by_content {
                    let d = self.measure(c, Size::new(span_width(cell), INF));
                    auto[cell.row] = auto[cell.row].max(d.h);
                }
            }
            tracks_sizes(&tracks, &auto, available.h, g.row_gap, flexing)
        };
        let size = Size::new(
            widths.iter().sum::<f32>() + gaps(g.column_gap, columns),
            heights.iter().sum::<f32>() + gaps(g.row_gap, rows),
        );
        if !place_children {
            return (size, Vec::new());
        }
        let starts = |sizes: &[f32], gap: f32| -> Vec<f32> {
            let mut at = 0.0;
            sizes
                .iter()
                .map(|s| {
                    let start = at;
                    at += s + gap;
                    start
                })
                .collect()
        };
        let (xs, ys) = (starts(&widths, g.column_gap), starts(&heights, g.row_gap));
        let mut rects = Vec::with_capacity(children.len());
        for (i, &c) in children.iter().enumerate() {
            let cell = cells[i];
            let slot = Rect::new(
                xs[cell.column],
                ys[cell.row],
                span_width(cell),
                heights[cell.row..cell.row + cell.row_span]
                    .iter()
                    .sum::<f32>()
                    + gaps(g.row_gap, cell.row_span),
            );
            let d = self.measure(c, slot.size());
            let (h, v) = self.own_align(c);
            rects.push(place(&self.node(c).props, d, slot, h, v));
        }
        (size, rects)
    }

    fn scrolled(
        &mut self,
        id: NodeId,
        children: &[NodeId],
        available: Size,
        axis: ScrollAxis,
        place_children: bool,
    ) -> (Size, Vec<Rect>) {
        let (sx, sy) = axis.scrolls();
        let space = Size::new(
            if sx { INF } else { available.w },
            if sy { INF } else { available.h },
        );
        let mut content = Size::ZERO;
        let mut desired = Vec::with_capacity(children.len());
        for &c in children {
            let d = self.measure(c, space);
            content = Size::new(content.w.max(d.w), content.h.max(d.h));
            desired.push(d);
        }
        let size = Size::new(
            if sx {
                content.w.min(available.w)
            } else {
                content.w
            },
            if sy {
                content.h.min(available.h)
            } else {
                content.h
            },
        );
        if !place_children {
            return (size, Vec::new());
        }
        let viewport = available;
        let extent = Size::new(
            if sx {
                content.w.max(viewport.w)
            } else {
                viewport.w
            },
            if sy {
                content.h.max(viewport.h)
            } else {
                viewport.h
            },
        );
        let node = self.node_mut(id);
        let asked = node.scroll_to;
        let offset = (
            asked.0.clamp(0.0, extent.w - viewport.w),
            asked.1.clamp(0.0, extent.h - viewport.h),
        );
        node.scroll = ScrollState {
            offset,
            extent,
            viewport,
        };
        let slot = Rect::new(-offset.0, -offset.1, extent.w, extent.h);
        let rects = children
            .iter()
            .zip(desired)
            .map(|(&c, d)| {
                let (h, v) = self.own_align(c);
                place(&self.node(c).props, d, slot, h, v)
            })
            .collect();
        (size, rects)
    }
}

/// Track sizes: fixed ones as given, content-sized ones from `auto`, flex
/// ones sharing what is left of `space` when `flexing`.
fn tracks_sizes(tracks: &[Track], auto: &[f32], space: f32, gap: f32, flexing: bool) -> Vec<f32> {
    let mut sizes: Vec<f32> = tracks
        .iter()
        .zip(auto)
        .map(|(t, &a)| match t {
            Track::Fixed(v) => *v,
            Track::Auto => a,
            Track::Flex(_) if flexing => 0.0,
            Track::Flex(_) => a,
        })
        .collect();
    if flexing {
        let total: f32 = tracks
            .iter()
            .map(|t| match t {
                Track::Flex(f) => f.max(0.0),
                _ => 0.0,
            })
            .sum();
        if total > 0.0 {
            let used: f32 = sizes.iter().sum();
            let free = (space - used - gaps(gap, tracks.len())).max(0.0);
            for (s, t) in sizes.iter_mut().zip(tracks) {
                if let Track::Flex(f) = t {
                    *s = free * f.max(0.0) / total;
                }
            }
        }
    }
    sizes
}
