//! What a window's widgets are to assistive technology, given to Windows'
//! UI Automation (`01` §3: a provider per window exposing the widget tree).
//!
//! An app gives a window where to read its widgets ([`crate::Window::set_access`]):
//! their [`Access`] entries with the layout tree, as a [`Snapshot`]. An
//! entry is an element; its parent is the nearest entry above its node in
//! the layout tree, and siblings keep the tree's order (the reading order).
//! What is out of the tree (a closed popup, a collapsed panel) is not an
//! element. The window's providers ([`provider`]) answer UI Automation from
//! the snapshot, read again when something may have changed; after input, a
//! layout or [`crate::Window::access_changed`], while a client listens, the
//! window compares it with the last one it reported and raises the events
//! of what changed ([`changes`]). Nothing runs at rest, and nothing is read
//! while no client listens.
//!
//! Each role's control type and patterns ([`control`], [`patterns`]): the
//! W3C's mapping of WAI-ARIA's roles to UI Automation (Core-AAM), with the
//! patterns UI Automation's control types require where it names none, and
//! Windows 11's own controls (WinUI) where it says nothing.
//!
//! [`contrast`] measures the contrast of the text a window shows.

pub mod contrast;
pub(crate) mod provider;
mod text;

pub use provider::{held, meanwhile};

use std::collections::HashMap;
use std::rc::Rc;

use crate::input::intersect;
use crate::layout::{Direction, Kind, NodeId, Rect, ScrollAxis, ScrollState, Tree};
use crate::widgets::{Access, Checked, Role};

/// What a field of text shows, for reading it by character, word and line
/// (UI Automation's text pattern). Offsets are UTF-16 code units.
pub trait TextView {
    /// All of its text.
    fn text(&self) -> String;
    /// The selection: where it started and where the caret is (the same
    /// offset when nothing is selected).
    fn selection(&self) -> (usize, usize);
    /// Where the text `from..to` shows, in the window (DIPs): a box for
    /// each line it is on.
    fn rects(&self, from: usize, to: usize) -> Vec<Rect>;
    /// The offset nearest a point of the window (DIPs).
    fn offset_at(&self, x: f32, y: f32) -> usize;
    /// Where the caret may stop: the edges of the clusters, from 0 to the
    /// text's length.
    fn stops(&self) -> Vec<usize>;
    /// Where its words start, as Ctrl with an arrow goes, with 0 and the
    /// text's length.
    fn words(&self) -> Vec<usize>;
    /// Where its lines start as it shows them, after the first; none for a
    /// text of one line.
    fn lines(&self) -> Vec<usize>;
    /// Selects `from..to`, the caret at `to`, as the user would.
    fn select(&self, from: usize, to: usize);
}

/// The words of the roles UI Automation has no word of its own for, in the
/// app's language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words {
    /// A switch ("toggle switch", Windows' word for its own).
    pub switch: String,
    /// A message read at once (WAI-ARIA's "alert").
    pub alert: String,
    /// A message read when the reader is free ("status").
    pub status: String,
}

/// UI Automation's control types the roles are given as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Control {
    Button,
    CheckBox,
    ComboBox,
    Edit,
    Group,
    List,
    ListItem,
    Menu,
    MenuItem,
    Pane,
    ProgressBar,
    RadioButton,
    Slider,
    Spinner,
    Tab,
    TabItem,
    Text,
    TitleBar,
    ToolTip,
}

/// UI Automation's control patterns the elements support.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pattern {
    Invoke,
    Toggle,
    Value,
    RangeValue,
    Selection,
    SelectionItem,
    ExpandCollapse,
    Scroll,
    ScrollItem,
    Text,
}

/// The control type of a role (see the module).
pub fn control(role: Role) -> Control {
    match role {
        Role::Button | Role::ToggleButton | Role::Switch => Control::Button,
        Role::CheckBox => Control::CheckBox,
        Role::RadioButton => Control::RadioButton,
        // Core-AAM: a radiogroup is a list.
        Role::RadioGroup => Control::List,
        Role::TabList => Control::Tab,
        Role::Tab => Control::TabItem,
        Role::Slider => Control::Slider,
        Role::SpinButton => Control::Spinner,
        Role::ProgressBar => Control::ProgressBar,
        Role::Text | Role::Heading => Control::Text,
        Role::ToolTip => Control::ToolTip,
        // Core-AAM: an alert and a status are groups with a word of their
        // own.
        Role::Group | Role::Alert | Role::Status => Control::Group,
        // Core-AAM: a dialog is a pane (marked a dialog).
        Role::Pane | Role::Dialog => Control::Pane,
        Role::Edit => Control::Edit,
        Role::Menu => Control::Menu,
        Role::MenuItem => Control::MenuItem,
        Role::List => Control::List,
        Role::ListItem => Control::ListItem,
        Role::ComboBox => Control::ComboBox,
        Role::TitleBar => Control::TitleBar,
    }
}

/// The patterns an element supports (see the module).
pub fn patterns(e: &Element) -> Vec<Pattern> {
    let a = &e.access;
    match a.role {
        // A button that shows and hides something (a disclosure) expands
        // and collapses, and is not invoked as well (WinUI's Expander).
        Role::Button if a.expanded.is_some() => vec![Pattern::ExpandCollapse],
        Role::Button => vec![Pattern::Invoke],
        Role::ToggleButton | Role::Switch | Role::CheckBox => vec![Pattern::Toggle],
        Role::RadioButton => vec![Pattern::SelectionItem, Pattern::Toggle],
        Role::TabList | Role::List => vec![Pattern::Selection],
        Role::Tab => vec![Pattern::SelectionItem],
        // A number in its range; its value as read out, as Core-AAM gives
        // `aria-valuetext` (read only). An indeterminate progress bar has
        // neither.
        Role::Slider | Role::SpinButton | Role::ProgressBar => {
            let mut p = Vec::new();
            if a.range.is_some() {
                p.push(Pattern::RangeValue);
            }
            if a.value.is_some() {
                p.push(Pattern::Value);
            }
            p
        }
        Role::Pane if e.scroll.is_some() => vec![Pattern::Scroll],
        Role::Edit if a.text.is_some() => vec![Pattern::Value, Pattern::Text],
        Role::Edit => vec![Pattern::Value],
        Role::MenuItem if a.checked.is_some() => vec![Pattern::Toggle],
        Role::MenuItem if a.expanded.is_some() => vec![Pattern::ExpandCollapse],
        Role::MenuItem => vec![Pattern::Invoke],
        Role::ListItem => {
            let mut p = vec![Pattern::Invoke];
            if a.selected.is_some() {
                p.push(Pattern::SelectionItem);
            }
            if e.scroller.is_some() {
                p.push(Pattern::ScrollItem);
            }
            p
        }
        Role::ComboBox => vec![Pattern::ExpandCollapse, Pattern::Value],
        Role::Text
        | Role::Heading
        | Role::ToolTip
        | Role::Group
        | Role::Alert
        | Role::Status
        | Role::Pane
        | Role::Menu
        | Role::Dialog
        | Role::RadioGroup
        | Role::TitleBar => Vec::new(),
    }
}

/// How a message is read when it shows or changes (UI Automation's live
/// setting): none for what is not a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    /// When the reader is free (a status).
    Polite,
    /// At once (an alert).
    Assertive,
}

pub fn live(role: Role) -> Option<Live> {
    match role {
        Role::Alert => Some(Live::Assertive),
        Role::Status => Some(Live::Polite),
        _ => None,
    }
}

/// An element of a window as last read.
#[derive(Clone, Debug)]
pub struct Element {
    pub access: Access,
    /// Its frame in the window, DIPs.
    pub rect: Rect,
    /// The part of the window it can show in: the root's frame inside the
    /// scroll viewports around it ([`Rect::EVERYWHERE`] inside them in a
    /// part shown apart).
    pub clip: Rect,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// The scroll node it is in.
    pub scroller: Option<NodeId>,
    /// The node shown apart it is in ([`Tree::set_apart`]); none: in the
    /// window itself.
    pub part: Option<NodeId>,
    /// How its own node scrolls, when it is a scroll node.
    pub scroll: Option<(ScrollAxis, ScrollState)>,
    /// A field's text and selection as they were when read.
    pub text: Option<(String, (usize, usize))>,
}

impl Element {
    /// What of it shows (empty when nothing).
    pub fn visible(&self) -> Rect {
        intersect(self.rect, self.clip)
    }

    pub fn shows(&self) -> bool {
        let v = self.visible();
        v.w > 0.0 && v.h > 0.0
    }

    pub fn control(&self) -> Control {
        control(self.access.role)
    }

    pub fn patterns(&self) -> Vec<Pattern> {
        patterns(self)
    }

    pub fn supports(&self, p: Pattern) -> bool {
        patterns(self).contains(&p)
    }

    /// A field's text and selection as they were when read.
    pub fn text_state(&self) -> Option<(String, (usize, usize))> {
        self.text.clone()
    }
}

/// A scroll node where the last layout put it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroller {
    /// Its viewport in the window, DIPs.
    pub rect: Rect,
    pub axis: ScrollAxis,
    pub state: ScrollState,
}

/// A window's elements as read at one moment (see the module).
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The layout tree's [`Tree::id`].
    pub tree: u32,
    /// Laid out right to left.
    pub rtl: bool,
    /// The roles' words in the app's language now.
    pub words: Words,
    /// Depth first, an element before what it holds: later ones are on
    /// top.
    pub elements: Vec<Element>,
    /// The elements under no other, in order, of the window itself (not of
    /// a part shown apart).
    pub roots: Vec<usize>,
    /// Each part shown in a window of its own ([`Tree::set_apart`]): its
    /// elements under no other, in order.
    pub parts: HashMap<NodeId, Vec<usize>>,
    by_node: HashMap<NodeId, usize>,
    /// Each node under an element: the nearest element at or above it.
    owners: HashMap<NodeId, usize>,
    scrollers: HashMap<NodeId, Scroller>,
}

impl Snapshot {
    /// Reads `entries` with `tree` as last laid out. An entry whose node is
    /// not in the tree is left out; of two for one node, the first counts.
    pub fn new(tree: &Tree, entries: Vec<Access>) -> Self {
        let mut wanted: HashMap<NodeId, Access> = HashMap::with_capacity(entries.len());
        for a in entries {
            wanted.entry(a.node).or_insert(a);
        }
        let mut s = Self {
            tree: tree.id(),
            rtl: tree.direction() == Direction::Rtl,
            ..Self::default()
        };
        if let Some(root) = tree.root() {
            let clip = tree.frame(root);
            s.walk(tree, &mut wanted, root, (0.0, 0.0), clip, None, None, None);
        }
        s
    }

    /// With the roles' words in the app's language.
    #[must_use]
    pub fn with_words(mut self, words: Words) -> Self {
        self.words = words;
        self
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &mut self,
        tree: &Tree,
        wanted: &mut HashMap<NodeId, Access>,
        id: NodeId,
        origin: (f32, f32),
        clip: Rect,
        parent: Option<usize>,
        scroller: Option<NodeId>,
        part: Option<NodeId>,
    ) {
        let f = tree.frame(id);
        let rect = Rect::new(origin.0 + f.x, origin.1 + f.y, f.w, f.h);
        let scroll = match tree.kind(id) {
            Kind::Scroll(axis) => Some((*axis, tree.scroll(id))),
            _ => None,
        };
        // Shown in a window of its own: its elements are that window's, and
        // not cut to this one.
        let (clip, parent, part) = if tree.apart(id) {
            (Rect::EVERYWHERE, None, Some(id))
        } else {
            (clip, parent, part)
        };
        let mut parent = parent;
        if let Some(access) = wanted.remove(&id) {
            let index = self.elements.len();
            let text = access.text.as_ref().map(|t| (t.text(), t.selection()));
            self.elements.push(Element {
                access,
                rect,
                clip,
                parent,
                children: Vec::new(),
                scroller,
                part,
                scroll,
                text,
            });
            match (parent, part) {
                (Some(p), _) => self.elements[p].children.push(index),
                (None, Some(apart)) => self.parts.entry(apart).or_default().push(index),
                (None, None) => self.roots.push(index),
            }
            self.by_node.insert(id, index);
            parent = Some(index);
        }
        if let Some(p) = parent {
            self.owners.insert(id, p);
        }
        let (clip, scroller) = match scroll {
            Some((axis, state)) => {
                self.scrollers.insert(id, Scroller { rect, axis, state });
                (intersect(clip, rect), Some(id))
            }
            None => (clip, scroller),
        };
        for &child in tree.children(id) {
            self.walk(
                tree,
                wanted,
                child,
                (rect.x, rect.y),
                clip,
                parent,
                scroller,
                part,
            );
        }
    }

    /// The element of `node`.
    pub fn find(&self, node: NodeId) -> Option<usize> {
        self.by_node.get(&node).copied()
    }

    /// The element `node` is part of: its own, or the nearest above it.
    pub fn owner(&self, node: NodeId) -> Option<usize> {
        self.owners.get(&node).copied()
    }

    pub fn get(&self, i: usize) -> &Element {
        &self.elements[i]
    }

    /// The element of `node`, as last read.
    pub fn element(&self, node: NodeId) -> Option<&Element> {
        self.find(node).map(|i| &self.elements[i])
    }

    /// The scroll node `node` is, where the last layout put it.
    pub fn scroller(&self, node: NodeId) -> Option<Scroller> {
        self.scrollers.get(&node).copied()
    }

    /// The element of `part` (the window itself when none) shown at a point
    /// of the window (DIPs): the innermost of the topmost.
    pub fn at(&self, part: Option<NodeId>, x: f32, y: f32) -> Option<usize> {
        self.elements.iter().rposition(|e| {
            let v = e.visible();
            e.part == part && e.shows() && x >= v.x && x < v.x + v.w && y >= v.y && y < v.y + v.h
        })
    }

    /// The elements under no other of `part` (the window itself when none).
    pub fn roots_of(&self, part: Option<NodeId>) -> &[usize] {
        match part {
            None => &self.roots,
            Some(p) => self.parts.get(&p).map_or(&[], Vec::as_slice),
        }
    }

    /// Its elements' siblings: those under the same parent (or the roots of
    /// its part).
    pub fn siblings(&self, i: usize) -> &[usize] {
        match self.elements[i].parent {
            Some(p) => &self.elements[p].children,
            None => self.roots_of(self.elements[i].part),
        }
    }
}

/// A state of an element whose change UI Automation is told of, with its
/// old and new values.
#[derive(Clone, Debug, PartialEq)]
pub enum Property {
    Name(String, String),
    HelpText(String, String),
    Enabled(bool, bool),
    Toggle(Option<Checked>, Option<Checked>),
    Selected(bool, bool),
    Expanded(bool, bool),
    RangeValue(f64, f64),
    Value(String, String),
}

/// What changed between two snapshots of a window, in the order UI
/// Automation is told: the structure, the elements' states, what opened
/// and closed, then the focus. Indices are into the new snapshot, except
/// for what closed (gone from it): its node.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Elements came or went: the window's children are read again.
    Structure,
    Property(usize, Property),
    /// It became the chosen one of its container.
    Selected(usize),
    MenuOpened(usize),
    MenuClosed(NodeId),
    ToolTipOpened(usize),
    ToolTipClosed(NodeId),
    /// A message showed or changed (a live region); an alert also says so.
    Live(usize),
    Alert(usize),
    TextChanged(usize),
    TextSelection(usize),
    /// The focus is now on it.
    Focus(usize),
}

/// What changed from `old` to `new` (see [`Change`]); `focus` is the
/// element with the focus in each, if any.
pub fn changes(
    old: &Snapshot,
    new: &Snapshot,
    focus: (Option<usize>, Option<usize>),
) -> Vec<Change> {
    let mut out = Vec::new();
    let same_tree = old.tree == new.tree;
    let matched = |i: usize| -> Option<&Element> {
        if same_tree {
            old.element(new.elements[i].access.node)
        } else {
            None
        }
    };
    let gone: Vec<&Element> = old
        .elements
        .iter()
        .filter(|e| !same_tree || new.find(e.access.node).is_none())
        .collect();
    let came: Vec<usize> = (0..new.elements.len())
        .filter(|&i| matched(i).is_none())
        .collect();
    // Moved within the tree counts as the structure changing too.
    let moved = (0..new.elements.len()).any(|i| {
        matched(i).is_some_and(|o| {
            let parent = |s: &Snapshot, e: &Element| e.parent.map(|p| s.elements[p].access.node);
            parent(old, o) != parent(new, &new.elements[i])
                || o.access.role != new.elements[i].access.role
        })
    });
    if !gone.is_empty() || !came.is_empty() || moved {
        out.push(Change::Structure);
    }
    for (i, e) in new.elements.iter().enumerate() {
        let Some(o) = matched(i) else {
            continue;
        };
        if o.access.role != e.access.role {
            continue;
        }
        let (a, b) = (&o.access, &e.access);
        if a.name != b.name {
            out.push(Change::Property(
                i,
                Property::Name(a.name.clone(), b.name.clone()),
            ));
        }
        if a.description != b.description {
            out.push(Change::Property(
                i,
                Property::HelpText(a.description.clone(), b.description.clone()),
            ));
        }
        if a.enabled != b.enabled {
            out.push(Change::Property(i, Property::Enabled(a.enabled, b.enabled)));
        }
        if a.checked != b.checked {
            out.push(Change::Property(i, Property::Toggle(a.checked, b.checked)));
        }
        let selected = |x: &Access| x.selected == Some(true);
        if a.selected.is_some() && b.selected.is_some() && selected(a) != selected(b) {
            out.push(Change::Property(
                i,
                Property::Selected(selected(a), selected(b)),
            ));
            if selected(b) {
                out.push(Change::Selected(i));
            }
        }
        if let (Some(x), Some(y)) = (a.expanded, b.expanded) {
            if x != y {
                out.push(Change::Property(i, Property::Expanded(x, y)));
            }
        }
        if let (Some(x), Some(y)) = (a.range, b.range) {
            if x.value != y.value {
                out.push(Change::Property(i, Property::RangeValue(x.value, y.value)));
            }
        }
        let value = |x: &Element| match &x.text {
            Some((t, _)) => Some(t.clone()),
            None => x.access.value.clone(),
        };
        let (vo, vn) = (value(o), value(e));
        if let (Some(x), Some(y)) = (&vo, &vn) {
            if x != y {
                out.push(Change::Property(i, Property::Value(x.clone(), y.clone())));
            }
        }
        if let (Some((to, so)), Some((tn, sn))) = (o.text_state(), e.text_state()) {
            if to != tn {
                out.push(Change::TextChanged(i));
            }
            if so != sn || to != tn {
                out.push(Change::TextSelection(i));
            }
        }
        if live(b.role).is_some() && (a.name != b.name || a.description != b.description) {
            out.push(Change::Live(i));
        }
    }
    for &i in &came {
        let e = &new.elements[i];
        match e.access.role {
            Role::Menu => out.push(Change::MenuOpened(i)),
            Role::ToolTip => out.push(Change::ToolTipOpened(i)),
            Role::Alert => {
                out.push(Change::Live(i));
                out.push(Change::Alert(i));
            }
            Role::Status => out.push(Change::Live(i)),
            _ => {}
        }
    }
    for e in &gone {
        match e.access.role {
            Role::Menu => out.push(Change::MenuClosed(e.access.node)),
            Role::ToolTip => out.push(Change::ToolTipClosed(e.access.node)),
            _ => {}
        }
    }
    let (was, now) = focus;
    if let Some(n) = now {
        let same = was.is_some_and(|w| {
            same_tree && old.elements[w].access.node == new.elements[n].access.node
        });
        if !same {
            out.push(Change::Focus(n));
        }
    }
    out
}

/// The UTF-16 offset of the byte offset `byte` of `text` (a character's
/// start).
pub fn utf16_at(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    text[..b].encode_utf16().count()
}

/// The byte offset of the UTF-16 offset `unit` of `text` (inside a
/// surrogate pair: the next character's start).
pub fn byte_at(text: &str, unit: usize) -> usize {
    let mut n = 0;
    for (i, c) in text.char_indices() {
        if n >= unit {
            return i;
        }
        n += c.len_utf16();
    }
    text.len()
}

/// The snapshots an app hands a window, read on demand.
pub type Source = Rc<dyn Fn() -> Option<Snapshot>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Leaf, Props, Size, Stack};
    use crate::widgets::Range;

    fn stack(tree: &mut Tree) -> NodeId {
        tree.add(Kind::Stack(Stack::column()), Props::default())
    }

    fn leaf(tree: &mut Tree, h: f32) -> NodeId {
        tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(100.0, h))),
            Props::default(),
        )
    }

    /// A group holding two buttons (one inside a stack of its own), and a
    /// text after the group.
    fn page() -> (Tree, [NodeId; 5]) {
        let mut t = Tree::new();
        let root = stack(&mut t);
        let group = stack(&mut t);
        let a = leaf(&mut t, 20.0);
        let inner = stack(&mut t);
        let b = leaf(&mut t, 20.0);
        let text = leaf(&mut t, 10.0);
        t.append(root, group);
        t.append(group, a);
        t.append(group, inner);
        t.append(inner, b);
        t.append(root, text);
        t.set_root(root);
        t.layout(Size::new(300.0, 300.0), 1.0, Direction::Ltr);
        (t, [group, a, inner, b, text])
    }

    fn entries(n: [NodeId; 5]) -> Vec<Access> {
        let [group, a, _, b, text] = n;
        // Listed out of the tree's order, as an app may.
        vec![
            Access::new(text, Role::Text, "Note"),
            Access::new(b, Role::Button, "Second"),
            Access::new(group, Role::Group, "Group"),
            Access::new(a, Role::Button, "First"),
        ]
    }

    #[test]
    fn elements_follow_the_layout_tree() {
        let (t, n) = page();
        let s = Snapshot::new(&t, entries(n));
        let names: Vec<&str> = s.elements.iter().map(|e| e.access.name.as_str()).collect();
        assert_eq!(names, ["Group", "First", "Second", "Note"]);
        assert_eq!(s.roots, [0, 3]);
        assert_eq!(s.get(0).children, [1, 2]);
        assert_eq!(s.get(2).parent, Some(0));
        // The stack between the group and its second button belongs to the
        // group.
        assert_eq!(s.owner(n[2]), Some(0));
        assert_eq!(s.owner(n[3]), Some(2));
        // A column stretches what it holds across.
        assert_eq!(s.get(2).rect, Rect::new(0.0, 20.0, 300.0, 20.0));
        assert_eq!(s.at(None, 50.0, 25.0), Some(2));
        assert_eq!(s.at(None, 50.0, 45.0), Some(3));
        assert_eq!(s.at(None, 50.0, 65.0), None);
    }

    #[test]
    fn what_is_out_of_the_tree_is_left_out() {
        let (mut t, n) = page();
        t.detach(n[2]);
        t.layout(Size::new(300.0, 300.0), 1.0, Direction::Ltr);
        let s = Snapshot::new(&t, entries(n));
        let names: Vec<&str> = s.elements.iter().map(|e| e.access.name.as_str()).collect();
        assert_eq!(names, ["Group", "First", "Note"]);
    }

    #[test]
    fn changes_name_what_moved() {
        let (t, n) = page();
        let old = Snapshot::new(&t, entries(n));
        let mut e = entries(n);
        e[1].name = "Second, again".into();
        e[3].enabled = false;
        let new = Snapshot::new(&t, e);
        assert_eq!(
            changes(&old, &new, (Some(1), Some(2))),
            [
                Change::Property(1, Property::Enabled(true, false)),
                Change::Property(2, Property::Name("Second".into(), "Second, again".into())),
                Change::Focus(2),
            ]
        );
        // The same: nothing, even with the focus where it was.
        assert_eq!(changes(&new, &new, (Some(2), Some(2))), []);
    }

    #[test]
    fn states_and_what_opens_are_told() {
        let (t, n) = page();
        let [group, a, _, b, text] = n;
        let slider = |v: f64| Access {
            range: Some(Range {
                min: 0.0,
                max: 100.0,
                value: v,
                step: 1.0,
            }),
            ..Access::new(a, Role::Slider, "Volume")
        };
        let check = |c: Checked| Access {
            checked: Some(c),
            ..Access::new(b, Role::CheckBox, "Wi-Fi")
        };
        let old = Snapshot::new(&t, vec![slider(10.0), check(Checked::Off)]);
        let new = Snapshot::new(
            &t,
            vec![
                slider(20.0),
                check(Checked::On),
                Access::new(group, Role::Menu, "Menu"),
                Access::new(text, Role::Alert, "Disk full"),
            ],
        );
        let c = changes(&old, &new, (None, None));
        assert_eq!(
            c,
            [
                Change::Structure,
                Change::Property(1, Property::RangeValue(10.0, 20.0)),
                Change::Property(2, Property::Toggle(Some(Checked::Off), Some(Checked::On))),
                Change::MenuOpened(0),
                Change::Live(3),
                Change::Alert(3),
            ]
        );
        // And closing: the menu goes, told by its node.
        let closed = Snapshot::new(&t, vec![slider(20.0), check(Checked::On)]);
        assert_eq!(
            changes(&new, &closed, (None, None)),
            [Change::Structure, Change::MenuClosed(group)]
        );
    }

    #[test]
    fn offsets_go_between_bytes_and_utf16() {
        let t = "aé😀b";
        // Bytes: a 0, é 1, 😀 3, b 7; UTF-16: a 0, é 1, 😀 2, b 4.
        assert_eq!(utf16_at(t, 3), 2);
        assert_eq!(utf16_at(t, 7), 4);
        assert_eq!(utf16_at(t, 99), 5);
        assert_eq!(byte_at(t, 2), 3);
        assert_eq!(byte_at(t, 3), 7, "inside the pair: the next character");
        assert_eq!(byte_at(t, 5), 8);
    }

    #[test]
    fn roles_have_the_patterns_ui_automation_wants() {
        let (t, n) = page();
        let [_, a, _, b, _] = n;
        let one = |acc: Access| Snapshot::new(&t, vec![acc]).elements[0].patterns();
        assert_eq!(one(Access::new(a, Role::Button, "Go")), [Pattern::Invoke]);
        let disclosure = Access {
            expanded: Some(false),
            ..Access::new(a, Role::Button, "Advanced")
        };
        assert_eq!(one(disclosure), [Pattern::ExpandCollapse]);
        assert_eq!(
            one(Access::new(a, Role::Switch, "Wi-Fi")),
            [Pattern::Toggle]
        );
        assert_eq!(
            one(Access::new(b, Role::Tab, "One")),
            [Pattern::SelectionItem]
        );
        assert_eq!(
            one(Access::new(b, Role::TabList, "Tabs")),
            [Pattern::Selection]
        );
        assert_eq!(one(Access::new(b, Role::ProgressBar, "Busy")), []);
        assert_eq!(control(Role::Switch), Control::Button);
        assert_eq!(control(Role::RadioGroup), Control::List);
        assert_eq!(control(Role::Dialog), Control::Pane);
    }
}
