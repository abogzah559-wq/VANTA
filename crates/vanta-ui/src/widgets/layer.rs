//! Floating surfaces (`02` §4, §7): menus, popovers, a select's list,
//! dialogs and sheets open above the page. A menu (a submenu, a select's
//! list: [`Style::apart`]) is in a window of its own ([`crate::popup`]),
//! placed as Windows places its menus: inside the work area of its
//! element's monitor, over its element when there is no room under it;
//! the others stay in the window, as WinUI's flyouts and dialogs.
//!
//! The app's root is an overlay of the page and the [`Layer`]. A [`Popup`]
//! is in the layer from the start, hidden; it opens at a [`Place`] and
//! closes again:
//! - light (a menu, a popover, a select's list): a press outside it,
//!   Escape or a choice in it closes it; the press outside goes no further,
//!   as with Windows' menus;
//!   one in a window of its own also closes when its window goes inactive
//!   (a press on another app or the desktop);
//! - modal (a dialog): Escape or its own buttons close it;
//! - free (a bar of buttons beside what is being drawn): only its owner
//!   closes it. It takes nothing from what is around it: neither the
//!   input nor the focus.
//!
//! Over a scrim (a dialog, a sheet), the window's content is blurred 8 DIP
//! under `#000` at 50 % (`02` §4: modal elevation).
//!
//! It comes in from the way it travels (opacity and 8 DIP, `m.pop`) and
//! leaves in 60 % of that. While one is open only it takes input
//! ([`Layer::filter`]) and it holds the focus; closed, it gives the focus
//! back to what had it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::Vector2;

use super::{v2, Context, Handler};
use crate::effects;
use crate::glass::{Backdrop, Material, Plate as GlassPlate};
use crate::input::{Event, Interactive, Key};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Tree};
use crate::motion::Animated;
use crate::popup::{self, Anchor, Band, Pass, PopupWindow};
use crate::scene::Scene;
use crate::tokens::{space, Color};
use crate::ui::tell;
use crate::window::Window;

/// How far a floating surface stays from the window's edges, and from the
/// element it opens by.
pub const MARGIN: f32 = space::SCALE[2];
pub const GAP: f32 = space::SCALE[1];
/// The modal scrim: `#000` at 50 % over the content blurred this much.
pub(super) const SCRIM: Color = Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.5,
};
const SCRIM_BLUR: f32 = 8.0;

/// The window's floating layer (see the module). Cloning gives another
/// handle to the same one.
#[derive(Clone)]
pub struct Layer(Rc<LayerInner>);

struct LayerInner {
    node: NodeId,
    /// Over the page: every popup's visual goes in it.
    visual: ContainerVisual,
    /// Every popup's surface node.
    surfaces: RefCell<HashSet<NodeId>>,
    /// The open ones, the top last.
    open: RefCell<Vec<NodeId>>,
    /// The free ones that are open.
    free: RefCell<HashSet<NodeId>>,
    /// A submenu's surface, and the one it opened from.
    parents: RefCell<HashMap<NodeId, NodeId>>,
    /// Nodes outside a popup that take input while it is open (a combo
    /// box's field), by its surface.
    kept: RefCell<HashMap<NodeId, Vec<NodeId>>>,
}

impl Layer {
    /// The layer's node: put it in the app's root overlay after the page,
    /// and show it ([`Layer::show`]) after the page's root, before the
    /// widgets.
    pub fn new(cx: &Context, tree: &mut Tree) -> Result<Self> {
        let node = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        Ok(Self(Rc::new(LayerInner {
            node,
            visual: cx.ui.compositor().CreateContainerVisual()?,
            surfaces: RefCell::default(),
            open: RefCell::default(),
            free: RefCell::default(),
            parents: RefCell::default(),
            kept: RefCell::default(),
        })))
    }

    pub fn node(&self) -> NodeId {
        self.0.node
    }

    /// Puts its visual in `scene`, over what was shown before it.
    pub fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        scene.show(tree, self.0.node, &self.0.visual)
    }

    /// Its visual: what is in it shows over the page.
    pub(super) fn visual(&self) -> &ContainerVisual {
        &self.0.visual
    }

    /// Puts its visual over everything shown so far in its parent: call
    /// once the page is shown.
    pub fn raise(&self) -> Result<()> {
        let parent = self.0.visual.Parent()?;
        let children = parent.Children()?;
        children.Remove(&self.0.visual)?;
        children.InsertAtTop(&self.0.visual)
    }

    /// Forgets the popups whose nodes `tree` no longer has: the part of the
    /// view they were made with went, open or not.
    pub fn forget(&self, tree: &Tree) {
        let me = &self.0;
        me.surfaces.borrow_mut().retain(|&s| tree.contains(s));
        me.open.borrow_mut().retain(|&s| tree.contains(s));
        me.free.borrow_mut().retain(|&s| tree.contains(s));
        me.parents
            .borrow_mut()
            .retain(|&s, &mut p| tree.contains(s) && tree.contains(p));
        me.kept.borrow_mut().retain(|&s, _| tree.contains(s));
    }

    /// Whether a popup is open.
    pub fn any_open(&self) -> bool {
        !self.0.open.borrow().is_empty()
    }

    /// The popup on top (its surface node).
    fn top(&self) -> Option<NodeId> {
        self.0.open.borrow().last().copied()
    }

    /// The popup `node` is in (its surface), if any.
    fn surface_of(&self, tree: &Tree, node: NodeId) -> Option<NodeId> {
        let surfaces = self.0.surfaces.borrow();
        let mut at = Some(node);
        while let Some(n) = at {
            if surfaces.contains(&n) {
                return Some(n);
            }
            at = tree.contains(n).then(|| tree.parent(n)).flatten();
        }
        None
    }

    /// What may take input now: with a popup open, what the top one holds,
    /// what the ones it opened from hold (a submenu's menus), and what they
    /// keep; with none, what is not in a popup and what the free ones hold.
    pub fn takes<'a>(&'a self, tree: &'a Tree) -> impl Fn(NodeId) -> bool + 'a {
        let mut chain = HashSet::new();
        let mut kept = HashSet::new();
        let mut at = self.top();
        while let Some(s) = at {
            chain.insert(s);
            kept.extend(self.0.kept.borrow().get(&s).into_iter().flatten().copied());
            at = self.0.parents.borrow().get(&s).copied();
        }
        move |n| {
            if kept.contains(&n) {
                return true;
            }
            match self.surface_of(tree, n) {
                None => chain.is_empty(),
                Some(s) => {
                    chain.contains(&s) || (chain.is_empty() && self.0.free.borrow().contains(&s))
                }
            }
        }
    }

    /// Whether `node` is shown now: not in a closed popup.
    pub fn shows(&self, tree: &Tree, node: NodeId) -> bool {
        match self.surface_of(tree, node) {
            None => true,
            Some(s) => self.0.open.borrow().contains(&s) || self.0.free.borrow().contains(&s),
        }
    }
}

/// How a popup is dismissed (see the module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modality {
    Light,
    Modal,
    Free,
}

/// Where a popup opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Under an element (over it when there is no room under it), their
    /// start edges lined up: a menu button's menu, a select's list.
    Below(Rect),
    /// At an element's end edge (its start edge when there is no room), its
    /// top `GAP` above the element's: a submenu.
    Beside(Rect),
    /// Its top start corner at a point (moved in when there is no room): a
    /// context menu.
    At((f32, f32)),
    /// Under an element in its middle (over it when there is no room under
    /// it): a taskbar button's menu, as Windows 11 puts its jump lists.
    Centred(Rect),
    /// In the middle of the window: a dialog.
    Centre,
    /// Along the window's end edge, as tall as the window less the margin:
    /// a sheet.
    End,
}

/// How a popup looks and is dismissed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Between its edges and what it holds.
    pub pad: Insets,
    pub modality: Modality,
    /// Over the scrim (see the module).
    pub scrim: bool,
    pub material: Material,
    pub radius: f32,
    /// In a window of its own beside its window, where it may reach past
    /// the window's edges (a menu; see [`crate::popup`]).
    pub apart: bool,
}

/// A surface of the layer (see the module). Cloning gives another handle
/// to the same one.
#[derive(Clone)]
pub struct Popup(Rc<PopupInner>);

struct PopupInner {
    cx: Rc<Context>,
    layer: Weak<LayerInner>,
    modality: Modality,
    surface: NodeId,
    scrim: NodeId,
    place: NodeId,
    frame: NodeId,
    root: ContainerVisual,
    holder: ContainerVisual,
    plate: GlassPlate,
    moves: Animated,
    scrim_fades: Option<Animated>,
    scrim_sprite: Option<SpriteVisual>,
    open: Cell<bool>,
    /// The side it came in from, as [`Animated::enter`] takes it.
    from: Cell<Vector2>,
    /// What had the focus before it opened.
    before: Cell<Option<NodeId>>,
    window: RefCell<Option<Window>>,
    /// Its least width (a select's list: the select's).
    min_width: Cell<f32>,
    /// Tells a leaving that still holds from one that was overtaken.
    generation: Cell<u64>,
    /// Its next opening stands there at once ([`Popup::open_still`]).
    still: Cell<bool>,
    /// It opened from another (a submenu): it has no scrim.
    nested: Cell<bool>,
    /// A free one whose plate does not take the pointer.
    through: Cell<bool>,
    /// In a window of its own (see [`Style::apart`]): what it shows goes
    /// in this, in the window's DIPs, and this in that window.
    apart: Option<ContainerVisual>,
    float: RefCell<Option<PopupWindow>>,
    on_close: Handler<()>,
    on_hidden: Handler<()>,
}

impl Popup {
    /// A popup in `layer` holding `content` (a node not in the tree yet).
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        content: NodeId,
        style: Style,
    ) -> Result<Self> {
        let Style {
            pad,
            modality,
            scrim: dims,
            material,
            radius,
            apart,
        } = style;
        let frame = tree.add(Kind::Padding(pad), Props::default());
        tree.append(frame, content);
        let place = tree.add(
            Kind::Padding(Insets::all(0.0)),
            Props::aligned(Align::Start, Align::Start),
        );
        tree.append(place, frame);
        let scrim = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::ZERO)),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        let surface = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        tree.append(surface, scrim);
        tree.append(surface, place);
        tree.append(layer.0.node, surface);
        layer.0.surfaces.borrow_mut().insert(surface);

        let c = cx.ui.compositor();
        let root = c.CreateContainerVisual()?;
        root.SetIsVisible(false)?;
        let (scrim_sprite, scrim_fades) = if dims {
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            let graph = effects::composite(
                "Scrim",
                effects::Mode::SourceOver,
                vec![
                    effects::blur("Blur", effects::source("Backdrop")?, SCRIM_BLUR)?,
                    effects::colour("Shade", SCRIM)?,
                ],
            )?;
            let factory = c.CreateEffectFactory(&graph.cast::<effects::Graph>()?)?;
            let brush = factory.CreateBrush()?;
            brush.SetSourceParameter(&HSTRING::from("Backdrop"), &c.CreateBackdropBrush()?)?;
            sprite.SetBrush(&brush)?;
            sprite.SetOpacity(0.0)?;
            root.Children()?.InsertAtTop(&sprite)?;
            let fades = Animated::new(cx.motion(), &sprite.cast()?)?;
            (Some(sprite), Some(fades))
        } else {
            (None, None)
        };
        let holder = c.CreateContainerVisual()?;
        let plate = GlassPlate::new(
            &cx.ui,
            material,
            // Apart, its glass shows what is behind its own window.
            if apart {
                Backdrop::Host
            } else {
                Backdrop::Window
            },
            radius,
            cx.theme,
            cx.scale,
        )?;
        holder.Children()?.InsertAtTop(plate.visual())?;
        let moves = Animated::new(cx.motion(), &plate.visual().cast()?)?;
        Ok(Self(Rc::new(PopupInner {
            cx: Rc::clone(cx),
            layer: Rc::downgrade(&layer.0),
            modality,
            surface,
            scrim,
            place,
            frame,
            root,
            holder,
            plate,
            moves,
            scrim_fades,
            scrim_sprite,
            open: Cell::new(false),
            from: Cell::new(Vector2 { X: 0.0, Y: -1.0 }),
            before: Cell::new(None),
            window: RefCell::default(),
            min_width: Cell::new(0.0),
            generation: Cell::new(0),
            still: Cell::new(false),
            nested: Cell::new(false),
            through: Cell::new(false),
            apart: if apart {
                Some(c.CreateContainerVisual()?)
            } else {
                None
            },
            float: RefCell::default(),
            on_close: Handler::default(),
            on_hidden: Handler::default(),
        })))
    }

    /// It opens from `parent` (a submenu from its menu): no scrim of its
    /// own, and while it is on top what `parent` holds still takes input.
    pub fn nest(&self, parent: &Popup) {
        self.0.nested.set(true);
        if let Some(layer) = self.0.layer.upgrade() {
            layer
                .parents
                .borrow_mut()
                .insert(self.0.surface, parent.0.surface);
        }
    }

    /// `node`, outside it, still takes input while it is open (a combo
    /// box's field).
    pub fn keep(&self, node: NodeId) {
        if let Some(layer) = self.0.layer.upgrade() {
            layer
                .kept
                .borrow_mut()
                .entry(self.0.surface)
                .or_default()
                .push(node);
        }
    }

    /// Where what it holds goes, above its glass.
    pub fn content(&self) -> &ContainerVisual {
        self.0.plate.content()
    }

    /// Its surface node (the whole window while open).
    pub fn surface(&self) -> NodeId {
        self.0.surface
    }

    /// The node of its plate.
    pub fn frame(&self) -> NodeId {
        self.0.frame
    }

    pub fn is_open(&self) -> bool {
        self.0.open.get()
    }

    /// Whether it is the top one open.
    pub fn on_top(&self) -> bool {
        self.0
            .layer
            .upgrade()
            .is_some_and(|l| l.open.borrow().last() == Some(&self.0.surface))
    }

    /// It is at least `w` wide from its next opening on.
    pub fn set_min_width(&self, w: f32) {
        self.0.min_width.set(w);
    }

    /// `f` is called when it closes.
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.on_close.set(move |()| f());
    }

    /// `f` is called once it has left after closing, and is hidden.
    pub fn on_hidden(&self, f: impl Fn() + 'static) {
        self.0.on_hidden.set(move |()| f());
    }

    /// Where its plate is (DIPs, in the window), while open.
    pub fn rect(&self, tree: &Tree) -> Option<Rect> {
        self.is_open().then(|| tree.absolute(self.0.frame))
    }

    /// Shows it in the scene (hidden): call once, after the layer's node is
    /// laid out, before the widgets in it.
    pub fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        match &me.apart {
            Some(host) => scene.show_apart(tree, me.surface, &me.root, host)?,
            None => scene.show(tree, me.surface, &me.root)?,
        }
        scene.show_holding(tree, me.frame, &me.holder, me.plate.content())?;
        self.place(tree)
    }

    /// Takes its frame from the last layout.
    pub fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let r = tree.frame(me.frame);
        me.plate.set_size(&me.cx.ui, r.w, r.h)?;
        if me.open.get() {
            if let Some(float) = me.float.borrow().as_ref() {
                float.place(tree.absolute(me.frame))?;
            }
        }
        Ok(())
    }

    /// Its own window, while it has one (see [`Style::apart`]).
    pub fn window(&self) -> Option<PopupWindow> {
        self.0.float.borrow().clone()
    }

    /// Opens it at `place`; the focus goes to `focus` (with its ring when
    /// `visible`) once it is laid out.
    pub fn open(&self, window: &Window, place: Place, focus: Option<NodeId>, visible: bool) {
        let me = &self.0;
        let free = me.modality == Modality::Free;
        if !me.open.replace(true) && !free {
            me.before.set(window.focused());
        }
        // With nothing of its own to focus, the keys are its at once (as a
        // Windows menu's), unless the focus is on a node it keeps.
        if focus.is_none() && !free {
            let kept = window.focused().is_some_and(|f| {
                me.layer.upgrade().is_some_and(|l| {
                    l.kept
                        .borrow()
                        .get(&me.surface)
                        .is_some_and(|k| k.contains(&f))
                })
            });
            if !kept {
                window.focus(None, None);
            }
        }
        *me.window.borrow_mut() = Some(window.clone());
        me.float(window);
        me.generation.set(me.generation.get() + 1);
        if let Some(layer) = me.layer.upgrade().filter(|_| free) {
            layer.free.borrow_mut().insert(me.surface);
        } else if let Some(layer) = me.layer.upgrade() {
            let mut open = layer.open.borrow_mut();
            open.retain(|&s| s != me.surface);
            open.push(me.surface);
        }
        let weak = Rc::downgrade(&self.0);
        me.cx.change_tree(move |tree| {
            if let Some(me) = weak.upgrade() {
                me.position(tree, place);
            }
        });
        let weak = Rc::downgrade(&self.0);
        let window = window.clone();
        me.cx.when_laid_out(move || {
            // Closed again before it was laid out: it does not come.
            if let Some(me) = weak.upgrade().filter(|me| me.open.get()) {
                if let Err(e) = me.come_in() {
                    me.cx.ui.report(&e);
                }
                if focus.is_some() {
                    window.focus(focus, Some(visible));
                }
            }
        });
    }

    /// Opens it as [`Popup::open`] does, standing there at once, its scrim
    /// too: what it was opened again for was open as it is (its window was
    /// built again while it was open).
    pub fn open_still(&self, window: &Window, place: Place, focus: Option<NodeId>, visible: bool) {
        self.0.still.set(true);
        self.open(window, place, focus, visible);
    }

    /// Places it again, open, at `place` (what it holds changed size).
    pub fn move_to(&self, place: Place) {
        if !self.is_open() {
            return;
        }
        let weak = Rc::downgrade(&self.0);
        self.0.cx.change_tree(move |tree| {
            if let Some(me) = weak.upgrade() {
                me.position(tree, place);
            }
        });
    }

    /// Closes it: it leaves, the focus goes back, then it hides.
    pub fn close(&self) -> Result<()> {
        let me = &self.0;
        if !me.open.replace(false) {
            return Ok(());
        }
        if let Some(layer) = me.layer.upgrade() {
            layer.open.borrow_mut().retain(|&s| s != me.surface);
            layer.free.borrow_mut().remove(&me.surface);
        }
        me.cx.remap();
        // Not borrowed on: what hears the closing may open it again.
        let window = me.window.borrow().clone();
        if let Some(window) = window.filter(|_| me.modality != Modality::Free) {
            let before = me.before.take();
            // Once the map no longer has this one's nodes.
            me.cx.when_laid_out(move || window.focus(before, None));
        }
        let generation = me.generation.get() + 1;
        me.generation.set(generation);
        let from = me.from.get();
        let weak = Rc::downgrade(&self.0);
        me.moves.leave(from, 0, move || {
            if let Some(me) = weak.upgrade() {
                if me.generation.get() == generation && !me.open.get() {
                    tell(me.root.SetIsVisible(false));
                    if let Some(float) = me.float.borrow().as_ref() {
                        float.hide();
                    }
                    me.on_hidden.call(());
                }
            }
        })?;
        if let Some(f) = &me.scrim_fades {
            f.opacity(
                0.0,
                Some(crate::tokens::motion::POP.scaled(crate::tokens::motion::LEAVE_SHARE)),
            )?;
        }
        me.on_close.call(());
        Ok(())
    }

    /// Hears the window's input: a press on its scrim or Escape closes a
    /// light one; Escape a modal one. Whether it took the event.
    pub fn input(&self, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.open.get() {
            return Ok(false);
        }
        match *event {
            Event::Down(n, ..) | Event::ContextMenu(Some(n), _) if n == me.catches() => {
                if me.modality == Modality::Light {
                    self.close()?;
                }
                Ok(true)
            }
            Event::Hover(n, _) | Event::Press(n, _) | Event::Invoke(n, _) if n == me.catches() => {
                Ok(true)
            }
            Event::Key(_, chord) if chord.key == Key::ESCAPE && self.on_top() => {
                self.close()?;
                Ok(true)
            }
            // Its window was left (a press on another app, the desktop):
            // a light one in a window of its own goes, as Windows' menus.
            Event::Frame { active: false, .. }
                if me.apart.is_some() && me.modality == Modality::Light =>
            {
                self.close()?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// Its plate lets the pointer through ([`Modality::Free`]).
    pub(super) fn let_through(&self) {
        self.0.through.set(true);
    }

    /// Its scrim takes the pointer while it is open (a nested one has
    /// none), or a free one's plate, that what is under it does not.
    pub fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        if !self.is_open() || self.0.nested.get() || self.0.through.get() {
            return;
        }
        map.insert(
            self.0.catches(),
            Interactive {
                focusable: false,
                ..Interactive::default()
            },
        );
    }
}

impl PopupInner {
    /// The node that takes the pointer beside what it holds.
    fn catches(&self) -> NodeId {
        if self.modality == Modality::Free {
            self.frame
        } else {
            self.scrim
        }
    }

    fn rtl(&self) -> bool {
        self.cx.rtl()
    }

    /// Its own window, made the first time it opens in `window` (see
    /// [`Style::apart`]).
    fn float(&self, window: &Window) -> Option<PopupWindow> {
        let host = self.apart.as_ref()?;
        if let Some(f) = self.float.borrow().as_ref() {
            return Some(f.clone());
        }
        let made = PopupWindow::new(window, Band::Menu, Pass::Takes).and_then(|f| {
            f.set_part(self.surface);
            unhang(host)?;
            f.host().Children()?.InsertAtTop(host)?;
            Ok(f)
        });
        match made {
            Ok(f) => {
                *self.float.borrow_mut() = Some(f.clone());
                Some(f)
            }
            Err(e) => {
                // It shows in the window then, as the popups that stay in
                // it (a layer's visual is in the window's DIPs too).
                self.cx.ui.report(&e);
                if let Some(layer) = self.layer.upgrade() {
                    let put =
                        unhang(host).and_then(|()| layer.visual.Children()?.InsertAtTop(host));
                    if let Err(e) = put {
                        self.cx.ui.report(&e);
                    }
                }
                None
            }
        }
    }

    /// Sizes and places it for `place` in its own window, as Windows
    /// places its menus (see [`crate::popup::place`]). False when it
    /// cannot (a dialog's or a sheet's place, which are the window's).
    fn position_apart(&self, tree: &mut Tree, window: &Window, place: Place) -> bool {
        let anchor = match place {
            Place::Below(a) => Anchor::Below(a),
            Place::Beside(a) => Anchor::Beside(a),
            Place::At(p) => Anchor::At(p),
            Place::Centred(a) => Anchor::Centred(a),
            Place::Centre | Place::End => return false,
        };
        let rtl = self.rtl();
        let Some(monitor) = popup::monitor_at(window, anchor) else {
            return false;
        };
        let room = monitor.room;
        let mut props = tree.props(self.frame);
        props.min = Size::new(self.min_width.get().min(room.w), 0.0);
        props.max = room;
        tree.set_props(self.frame, props);
        let size = tree.desired(self.frame, room);
        let size = Size::new(size.w.min(room.w), size.h.min(room.h));
        let Some(placed) = popup::place(window, anchor, size, GAP, rtl) else {
            return false;
        };
        // Its size holds wherever it is, inside the window or past it.
        props.min = size;
        props.max = size;
        tree.set_props(self.frame, props);
        let from = match place {
            Place::Beside(_) => {
                // It comes from the item's side.
                let start = if rtl { 1.0 } else { -1.0 };
                let side = if placed.flipped { -start } else { start };
                Vector2 { X: side, Y: 0.0 }
            }
            _ if placed.flipped => Vector2 { X: 0.0, Y: 1.0 },
            _ => Vector2 { X: 0.0, Y: -1.0 },
        };
        self.from.set(from);
        let f = placed.frame;
        let view = tree.viewport();
        let start = if rtl { view.w - f.x - f.w } else { f.x };
        // Its surface reaches it, so its place keeps its size.
        let mut reach = tree.props(self.surface);
        reach.min = Size::new((start + f.w).max(0.0), (f.y + f.h).max(0.0));
        tree.set_props(self.surface, reach);
        tree.set_kind(
            self.place,
            Kind::Padding(Insets {
                start,
                top: f.y,
                end: 0.0,
                bottom: 0.0,
            }),
        );
        true
    }

    /// Sizes and places it for `place` in the window.
    fn position(&self, tree: &mut Tree, place: Place) {
        // Apart only in a window of its own.
        let own = self.float.borrow().is_some();
        tree.set_apart(self.surface, own);
        if own {
            let window = self.window.borrow().clone();
            if window.is_some_and(|w| self.position_apart(tree, &w, place)) {
                return;
            }
        }
        let view = tree.viewport();
        let room = Size::new(
            (view.w - 2.0 * MARGIN).max(0.0),
            (view.h - 2.0 * MARGIN).max(0.0),
        );
        let mut props = tree.props(self.frame);
        props.min.w = self.min_width.get().min(room.w);
        props.max = room;
        props.min.h = if place == Place::End { room.h } else { 0.0 };
        tree.set_props(self.frame, props);
        let size = tree.desired(self.frame, room);
        let size = Size::new(size.w.min(room.w), size.h.min(room.h));
        let rtl = self.rtl();
        let up = Vector2 { X: 0.0, Y: -1.0 };
        let down = Vector2 { X: 0.0, Y: 1.0 };
        let fits_below = |y: f32| y + size.h <= view.h - MARGIN;
        let (x, y, from) = match place {
            Place::Below(a) | Place::Centred(a) => {
                let x = match place {
                    Place::Centred(_) => a.x + (a.w - size.w) / 2.0,
                    _ if rtl => a.x + a.w - size.w,
                    _ => a.x,
                };
                let below = a.y + a.h + GAP;
                if fits_below(below) || a.y - GAP - size.h < MARGIN {
                    (x, below, up)
                } else {
                    (x, a.y - GAP - size.h, down)
                }
            }
            Place::Beside(a) => {
                let after = if rtl { a.x - size.w } else { a.x + a.w };
                let before = if rtl { a.x + a.w } else { a.x - size.w };
                let fits = after >= MARGIN && after + size.w <= view.w - MARGIN;
                let x = if fits { after } else { before };
                // It comes from the element's side.
                let start = if rtl { 1.0 } else { -1.0 };
                let side = if fits { start } else { -start };
                (x, a.y - GAP, Vector2 { X: side, Y: 0.0 })
            }
            Place::At((px, py)) => {
                let x = if rtl { px - size.w } else { px };
                let y = if fits_below(py) { py } else { py - size.h };
                (x, y, up)
            }
            Place::Centre => ((view.w - size.w) / 2.0, (view.h - size.h) / 2.0, down),
            Place::End => {
                let x = if rtl {
                    MARGIN
                } else {
                    view.w - MARGIN - size.w
                };
                (
                    x,
                    MARGIN,
                    Vector2 {
                        X: if rtl { -1.0 } else { 1.0 },
                        Y: 0.0,
                    },
                )
            }
        };
        let x = x.clamp(MARGIN, (view.w - MARGIN - size.w).max(MARGIN));
        let y = y.clamp(MARGIN, (view.h - MARGIN - size.h).max(MARGIN));
        self.from.set(from);
        let start = if rtl { view.w - x - size.w } else { x };
        tree.set_kind(
            self.place,
            Kind::Padding(Insets {
                start: start.round(),
                top: y.round(),
                end: 0.0,
                bottom: 0.0,
            }),
        );
    }

    fn come_in(&self) -> Result<()> {
        self.root.SetIsVisible(true)?;
        if let Some(float) = self.float.borrow().as_ref() {
            float.show();
        }
        if self.still.replace(false) {
            self.moves.opacity(1.0, None)?;
            if let Some(f) = &self.scrim_fades {
                f.opacity(1.0, None)?;
            }
            return Ok(());
        }
        self.moves.enter(self.from.get(), 0)?;
        if let Some(f) = &self.scrim_fades {
            if let Some(s) = &self.scrim_sprite {
                s.SetOpacity(0.0)?;
            }
            f.opacity(0.0, None)?;
            f.opacity(1.0, Some(crate::tokens::motion::POP))?;
        }
        Ok(())
    }
}

/// Takes `visual` out of the visual it is in, if any.
fn unhang(visual: &ContainerVisual) -> Result<()> {
    if let Ok(parent) = visual.Parent() {
        parent.Children()?.Remove(visual)?;
    }
    Ok(())
}
