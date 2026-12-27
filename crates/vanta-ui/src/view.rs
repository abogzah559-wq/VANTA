//! A window's widgets, kept in step with it: the layout tree, the scene,
//! the layer over them (what floats: menus, dialogs, sheets), the
//! tooltips, the input and what assistive technology reads.
//!
//! The app gives a [`View`] a build function that makes the widgets into
//! a [`Builder`]; the view lays them out, shows them and wires them to the
//! window. It is laid out again when the window's size changes or a widget
//! asks ([`Context::on_tree`]), and built again when the window's scale,
//! the theme or the direction changes (what is drawn is drawn for one of
//! each); built again the same, its scroll areas keep their offsets. Input
//! goes to the tooltips, then to the live widgets in the order they were
//! made; what none takes goes to [`View::on_input`].
//!
//! A window of many pages makes each as a part ([`Builder::part`],
//! [`View::part`]): made on its own when it is wanted, made again on its
//! own when what it shows changed, the rest of the window as it was. A part
//! out of the tree is made but not drawn. Once it is in the tree, what the
//! window has room for is drawn at once, and the rest (further down, out of
//! sight until the user scrolls to it) a little at a time, after the user's
//! input: a long page shows as soon as a short one. All of it takes input
//! and is read from the start. Each part's scroll areas keep their offsets
//! by the part, whatever else the window holds.
//!
//! The tree's root holds the page (what the build puts in
//! [`Builder::page`]), over it [`Builder::top`] (a window's own title bar)
//! and over both the layer.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use crate::access::{Snapshot, Words};
use crate::input::{Event, Interactive, Map};
use crate::layout::{Align, Direction, Insets, Kind, NodeId, Props, Rect, Size, Tree};
use crate::scene::Scene;
use crate::tokens::{accent_soft, radius, Color, Theme};
use crate::ui::Ui;
use crate::widgets::layer::Layer;
use crate::widgets::tip::Tips;
use crate::widgets::{Access, Context, Role, Widget};
use crate::window::Window;

/// The scroll areas under `from`, in the tree's order (depth first).
fn scroll_nodes(tree: &Tree, from: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack = vec![from];
    while let Some(id) = stack.pop() {
        if matches!(tree.kind(id), Kind::Scroll(_)) {
            found.push(id);
        }
        stack.extend(tree.children(id).iter().rev());
    }
    found
}

/// Where the scroll areas `areas` are.
fn offsets(tree: &Tree, areas: &[NodeId]) -> Vec<(f32, f32)> {
    areas.iter().map(|&id| tree.scroll(id).offset).collect()
}

/// Rounds of widgets' changes run in one turn: a change, then what its
/// layout asked for (a virtual list's rows where it scrolled to).
const JOB_ROUNDS: usize = 4;

/// What is out of sight is drawn for this long at a time (half a frame at
/// 60 Hz), this long after each other.
const DRAW_FOR: Duration = Duration::from_millis(8);
const DRAW_EACH: Duration = Duration::from_millis(12);

/// Whether the window has room for some of `node` where it is now.
fn in_sight(tree: &Tree, node: NodeId) -> bool {
    let (r, window) = (tree.absolute(node), tree.viewport());
    r.x < window.w && r.x + r.w > 0.0 && r.y < window.h && r.y + r.h > 0.0
}

/// Whether `node` is `holder` or under it.
fn under(tree: &Tree, node: NodeId, holder: NodeId) -> bool {
    let mut at = Some(node);
    while let Some(n) = at {
        if n == holder {
            return true;
        }
        at = tree.parent(n);
    }
    false
}

/// Makes a view's widgets (see the module).
pub type Build = Rc<dyn Fn(&mut Builder) -> Result<()>>;

/// Takes the input no widget took.
type OnInput = Rc<dyn Fn(&View, &Event) -> Result<()>>;

/// Hears that the view was built again.
type OnBuilt = Rc<dyn Fn(&View)>;

/// A window's widgets (see the module). Cloning gives another handle to
/// the same view.
#[derive(Clone)]
pub struct View(Rc<Inner>);

struct Inner {
    ui: Rc<Ui>,
    window: Window,
    content: ContainerVisual,
    /// Over `content`: the tooltips, when they show in the window.
    over: ContainerVisual,
    theme: Cell<Theme>,
    direction: Cell<Direction>,
    /// The theme behind the widgets: its accent ([`View::set_themed`]).
    themed: Cell<Option<Color>>,
    build: Build,
    words: RefCell<Words>,
    shown: RefCell<Option<Shown>>,
    on_input: RefCell<Option<OnInput>>,
    on_built: RefCell<Option<OnBuilt>>,
    /// A build is under way, and it was asked for again meanwhile (a call
    /// in it that waits, a COM call's, runs what was posted to the
    /// thread).
    building: Cell<bool>,
    again: Cell<bool>,
    /// Where each part's scroll areas were when it last went.
    places: RefCell<Places>,
    /// What is still to be drawn has its turn ([`View::draw_rest`]).
    drawing: Cell<bool>,
}

/// Each part's scroll areas' offsets, in the order they were made.
type Places = HashMap<usize, Vec<(f32, f32)>>;

struct Shown {
    cx: Rc<Context>,
    tree: Tree,
    page: NodeId,
    top: NodeId,
    scene: Scene,
    layer: Layer,
    /// What is no part's.
    made: Made,
    parts: BTreeMap<usize, Part>,
    tips: Tips,
    scale: f32,
}

/// A widget of a view.
struct Item {
    widget: Rc<dyn Widget>,
    /// It takes input.
    live: bool,
    /// It is in the layer: shown after what is in the page.
    floating: bool,
    shown: Cell<bool>,
}

/// The control that had the focus in a view or a part of it, to find it
/// once that is made again.
struct Focused {
    role: Role,
    name: String,
    /// Which of those of its role and name.
    nth: usize,
    /// Which of those of its role, and how many they were.
    at: usize,
    of: usize,
}

/// What a build made, or a part of it.
#[derive(Default)]
struct Made {
    /// In the order they were made.
    items: Vec<Item>,
    /// What it keeps while it shows ([`Builder::keep`]).
    kept: Vec<Rc<dyn Any>>,
}

impl Made {
    /// Draws its widgets that are not drawn yet, those in the layer
    /// (`floating`) or the others, of nodes `due`: which they were.
    fn show(
        &self,
        tree: &Tree,
        scene: &mut Scene,
        floating: bool,
        due: impl Fn(NodeId) -> bool,
    ) -> Result<Vec<Rc<dyn Widget>>> {
        let mut drawn = Vec::new();
        for i in &self.items {
            if i.floating == floating && !i.shown.get() && due(i.widget.node()) {
                i.widget.show(tree, scene)?;
                i.shown.set(true);
                drawn.push(Rc::clone(&i.widget));
            }
        }
        Ok(drawn)
    }
}

/// A part of a view (see the module).
struct Part {
    cx: Rc<Context>,
    /// What it is under; the part is in sight while this is in the tree.
    root: NodeId,
    /// Every node it made.
    nodes: Vec<NodeId>,
    made: Made,
    /// It was laid out in the tree: its scroll areas are where the user
    /// left them.
    seen: Cell<bool>,
}

impl Part {
    /// Its scroll areas, in the order they were made.
    fn areas(&self, tree: &Tree) -> Vec<NodeId> {
        self.nodes
            .iter()
            .copied()
            .filter(|&n| tree.contains(n) && matches!(tree.kind(n), Kind::Scroll(_)))
            .collect()
    }

    /// Draws what is in sight and is not drawn yet, and what is in the
    /// layer (also while the part is out of the tree: a sheet over another
    /// page). Whether it drew any.
    fn show(&self, tree: &Tree, scene: &mut Scene, floating: bool) -> Result<bool> {
        if tree.attached(self.root) {
            self.seen.set(true);
        }
        let due = |n| tree.attached(n) && (floating || in_sight(tree, n));
        Ok(!self.made.show(tree, scene, floating, due)?.is_empty())
    }

    /// Whether it is in the tree and some of it is still to be drawn.
    fn unfinished(&self, tree: &Tree) -> bool {
        tree.attached(self.root)
            && (self.made.items.iter()).any(|i| !i.shown.get() && tree.attached(i.widget.node()))
    }
}

impl Shown {
    /// Lets part `key` go with all it made, noting in `places` where it was
    /// scrolled to.
    fn let_go(&mut self, key: usize, places: &mut Places) -> Result<()> {
        let Some(part) = self.parts.remove(&key) else {
            return Ok(());
        };
        if part.seen.get() {
            places.insert(key, offsets(&self.tree, &part.areas(&self.tree)));
        }
        part.cx.let_go();
        self.take_out(&part.nodes)
    }

    /// Takes `nodes` out of the tree for good, and all that knows them.
    fn take_out(&mut self, nodes: &[NodeId]) -> Result<()> {
        for &n in nodes {
            if self.tree.contains(n) {
                self.tree.remove(n);
            }
        }
        self.scene.forget(&self.tree)?;
        self.layer.forget(&self.tree);
        self.tips.forget(&self.tree)
    }

    /// Everything drawn, and what is still to be drawn of the parts in the
    /// tree; the parts' after the rest.
    fn all(&self) -> impl Iterator<Item = &Item> {
        self.made
            .items
            .iter()
            .chain(self.parts.values().flat_map(|p| {
                let here = self.tree.attached(p.root);
                p.made.items.iter().filter(move |i| here || i.shown.get())
            }))
    }

    fn unfinished(&self) -> bool {
        self.parts.values().any(|p| p.unfinished(&self.tree))
    }

    fn live(&self) -> Vec<Rc<dyn Widget>> {
        self.all()
            .filter(|i| i.live)
            .map(|i| Rc::clone(&i.widget))
            .collect()
    }
}

/// Where the build puts the widgets.
pub struct Builder<'a> {
    cx: &'a Rc<Context>,
    layer: &'a Layer,
    tree: &'a mut Tree,
    page: NodeId,
    top: NodeId,
    made: Made,
    tips: &'a Tips,
    /// The parts made, and where each was scrolled to; none in a part.
    parts: Option<(&'a mut BTreeMap<usize, Part>, &'a Places)>,
}

impl Builder<'_> {
    pub fn cx(&self) -> &Rc<Context> {
        self.cx
    }

    /// What floats over the page.
    pub fn layer(&self) -> &Layer {
        self.layer
    }

    pub fn tree(&mut self) -> &mut Tree {
        self.tree
    }

    /// The page: it fills the window.
    pub fn page(&self) -> NodeId {
        self.page
    }

    /// Over the page: a window's own title bar.
    pub fn top(&self) -> NodeId {
        self.top
    }

    /// From now on the page starts `inset` down: under the window's own
    /// title bar.
    pub fn page_under(&mut self, inset: f32) {
        let fill = || Props::aligned(Align::Stretch, Align::Stretch);
        let pad = self.tree.add(
            Kind::Padding(Insets {
                top: inset,
                ..Insets::all(0.0)
            }),
            fill(),
        );
        let page = self.tree.add(Kind::Overlay, fill());
        self.tree.append(pad, page);
        self.tree.append(self.page, pad);
        self.page = page;
    }

    /// Keeps `thing` for as long as what this build made shows: what a
    /// page's controls share, which code outside the page reaches only
    /// weakly (held elsewhere, it would keep the page's UI alive after its
    /// window is gone).
    pub fn keep(&mut self, thing: Rc<dyn Any>) {
        self.made.kept.push(thing);
    }

    fn add<W: Widget + 'static>(&mut self, w: W, live: bool, floating: bool) -> Rc<dyn Widget> {
        let widget: Rc<dyn Widget> = Rc::new(w);
        self.made.items.push(Item {
            widget: Rc::clone(&widget),
            live,
            floating,
            shown: Cell::new(false),
        });
        widget
    }

    /// Makes part `key` of the view (see the module) with `make`, which
    /// puts what it makes in the tree, or leaves it out until it is wanted,
    /// and says the node it is all under. Scrolled as the part of that key
    /// was when it last went.
    pub fn part(
        &mut self,
        key: usize,
        make: impl FnOnce(&mut Builder) -> Result<NodeId>,
    ) -> Result<()> {
        let Some((parts, places)) = &mut self.parts else {
            // A part of a part goes with it.
            return make(self).map(drop);
        };
        let cx = Context::part(self.cx);
        self.tree.note_added();
        let mut b = Builder {
            cx: &cx,
            layer: self.layer,
            tree: self.tree,
            page: self.page,
            top: self.top,
            made: Made::default(),
            tips: self.tips,
            parts: None,
        };
        let root = make(&mut b);
        let made = b.made;
        let nodes = self.tree.take_added();
        let root = match root {
            Ok(root) => root,
            Err(e) => {
                // Half made: none of it stays.
                cx.let_go();
                for n in nodes {
                    if self.tree.contains(n) {
                        self.tree.remove(n);
                    }
                }
                self.layer.forget(self.tree);
                self.tips.forget(self.tree)?;
                return Err(e);
            }
        };
        let part = Part {
            cx,
            root,
            nodes,
            made,
            seen: Cell::new(false),
        };
        if let Some(was) = places.get(&key) {
            // Made of the same areas, each stays where it was; of others,
            // the first (the page's own) does.
            let areas = part.areas(self.tree);
            let same = if areas.len() == was.len() {
                was.len()
            } else {
                1
            };
            for (&id, &offset) in areas.iter().zip(was).take(same) {
                self.tree.scroll_to(id, offset);
            }
        }
        parts.insert(key, part);
        Ok(())
    }

    /// Shows `w`, which takes no input. Its node goes where the build puts
    /// it.
    pub fn still<W: Widget + 'static>(&mut self, w: W) -> Rc<dyn Widget> {
        self.add(w, false, false)
    }

    /// Shows `w`, taking input.
    pub fn live<W: Widget + 'static>(&mut self, w: W) -> Rc<dyn Widget> {
        self.add(w, true, false)
    }

    /// Shows `w`, whose node is in the layer already (a menu, a dialog),
    /// taking input.
    pub fn floating<W: Widget + 'static>(&mut self, w: W) -> Rc<dyn Widget> {
        self.add(w, true, true)
    }

    /// The tooltip of `node`.
    pub fn tip(&mut self, node: NodeId, text: &str) {
        self.tips.add(node, text);
    }

    /// The window's tooltips (a title bar names its buttons with them).
    pub fn tips(&self) -> &Tips {
        self.tips
    }
}

impl Inner {
    /// An error that has nobody to return to is told to the app.
    fn tell(&self, done: Result<()>) {
        if let Err(e) = done {
            self.ui.report(&e);
        }
    }
}

impl View {
    /// The widgets `build` makes, in `window`.
    pub fn new(
        ui: &Rc<Ui>,
        window: &Window,
        theme: Theme,
        direction: Direction,
        words: Words,
        build: Build,
    ) -> Result<Self> {
        Self::over(ui, window, theme, direction, words, build, None)
    }

    /// As [`View::new`], over a theme whose accent is `themed` (see
    /// [`View::set_themed`]).
    pub fn over(
        ui: &Rc<Ui>,
        window: &Window,
        theme: Theme,
        direction: Direction,
        words: Words,
        build: Build,
        themed: Option<Color>,
    ) -> Result<Self> {
        let content = ui.compositor().CreateContainerVisual()?;
        window.root().Children()?.InsertAtTop(&content)?;
        let over = ui.compositor().CreateContainerVisual()?;
        window.root().Children()?.InsertAtTop(&over)?;
        let view = Self(Rc::new(Inner {
            ui: Rc::clone(ui),
            window: window.clone(),
            content,
            over,
            theme: Cell::new(theme),
            direction: Cell::new(direction),
            themed: Cell::new(themed),
            build,
            words: RefCell::new(words),
            shown: RefCell::new(None),
            on_input: RefCell::new(None),
            on_built: RefCell::new(None),
            building: Cell::new(false),
            again: Cell::new(false),
            places: RefCell::default(),
            drawing: Cell::new(false),
        }));
        view.build()?;
        let me = Rc::downgrade(&view.0);
        window.set_layout(move |_| {
            if let Some(inner) = me.upgrade() {
                inner.tell(View(Rc::clone(&inner)).relayout());
            }
        });
        let me = Rc::downgrade(&view.0);
        window.on_input(move |_, event| {
            if let Some(inner) = me.upgrade() {
                inner.tell(View(Rc::clone(&inner)).input(event));
            }
        });
        let me = Rc::downgrade(&view.0);
        window.set_access(move || View(me.upgrade()?).snapshot());
        Ok(view)
    }

    /// The visual its widgets are shown in (under what floats), for an
    /// app that moves or fades them as one.
    pub fn content(&self) -> &ContainerVisual {
        &self.0.content
    }

    pub fn ui(&self) -> &Rc<Ui> {
        &self.0.ui
    }

    pub fn window(&self) -> &Window {
        &self.0.window
    }

    /// The widgets' context now (a new one each build).
    pub fn cx(&self) -> Option<Rc<Context>> {
        self.0.shown.borrow().as_ref().map(|s| Rc::clone(&s.cx))
    }

    pub fn theme(&self) -> Theme {
        self.0.theme.get()
    }

    pub fn direction(&self) -> Direction {
        self.0.direction.get()
    }

    /// A theme lies behind the widgets from now on, its accent `themed`
    /// (none: no theme), `04` S6: built again when it changes.
    pub fn set_themed(&self, themed: Option<Color>) -> Result<()> {
        if self.0.themed.replace(themed) != themed {
            self.build()?;
        }
        Ok(())
    }

    /// `f` is called with what no widget took.
    pub fn on_input(&self, f: impl Fn(&View, &Event) -> Result<()> + 'static) {
        *self.0.on_input.borrow_mut() = Some(Rc::new(f));
    }

    /// `f` is called after each build (the widgets are new).
    pub fn on_built(&self, f: impl Fn(&View) + 'static) {
        *self.0.on_built.borrow_mut() = Some(Rc::new(f));
    }

    /// Built again in `theme` and `direction`, with `words`.
    pub fn restyle(&self, theme: Theme, direction: Direction, words: Words) -> Result<()> {
        self.0.theme.set(theme);
        self.0.direction.set(direction);
        *self.0.words.borrow_mut() = words;
        self.0.window.set_theme(theme)?;
        self.build()
    }

    /// Runs `f` with the tree, as laid out now.
    pub fn with_tree<T>(&self, f: impl FnOnce(&Tree) -> T) -> Option<T> {
        let shown = self.0.shown.try_borrow().ok()?;
        shown.as_ref().map(|s| f(&s.tree))
    }

    /// Runs `f` with the tree to change it, then lays it out again.
    pub fn change_tree(&self, f: impl FnOnce(&mut Tree)) -> Result<()> {
        {
            let mut shown = self.0.shown.borrow_mut();
            let Some(shown) = shown.as_mut() else {
                return Ok(());
            };
            f(&mut shown.tree);
        }
        self.relayout()
    }

    /// The live widgets, in the order they were made.
    pub fn live(&self) -> Vec<Rc<dyn Widget>> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map_or_else(Vec::new, Shown::live)
    }

    /// Makes part `key` ([`Builder::part`]), or makes it again: the one
    /// before goes first, with what it asked of the view and did not get
    /// yet. False when it could not be made now, as the view is being
    /// built: ask again later.
    pub fn part(
        &self,
        key: usize,
        make: impl FnOnce(&mut Builder) -> Result<NodeId>,
    ) -> Result<bool> {
        let had = self.focus_in(Some(key));
        let made = self.with_parts(|shown, places| {
            shown.let_go(key, places)?;
            let mut b = Builder {
                cx: &shown.cx,
                layer: &shown.layer,
                tree: &mut shown.tree,
                page: shown.page,
                top: shown.top,
                made: Made::default(),
                tips: &shown.tips,
                parts: Some((&mut shown.parts, places)),
            };
            b.part(key, make)
        })?;
        if let Some(had) = had {
            self.focus_again(Some(key), &had);
        }
        Ok(made)
    }

    /// What part `key` (none: all of the view) tells assistive technology,
    /// in order.
    fn told(&self, key: Option<usize>) -> Vec<Access> {
        let mut told = Vec::new();
        let Ok(shown) = self.0.shown.try_borrow() else {
            return told;
        };
        let Some(shown) = shown.as_ref() else {
            return told;
        };
        match key {
            Some(key) => {
                let part = shown.parts.get(&key);
                for i in part.iter().flat_map(|p| &p.made.items) {
                    i.widget.access(&mut told);
                }
            }
            None => shown.all().for_each(|i| i.widget.access(&mut told)),
        }
        told
    }

    /// The control in part `key` (none: in the view) that has the focus.
    fn focus_in(&self, key: Option<usize>) -> Option<Focused> {
        let node = self.0.window.focused()?;
        let told = self.told(key);
        let own = told.iter().find(|a| a.node == node)?;
        let alike: Vec<&Access> = told.iter().filter(|a| a.role == own.role).collect();
        let at = alike.iter().position(|a| a.node == node)?;
        Some(Focused {
            role: own.role,
            name: own.name.clone(),
            nth: alike[..at].iter().filter(|a| a.name == own.name).count(),
            at,
            of: alike.len(),
        })
    }

    /// Gives the focus to the control `had` was, in part `key` (none: in
    /// the view) made again: the one of its role and name, or, named
    /// otherwise now ("Turn on"), the one in its place.
    fn focus_again(&self, key: Option<usize>, had: &Focused) {
        let told = self.told(key);
        let alike: Vec<&Access> = told.iter().filter(|a| a.role == had.role).collect();
        let named = alike.iter().filter(|a| a.name == had.name).nth(had.nth);
        let there = named.or_else(|| (alike.len() == had.of).then(|| alike.get(had.at)).flatten());
        if let Some(a) = there {
            // Its ring shows if it did; nothing scrolls.
            self.0.window.focus(Some(a.node), None);
        }
    }

    /// Lets part `key` go until it is made again; its place is kept. False
    /// when it could not go now (see [`View::part`]).
    pub fn drop_part(&self, key: usize) -> Result<bool> {
        self.with_parts(|shown, places| shown.let_go(key, places))
    }

    /// Whether some of the parts in the tree, out of sight, is still to be
    /// drawn (tests: it is, a little at a time).
    pub fn unfinished(&self) -> bool {
        match self.0.shown.try_borrow() {
            Ok(shown) => shown.as_ref().is_some_and(Shown::unfinished),
            // Being changed: perhaps.
            Err(_) => true,
        }
    }

    /// Draws what is `due` of the parts in the tree and is not drawn yet.
    fn draw(&self, due: impl Fn(&Tree, NodeId) -> bool) -> Result<()> {
        let Ok(mut shown) = self.0.shown.try_borrow_mut() else {
            return Ok(());
        };
        let Some(shown) = shown.as_mut() else {
            return Ok(());
        };
        let Shown {
            tree, scene, parts, ..
        } = shown;
        let mut drawn = Vec::new();
        for part in parts.values() {
            for floating in [false, true] {
                drawn.extend(part.made.show(tree, scene, floating, |n| {
                    tree.attached(part.root) && tree.attached(n) && due(tree, n)
                })?);
            }
        }
        if drawn.is_empty() {
            return Ok(());
        }
        scene.settle(tree)?;
        scene.apply(tree)?;
        for w in drawn {
            w.place(tree)?;
        }
        Ok(())
    }

    /// Has the rest of the parts in the tree drawn, a little at a time.
    fn draw_rest(&self) -> Result<()> {
        let inner = &self.0;
        if !self.unfinished() || inner.drawing.replace(true) {
            return Ok(());
        }
        let me = Rc::downgrade(inner);
        let next = inner.ui.after(DRAW_EACH, move || {
            let Some(inner) = me.upgrade() else {
                return;
            };
            inner.drawing.set(false);
            let until = Instant::now() + DRAW_FOR;
            // One at least, however much the user does.
            let first = Cell::new(true);
            let ui = Rc::clone(&inner.ui);
            let me = View(inner);
            let done = me
                .draw(|_, _| first.replace(false) || (Instant::now() < until && !ui.input_waits()));
            if let Err(e) = done.and_then(|()| me.draw_rest()) {
                ui.report(&e);
            }
        });
        if next.is_err() {
            inner.drawing.set(false);
        }
        next
    }

    /// Runs `f` on what shows, which is out of reach meanwhile as in a
    /// build, then lays the view out again.
    fn with_parts(&self, f: impl FnOnce(&mut Shown, &mut Places) -> Result<()>) -> Result<bool> {
        let inner = &self.0;
        if inner.building.get() {
            return Ok(false);
        }
        let Some(mut shown) = inner.shown.borrow_mut().take() else {
            return Ok(false);
        };
        inner.building.set(true);
        inner.again.set(false);
        let done = f(&mut shown, &mut inner.places.borrow_mut());
        let cx = Rc::clone(&shown.cx);
        *inner.shown.borrow_mut() = Some(shown);
        inner.building.set(false);
        if inner.again.get() {
            self.build()?;
        } else {
            self.relayout()?;
        }
        if cx.waiting() {
            // Asked for meanwhile, perhaps with nothing to hear it.
            let me = Rc::downgrade(inner);
            inner.ui.after(Duration::ZERO, move || {
                if let Some(inner) = me.upgrade() {
                    inner.tell(View(Rc::clone(&inner)).run_jobs());
                }
            })?;
        }
        done.map(|()| true)
    }

    /// The tooltips of its elements; they also show a card the app places
    /// ([`Tips::show_card`]).
    pub fn tips(&self) -> Option<Tips> {
        self.0.shown.borrow().as_ref().map(|s| s.tips.clone())
    }

    /// The layer over the page.
    pub fn layer(&self) -> Option<Layer> {
        self.0.shown.borrow().as_ref().map(|s| s.layer.clone())
    }

    /// Marks `node`, where the user was taken ([`crate::micro::flash`]): an
    /// `accent.soft` plate over it comes and goes.
    pub fn flash(&self, node: NodeId) -> Result<()> {
        let shown = self.0.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        // Its part may have been made again since it was asked for.
        if !s.tree.contains(node) {
            return Ok(());
        }
        let Some((holder, visual)) = s.scene.visual_of(&s.tree, node) else {
            return Ok(());
        };
        let (r, h) = (s.tree.absolute(node), s.tree.absolute(holder));
        let frame = Rect::new(r.x - h.x, r.y - h.y, r.w, r.h);
        let colour = accent_soft(s.cx.accent, s.cx.theme);
        crate::micro::flash(&self.0.ui, &visual, frame, radius::SM, colour)
    }

    /// Builds it; asked for again while it builds, built once more after
    /// (a build inside a build would find the one under way half made).
    fn build(&self) -> Result<()> {
        let inner = &self.0;
        if inner.building.get() {
            inner.again.set(true);
            return Ok(());
        }
        inner.building.set(true);
        // Its nodes are others after: what had the focus is known by what
        // it is.
        let had = self.focus_in(None);
        let done = loop {
            inner.again.set(false);
            let done = self.build_once();
            if done.is_err() || !inner.again.get() {
                break done;
            }
        };
        inner.building.set(false);
        if let (Ok(()), Some(had)) = (&done, had) {
            self.focus_again(None, &had);
        }
        done
    }

    fn build_once(&self) -> Result<()> {
        let inner = &self.0;
        // Where each scroll area was, each part's by the part, the others
        // (the page's and those over it) in the tree's order: built again
        // the same, it stays there.
        let own = |tree: &Tree, from: NodeId, parts: &BTreeMap<usize, Part>| {
            let theirs: HashSet<NodeId> = parts.values().flat_map(|p| p.nodes.clone()).collect();
            let mut areas = scroll_nodes(tree, from);
            areas.retain(|id| !theirs.contains(id));
            areas
        };
        let scrolled: Vec<Vec<(f32, f32)>> =
            inner.shown.borrow().as_ref().map_or_else(Vec::new, |s| {
                let mut places = inner.places.borrow_mut();
                for (&key, part) in s.parts.iter().filter(|(_, p)| p.seen.get()) {
                    places.insert(key, offsets(&s.tree, &part.areas(&s.tree)));
                }
                [s.page, s.layer.node()]
                    .map(|from| offsets(&s.tree, &own(&s.tree, from, &s.parts)))
                    .into()
            });
        // The widgets before go with their visuals and animations.
        let again = inner.shown.borrow_mut().take().is_some();
        inner.content.Children()?.RemoveAll()?;
        inner.over.Children()?.RemoveAll()?;
        let scale = inner.window.scale();
        let direction = inner.direction.get();
        let cx = Context::over(
            &inner.ui,
            inner.theme.get(),
            direction,
            scale,
            inner.themed.get(),
        )?;
        let me = Rc::downgrade(&self.0);
        cx.on_remap(move || {
            if let Some(inner) = me.upgrade() {
                inner.tell(View(Rc::clone(&inner)).map());
            }
        });
        let me = Rc::downgrade(&self.0);
        cx.on_tree(move || {
            if let Some(inner) = me.upgrade() {
                inner.tell(View(Rc::clone(&inner)).run_jobs());
            }
        });
        let mut tree = Tree::new();
        let layer = Layer::new(&cx, &mut tree)?;
        let tips = Tips::new(&cx, &inner.over)?;
        let page = tree.add(Kind::Overlay, Props::default());
        let top = tree.add(Kind::Overlay, Props::default());
        let mut parts = BTreeMap::new();
        let places = inner.places.borrow().clone();
        let mut b = Builder {
            cx: &cx,
            layer: &layer,
            tree: &mut tree,
            page,
            top,
            made: Made::default(),
            tips: &tips,
            parts: Some((&mut parts, &places)),
        };
        (inner.build)(&mut b)?;
        let made = b.made;
        let root = tree.add(Kind::Overlay, Props::default());
        tree.append(root, page);
        tree.append(root, top);
        tree.append(root, layer.node());
        tree.set_root(root);
        let (w, h) = inner.window.size();
        tree.layout(Size::new(w, h), scale, direction);
        for (from, was) in [page, layer.node()].into_iter().zip(&scrolled) {
            let areas = own(&tree, from, &parts);
            if areas.len() == was.len() {
                for (&id, &offset) in areas.iter().zip(was) {
                    tree.scroll_to(id, offset);
                }
            }
        }
        if scrolled.iter().any(|was| !was.is_empty()) {
            tree.layout(Size::new(w, h), scale, direction);
        }
        tree.take_changed();
        let mut scene = Scene::new(inner.content.clone());
        made.show(&tree, &mut scene, false, |_| true)?;
        // The parts' go under what follows them in the tree.
        scene.built();
        for part in parts.values() {
            part.show(&tree, &mut scene, false)?;
        }
        // Before the widgets that float in it; over the page.
        layer.show(&tree, &mut scene)?;
        made.show(&tree, &mut scene, true, |_| true)?;
        for part in parts.values() {
            part.show(&tree, &mut scene, true)?;
        }
        // A widget made before the one that holds it (a row's control)
        // goes into its holder now, not at the next layout that moves
        // something: nothing may move.
        scene.settle(&tree)?;
        tips.place(&tree);
        *inner.shown.borrow_mut() = Some(Shown {
            cx,
            tree,
            page,
            top,
            scene,
            layer,
            made,
            parts,
            tips,
            scale,
        });
        self.map()?;
        self.draw_rest()?;
        // What the window last said of its frame, to the widgets made
        // again: a title bar shows the window maximized, or not active.
        if again {
            let frame = Event::Frame {
                maximized: inner.window.maximized(),
                active: inner.window.active(),
            };
            for w in self.live() {
                w.input(&inner.window, &frame)?;
            }
        }
        let built = inner.on_built.borrow().clone();
        if let Some(f) = built {
            f(self);
        }
        Ok(())
    }

    /// Lays the widgets out again where the window is now (built again
    /// when its scale changed).
    pub fn relayout(&self) -> Result<()> {
        let inner = &self.0;
        let scale = inner.window.scale();
        if inner
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|s| s.scale != scale)
        {
            return self.build();
        }
        {
            let mut shown = inner.shown.borrow_mut();
            let Some(shown) = shown.as_mut() else {
                return Ok(());
            };
            let (w, h) = inner.window.size();
            {
                let Shown {
                    tree, scene, parts, ..
                } = &mut *shown;
                tree.layout(Size::new(w, h), scale, inner.direction.get());
                // What came into sight is drawn now, where it is.
                let mut any = false;
                for part in parts.values() {
                    any |= part.show(tree, scene, false)?;
                    any |= part.show(tree, scene, true)?;
                }
                if any {
                    scene.settle(tree)?;
                }
                scene.apply(tree)?;
            }
            for i in shown.all().filter(|i| i.shown.get()) {
                i.widget.place(&shown.tree)?;
            }
            shown.tips.place(&shown.tree);
        }
        self.map()?;
        self.draw_rest()
    }

    /// Tells the window what takes input, and how; with something open
    /// over the page, only it does.
    fn map(&self) -> Result<()> {
        let map = {
            let Ok(shown) = self.0.shown.try_borrow() else {
                return Ok(());
            };
            let Some(shown) = shown.as_ref() else {
                return Ok(());
            };
            let mut interactive: HashMap<NodeId, Interactive> = HashMap::new();
            for i in shown.all().filter(|i| i.live) {
                i.widget.interactive(&mut interactive);
            }
            let takes = shown.layer.takes(&shown.tree);
            interactive.retain(|&n, _| takes(n));
            let mut map = Map::new(&shown.tree, &interactive);
            // A closed popup's list lies over the page, unseen.
            map.wheel_only(takes);
            map
        };
        self.0.window.set_targets(map);
        Ok(())
    }

    /// Widgets asked to change the tree: it is changed and laid out again,
    /// then what waited for that runs.
    /// One that fails is told; the others still run, and what they changed
    /// is laid out.
    fn run_jobs(&self) -> Result<()> {
        let Some(cx) = self.cx() else {
            return Ok(());
        };
        if !cx.waiting() {
            return Ok(());
        }
        for _ in 0..JOB_ROUNDS {
            let jobs = cx.take_jobs();
            if jobs.is_empty() {
                break;
            }
            {
                let mut shown = self.0.shown.borrow_mut();
                let Some(shown) = shown.as_mut() else {
                    return Ok(());
                };
                let Shown { tree, scene, .. } = shown;
                for job in jobs {
                    self.0.tell(job.run(tree, scene));
                }
            }
            self.relayout()?;
        }
        cx.laid_out();
        Ok(())
    }

    fn input(&self, event: &Event) -> Result<()> {
        let (tips, live) = {
            let shown = self.0.shown.borrow();
            let Some(shown) = shown.as_ref() else {
                return Ok(());
            };
            (shown.tips.clone(), shown.live())
        };
        tips.input(&self.0.window, event)?;
        if let Event::Focus(node, true) = *event {
            // The focus goes nowhere that is not drawn.
            self.draw(|tree, n| under(tree, n, node) || under(tree, node, n))?;
        }
        // A key goes to the focused control before what holds it.
        let key = matches!(event, Event::Key(..) | Event::Char(..));
        let first = live.iter().filter(|w| !(key && w.keys_last()));
        let then = live.iter().filter(|w| key && w.keys_last());
        for w in first.chain(then) {
            if w.input(&self.0.window, event)? {
                return Ok(());
            }
        }
        let f = self.0.on_input.borrow().clone();
        match f {
            Some(f) => f(self, event),
            None => Ok(()),
        }
    }

    /// What the window shows, to assistive technology; none while it is
    /// being built.
    pub fn snapshot(&self) -> Option<Snapshot> {
        let shown = self.0.shown.try_borrow().ok()?;
        let shown = shown.as_ref()?;
        let mut entries: Vec<Access> = Vec::new();
        for live in [true, false] {
            for i in shown.all().filter(|i| i.live == live) {
                i.widget.access(&mut entries);
            }
        }
        // What is out of the tree or in a closed popup is not shown.
        entries.retain(|a| shown.tree.attached(a.node) && shown.layer.shows(&shown.tree, a.node));
        Some(Snapshot::new(&shown.tree, entries).with_words(self.0.words.borrow().clone()))
    }
}
