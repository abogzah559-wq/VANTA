//! A card of setting rows the user puts in order (`04` S5.4's readings,
//! S4's pages): each row has a grip at its start, as the languages in
//! Windows' settings.
//!
//! Dragged by its grip, a row lifts over the card (`02` §4: the elevation
//! of a menu) and follows the pointer inside it; the others make room with
//! `m.move` as its middle passes theirs, and its own place stays empty
//! under it. Near the top or the foot of the view the page scrolls. Let
//! go, it settles into its place; Escape puts everything back.
//!
//! From the keyboard a grip is a number, the row's place: Up and Down move
//! the row by one, Home and End to an end, and it stays in view with the
//! focus on it. Assistive technology reads "3 of 15" and may set it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::frame::{card, SettingRow};
use super::scroll::ScrollView;
use super::{v2, v3, Access, Base, Context, Handler, Look, Plate, Range, Role, Widget, CLEAR};
use crate::glass::{Backdrop, Kind as GlassKind, Material, Plate as GlassPlate};
use crate::icon::Icon;
use crate::input::{Event, Interactive, Key, Mods, Value};
use crate::layout::{Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, MOVE, SNAP};
use crate::scene::Scene;
use crate::tokens::icon::BOX;
use crate::tokens::widget::{ORDER_EDGE, ORDER_GRIP, ORDER_SPEED};
use crate::tokens::{radius, LINE_SUBTLE, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

/// Between two steps of the page's scrolling under a drag: a frame at
/// 60 Hz.
const TICK: Duration = Duration::from_millis(16);

/// Says a place: (the place from 1, how many there are).
type Says = Rc<dyn Fn(usize, usize) -> String>;

/// The card (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct OrderGroup(Rc<Inner>);

struct Inner {
    me: Weak<Inner>,
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    says: Says,
    /// The view it scrolls in.
    scroll: Option<ScrollView>,
    /// From the top to the foot.
    rows: RefCell<Vec<Rc<Held>>>,
    dividers: RefCell<Vec<SpriteVisual>>,
    /// Its frame and the view's in the window, as last laid out.
    frame: Cell<Rect>,
    view: Cell<Rect>,
    /// Where the pointer went down.
    down: Cell<(f32, f32)>,
    drag: RefCell<Option<Drag>>,
    /// A row let go, and where its top was in the window: it settles from
    /// there once the rows are laid out.
    landing: RefCell<Option<(Rc<Held>, f32)>>,
    ticking: Cell<bool>,
    /// When it scrolled last under this drag; none while it stands.
    scrolled: Cell<Option<Instant>>,
    enabled: Cell<bool>,
    on_order: Handler<Vec<usize>>,
}

/// A row and what moves it.
struct Held {
    /// Which row it is, as the app gave them.
    id: usize,
    row: SettingRow,
    holder: NodeId,
    /// Placed by the scene, which springs it to a new place; what it holds
    /// is in `body`, which follows the pointer.
    root: ContainerVisual,
    body: ContainerVisual,
    lifted: Animated,
    grip: Grip,
    /// The plate under it while it is lifted, made at its first drag.
    plate: RefCell<Option<Lift>>,
    frame: Cell<Rect>,
}

struct Lift {
    plate: GlassPlate,
    fades: Animated,
}

struct Grip {
    base: Base,
    name: String,
    shown: RefCell<Option<(Plate, SpriteVisual)>>,
}

struct Drag {
    row: Rc<Held>,
    /// Where the row's top was in the window when it was taken.
    top: f32,
    /// How far the pointer is from where it went down.
    moved: (f32, f32),
    /// The order it was taken from.
    before: Vec<usize>,
}

impl OrderGroup {
    /// A card named `name` of `rows`, in order, each with what its grip is
    /// called ("Place of FPS"). `says` says a place of so many ("3 of
    /// 15"); `scroll` is the view the card is in, which scrolls under a
    /// drag.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        rows: Vec<(SettingRow, String)>,
        says: impl Fn(usize, usize) -> String + 'static,
        scroll: Option<&ScrollView>,
    ) -> Result<Self> {
        let c = cx.ui.compositor();
        let node = tree.add(Kind::Stack(Stack::column()), Props::default());
        let mut held = Vec::new();
        for (id, (row, grip)) in rows.into_iter().enumerate() {
            let g = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(ORDER_GRIP.0, ORDER_GRIP.1))),
                Props::default(),
            );
            row.start(tree, g);
            let holder = tree.add(Kind::Overlay, Props::default());
            tree.append(holder, row.node());
            tree.append(node, holder);
            let root = c.CreateContainerVisual()?;
            let body = cx.container(&root)?;
            held.push(Rc::new(Held {
                id,
                row,
                holder,
                lifted: Animated::new(cx.motion(), &body.cast()?)?,
                root,
                body,
                grip: Grip {
                    base: Base::new(cx, g, radius::SM)?,
                    name: grip,
                    shown: RefCell::default(),
                },
                plate: RefCell::default(),
                frame: Cell::default(),
            }));
        }
        let root = c.CreateContainerVisual()?;
        let me = Self(Rc::new_cyclic(|me| Inner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            node,
            root,
            name: name.to_owned(),
            says: Rc::new(says),
            scroll: scroll.cloned(),
            rows: RefCell::new(held),
            dividers: RefCell::default(),
            frame: Cell::default(),
            view: Cell::default(),
            down: Cell::default(),
            drag: RefCell::default(),
            landing: RefCell::default(),
            ticking: Cell::new(false),
            scrolled: Cell::new(None),
            enabled: Cell::new(true),
            on_order: Handler::default(),
        }));
        me.0.corners()?;
        Ok(me)
    }

    /// Which rows (as they were given) it shows, from the top.
    pub fn order(&self) -> Vec<usize> {
        self.0.ids()
    }

    /// Runs `f` with the new order when the user has changed it: once a
    /// drag ends in another place, or at each key.
    pub fn on_order(&self, f: impl Fn(Vec<usize>) + 'static) {
        self.0.on_order.set(f);
    }

    /// Puts the rows in `order` (every row once), each springing to its
    /// place; the app is not told. A drag goes on in the new order.
    pub fn set_order(&self, order: &[usize]) {
        self.0.restore(order);
        self.0.reorder();
    }

    /// Whether the grips take the pointer and the keys; the rows are the
    /// app's.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        self.0.enabled.set(on);
        for r in self.0.rows.borrow().iter() {
            if r.grip.base.set_enabled(on)? {
                r.grip.restyle()?;
            }
        }
        Ok(())
    }

    /// The row now lifted (tests).
    pub fn lifted(&self) -> Option<usize> {
        self.0.drag.borrow().as_ref().map(|d| d.row.id)
    }

    /// Row `id`'s grip (tests).
    pub fn grip(&self, id: usize) -> Option<NodeId> {
        self.0
            .rows
            .borrow()
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.grip.base.node)
    }
}

/// How many DIP the page scrolls in a step with the pointer at `y` over a
/// view from `top` to `bottom`: up near its top, down near its foot,
/// faster towards the edge and past it.
fn speed(y: f32, top: f32, bottom: f32) -> f32 {
    let edge = ORDER_EDGE.min((bottom - top) / 4.0);
    if edge <= 0.0 {
        0.0
    } else if y < top + edge {
        -ORDER_SPEED * ((top + edge - y) / edge).min(1.0)
    } else if y > bottom - edge {
        ORDER_SPEED * ((y - (bottom - edge)) / edge).min(1.0)
    } else {
        0.0
    }
}

/// How near two middles are when one has reached the other, DIP: a row at
/// the card's foot is where the last one is, not past it.
const REACHED: f32 = 1.0;

/// Where a row whose middle is at `middle` goes among `others`: the middle
/// of each, and whether it is above the row now. The row passes one once
/// it reaches its middle, from either side.
fn place_for(middle: f32, others: impl Iterator<Item = (f32, bool)>) -> usize {
    others
        .filter(|&(o, above)| {
            if above {
                middle > o + REACHED
            } else {
                middle >= o - REACHED
            }
        })
        .count()
}

impl Grip {
    fn look() -> Look {
        Look::new(radius::SM, CLEAR, None).flat()
    }

    fn colour(&self) -> crate::tokens::Color {
        let cx = &self.base.cx;
        if self.base.enabled() {
            cx.colour(TEXT_SECONDARY)
        } else {
            super::muted(cx)
        }
    }

    fn restyle(&self) -> Result<()> {
        if let Some((_, icon)) = self.shown.borrow().as_ref() {
            let cx = &self.base.cx;
            icon.SetBrush(&cx.icon(Icon::GripVertical, self.colour(), BOX)?)?;
        }
        Ok(())
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.base.cx);
        let at = self.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &self.base.root, Self::look())?;
        let brush = cx.icon(Icon::GripVertical, self.colour(), BOX)?;
        let icon = cx.sprite(&self.base.root, &brush, (BOX, BOX))?;
        icon.SetOffset(v3((at.w - BOX) / 2.0, (at.h - BOX) / 2.0))?;
        *self.shown.borrow_mut() = Some((plate, icon));
        Ok(())
    }
}

impl Held {
    /// The plate under it comes (made the first time) or goes.
    fn lift(self: &Rc<Self>, cx: &Context, on: bool) -> Result<()> {
        if self.plate.borrow().is_none() {
            if !on {
                return Ok(());
            }
            let plate = GlassPlate::new(
                &cx.ui,
                Material::new(GlassKind::Solid),
                Backdrop::Window,
                radius::MD,
                cx.theme,
                cx.scale,
            )?;
            let at = self.frame.get();
            plate.set_size(&cx.ui, at.w, at.h)?;
            self.body.Children()?.InsertAtBottom(plate.visual())?;
            let fades = Animated::new(cx.motion(), &plate.visual().cast()?)?;
            fades.opacity(0.0, None)?;
            *self.plate.borrow_mut() = Some(Lift { plate, fades });
        }
        let plate = self.plate.borrow();
        let Some(l) = plate.as_ref() else {
            return Ok(());
        };
        if on {
            l.plate.visual().SetIsVisible(true)?;
            return l.fades.opacity(1.0, Some(SNAP));
        }
        l.fades.opacity(0.0, Some(SNAP))?;
        let me = Rc::downgrade(self);
        l.fades.when_still(move || {
            let Some(me) = me.upgrade() else {
                return;
            };
            let plate = me.plate.borrow();
            if let Some(l) = plate.as_ref() {
                // Taken again meanwhile, it stays.
                if l.fades.target(crate::motion::Prop::Opacity)[0] == 0.0 {
                    tell(l.plate.visual().SetIsVisible(false));
                }
            }
        });
        Ok(())
    }
}

impl Inner {
    fn ids(&self) -> Vec<usize> {
        self.rows.borrow().iter().map(|r| r.id).collect()
    }

    /// Its rows in `order`; one it does not name goes last.
    fn restore(&self, order: &[usize]) {
        self.rows
            .borrow_mut()
            .sort_by_key(|r| order.iter().position(|&o| o == r.id).unwrap_or(order.len()));
    }

    /// The first row's corners are the card's top ones, the last's its
    /// bottom ones; a lifted row's are its plate's.
    fn corners(&self) -> Result<()> {
        let rows = self.rows.borrow();
        let n = rows.len();
        let lifted = self.drag.borrow().as_ref().map(|d| d.row.id);
        for (i, r) in rows.iter().enumerate() {
            let corners = if lifted == Some(r.id) {
                [radius::MD; 4]
            } else {
                let top = if i == 0 { radius::LG } else { 0.0 };
                let bottom = if i + 1 == n { radius::LG } else { 0.0 };
                [top, top, bottom, bottom]
            };
            r.row.set_corners(corners)?;
        }
        Ok(())
    }

    /// The tree takes the rows' order; those that moved spring to their
    /// places, a lifted one takes its at once, under the pointer.
    fn reorder(&self) {
        let me = Weak::clone(&self.me);
        self.cx.change_scene(move |tree, scene| {
            let Some(me) = me.upgrade() else {
                return Ok(());
            };
            if !tree.contains(me.node) {
                return Ok(());
            }
            let lifted = me.drag.borrow().as_ref().map(|d| d.row.id);
            let landing = me.landing.borrow().as_ref().map(|(r, _)| r.id);
            let before = tree.children(me.node).to_vec();
            for (i, r) in me.rows.borrow().iter().enumerate() {
                if before.get(i) != Some(&r.holder) && ![lifted, landing].contains(&Some(r.id)) {
                    scene.spring_once(r.holder, me.cx.motion(), MOVE)?;
                }
                if tree.children(me.node).get(i) != Some(&r.holder) {
                    tree.detach(r.holder);
                    tree.insert(me.node, i, r.holder);
                }
            }
            me.corners()
        });
    }

    /// Puts `row` at `to` among the others; whether that moved it.
    fn put(&self, row: &Rc<Held>, to: usize) -> bool {
        {
            let mut rows = self.rows.borrow_mut();
            let Some(from) = rows.iter().position(|r| Rc::ptr_eq(r, row)) else {
                return false;
            };
            let to = to.min(rows.len() - 1);
            if from == to {
                return false;
            }
            let r = rows.remove(from);
            rows.insert(to, r);
        }
        self.reorder();
        true
    }

    /// The top of a dragged row in the window: under the pointer, inside
    /// the card.
    fn top_of(&self, d: &Drag) -> f32 {
        let card = self.frame.get();
        let last = (card.y + card.h - d.row.frame.get().h).max(card.y);
        (d.top + d.moved.1).clamp(card.y, last)
    }

    /// The dragged row's content where the pointer has it, wherever its
    /// place is now.
    fn follow(&self) -> Result<()> {
        if let Some(d) = self.drag.borrow().as_ref() {
            let y = self.top_of(d) - d.row.frame.get().y;
            d.row.lifted.offset(v3(0.0, y), None)?;
        }
        Ok(())
    }

    /// The others make room for the dragged row where it is.
    fn arrange(&self) {
        let (row, to) = {
            let drag = self.drag.borrow();
            let Some(d) = drag.as_ref() else {
                return;
            };
            let middle = self.top_of(d) + d.row.frame.get().h / 2.0;
            let rows = self.rows.borrow();
            let now = rows.iter().position(|r| Rc::ptr_eq(r, &d.row));
            let others = rows
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != now)
                .map(|(i, r)| {
                    let f = r.frame.get();
                    (f.y + f.h / 2.0, Some(i) < now)
                });
            (Rc::clone(&d.row), place_for(middle, others))
        };
        self.put(&row, to);
    }

    fn drag_start(&self, row: &Rc<Held>) -> Result<()> {
        *self.landing.borrow_mut() = None;
        *self.drag.borrow_mut() = Some(Drag {
            row: Rc::clone(row),
            top: row.frame.get().y,
            moved: (0.0, 0.0),
            before: self.ids(),
        });
        // Over the others and the lines between them.
        self.root.Children()?.Remove(&row.root)?;
        self.root.Children()?.InsertAtTop(&row.root)?;
        row.lift(&self.cx, true)?;
        self.corners()
    }

    fn drag_to(&self, moved: (f32, f32)) -> Result<()> {
        match self.drag.borrow_mut().as_mut() {
            Some(d) => d.moved = moved,
            None => return Ok(()),
        }
        self.arrange();
        self.follow()?;
        self.scroll_on();
        Ok(())
    }

    fn drag_end(&self, cancelled: bool) -> Result<()> {
        let Some(d) = self.drag.borrow_mut().take() else {
            return Ok(());
        };
        let top = self.top_of(&d);
        *self.landing.borrow_mut() = Some((Rc::clone(&d.row), top));
        if cancelled {
            self.restore(&d.before);
        }
        self.reorder();
        d.row.lift(&self.cx, false)?;
        let now = self.ids();
        if now != d.before {
            self.on_order.call(now);
        }
        Ok(())
    }

    /// A row let go goes from where it was to its place.
    fn land(&self) -> Result<()> {
        let Some((row, top)) = self.landing.borrow_mut().take() else {
            return Ok(());
        };
        let y = top - row.frame.get().y;
        row.lifted.offset(v3(0.0, y), None)?;
        row.lifted.offset(v3(0.0, 0.0), Some(MOVE))
    }

    /// Where the page scrolls to under a drag, `after` its last step; none
    /// away from the view's edges or at the content's end.
    fn scrolls(&self, after: Duration) -> Option<(f32, f32)> {
        let (drag, scroll) = (self.drag.borrow(), self.scroll.as_ref()?);
        let d = drag.as_ref()?;
        let view = self.view.get();
        let by =
            speed(self.down.get().1 + d.moved.1, view.y, view.y + view.h) * after.as_secs_f32();
        let s = scroll.state();
        let to = (s.offset.1 + by).clamp(0.0, (s.extent.h - s.viewport.h).max(0.0));
        (by != 0.0 && to != s.offset.1).then_some((s.offset.0, to))
    }

    /// Scrolls the page while the pointer holds a row near the view's
    /// edge: a step every [`TICK`], as far as the time since the last.
    fn scroll_on(&self) {
        if self.ticking.get() {
            return;
        }
        if self.scrolls(TICK).is_none() {
            self.scrolled.set(None);
            return;
        }
        if self.scrolled.get().is_none() {
            self.scrolled.set(Some(Instant::now()));
        }
        self.ticking.set(true);
        let me = Weak::clone(&self.me);
        let ticked = self.cx.ui.after(TICK, move || {
            let Some(me) = me.upgrade() else {
                return;
            };
            me.ticking.set(false);
            // A step of a busy moment is no leap.
            let after = me
                .scrolled
                .replace(Some(Instant::now()))
                .map_or(TICK, |t| t.elapsed().min(4 * TICK));
            if let (Some(to), Some(scroll)) = (me.scrolls(after), me.scroll.as_ref()) {
                scroll.scroll_to(to, false);
                let next = Weak::clone(&me.me);
                me.cx.when_laid_out(move || {
                    if let Some(me) = next.upgrade() {
                        me.arrange();
                        me.scroll_on();
                    }
                });
            }
        });
        if ticked.is_err() {
            self.ticking.set(false);
        }
    }

    /// The user put `row` at `to` from the keyboard, or assistive
    /// technology did: it stays in view.
    fn move_to(&self, row: &Rc<Held>, to: usize) {
        if self.drag.borrow().is_some() || !self.put(row, to) {
            return;
        }
        if let Some(scroll) = &self.scroll {
            let (scroll, holder, cx) = (scroll.clone(), row.holder, Rc::clone(&self.cx));
            self.cx.when_laid_out(move || {
                cx.change_tree(move |tree| scroll.bring_into_view(tree, holder, true));
            });
        }
        self.on_order.call(self.ids());
    }

    /// Each divider starts where the title of the row under it does.
    fn place_dividers(&self, tree: &Tree) -> Result<()> {
        let at = self.frame.get();
        let px = 1.0 / self.cx.scale;
        let rows = self.rows.borrow();
        for (d, r) in self.dividers.borrow().iter().zip(rows.iter().skip(1)) {
            let row = r.frame.get();
            let t = tree.absolute(r.row.words());
            let inset = if self.cx.rtl() {
                (row.x + row.w) - (t.x + t.w)
            } else {
                t.x - row.x
            };
            let length = (at.w - inset).max(0.0);
            d.SetSize(v2(length, px))?;
            d.SetOffset(v3(self.cx.x(inset, length, at.w), row.y - at.y))?;
        }
        Ok(())
    }

    /// Takes the frames of the last layout.
    fn take_frames(&self, tree: &Tree) {
        self.frame.set(tree.absolute(self.node));
        if let Some(s) = &self.scroll {
            self.view.set(tree.absolute(s.scroll_node()));
        }
        for r in self.rows.borrow().iter() {
            r.frame.set(tree.absolute(r.holder));
        }
    }
}

impl Widget for OrderGroup {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        scene.show(tree, me.node, &me.root)?;
        cx.layer(&me.root, &cx.plate(card(cx), false)?)?;
        me.take_frames(tree);
        let rows = me.rows.borrow();
        for r in rows.iter() {
            scene.show_holding(tree, r.holder, &r.root, &r.body)?;
            r.row.show(tree, scene)?;
            r.grip.show(tree, scene)?;
        }
        let hair = cx.plate(Look::new(0.0, cx.colour(LINE_SUBTLE), None), false)?;
        let mut dividers = Vec::new();
        for _ in 1..rows.len() {
            dividers.push(cx.sprite(&me.root, &hair, (0.0, 0.0))?);
        }
        *me.dividers.borrow_mut() = dividers;
        me.place_dividers(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.take_frames(tree);
        for r in me.rows.borrow().iter() {
            r.row.place(tree)?;
            r.grip.base.place(tree)?;
            if let Some(l) = r.plate.borrow().as_ref() {
                let at = r.frame.get();
                l.plate.set_size(&me.cx.ui, at.w, at.h)?;
            }
        }
        me.place_dividers(tree)?;
        me.follow()?;
        me.land()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for r in self.0.rows.borrow().iter() {
            r.row.interactive(map);
            map.insert(
                r.grip.base.node,
                Interactive {
                    draggable: true,
                    enter: false,
                    ..r.grip.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let rows = me.rows.borrow().clone();
        let of = |n: NodeId| rows.iter().find(|r| r.grip.base.node == n);
        for r in &rows {
            let g = &r.grip;
            let hover = |on: bool| -> Result<()> {
                if let Some((plate, _)) = g.shown.borrow().as_ref() {
                    plate.hover(on, true)?;
                }
                Ok(())
            };
            if g.base.enabled() && g.base.pointer(event, hover)? {
                return Ok(true);
            }
        }
        let n = rows.len();
        match event {
            Event::Down(node, at, _) if of(*node).is_some() => {
                me.down.set(*at);
                return Ok(true);
            }
            Event::DragStart(node) => {
                if let Some(r) = of(*node) {
                    me.drag_start(r)?;
                    return Ok(true);
                }
            }
            Event::Drag(node, moved) if of(*node).is_some() => {
                me.drag_to(*moved)?;
                return Ok(true);
            }
            Event::DragEnd(node, cancelled) if of(*node).is_some() => {
                me.drag_end(*cancelled)?;
                return Ok(true);
            }
            Event::Invoke(node, _) if of(*node).is_some() => return Ok(true),
            Event::Key(Some(node), chord) if chord.mods == Mods::NONE => {
                if let Some(r) = of(*node) {
                    let at = rows.iter().position(|x| Rc::ptr_eq(x, r)).unwrap_or(0);
                    let to = match chord.key {
                        Key::UP => at.saturating_sub(1),
                        Key::DOWN => at + 1,
                        Key::HOME => 0,
                        Key::END => n - 1,
                        _ => return Ok(false),
                    };
                    me.move_to(r, to);
                    return Ok(true);
                }
            }
            Event::SetValue(node, Value::Number(v)) => {
                if let Some(r) = of(*node) {
                    me.move_to(r, (v.round().max(1.0) as usize) - 1);
                    return Ok(true);
                }
            }
            _ => {}
        }
        for r in &rows {
            if r.row.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        out.push(Access::new(me.node, Role::Group, me.name.clone()));
        let rows = me.rows.borrow();
        let n = rows.len();
        for (i, r) in rows.iter().enumerate() {
            let mut a = Access::new(r.grip.base.node, Role::SpinButton, r.grip.name.clone());
            a.enabled = r.grip.base.enabled();
            a.range = Some(Range {
                min: 1.0,
                max: n as f64,
                value: (i + 1) as f64,
                step: 1.0,
            });
            a.value = Some((me.says)(i + 1, n));
            out.push(a);
            r.row.access(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_goes_where_its_middle_is_among_the_others() {
        // Four rows of 44, the first one held.
        let from_top = [66.0, 110.0, 154.0].map(|o| (o, false));
        let at = |y| place_for(y, from_top.into_iter());
        assert_eq!([at(22.0), at(60.0), at(66.0), at(111.0)], [0, 0, 1, 2]);
        // At the card's foot it is where the last one is: past it.
        assert_eq!([at(153.99), at(154.0), at(500.0)], [3, 3, 3]);
        // The last one held, up to the card's top.
        let from_foot = [22.0, 66.0, 110.0].map(|o| (o, true));
        let at = |y| place_for(y, from_foot.into_iter());
        assert_eq!([at(154.0), at(112.0), at(110.0)], [3, 3, 2]);
        assert_eq!([at(22.01), at(22.0), at(0.0)], [0, 0, 0]);
    }

    #[test]
    fn the_page_scrolls_near_its_edges_only() {
        let at = |y| speed(y, 100.0, 700.0);
        assert_eq!(at(400.0), 0.0);
        assert_eq!(at(100.0 + ORDER_EDGE), 0.0);
        assert_eq!(at(700.0 - ORDER_EDGE), 0.0);
        // Half way into the edge, half as fast; past it, no faster.
        assert_eq!(at(100.0 + ORDER_EDGE / 2.0), -ORDER_SPEED / 2.0);
        assert_eq!(at(20.0), -ORDER_SPEED);
        assert_eq!(at(900.0), ORDER_SPEED);
        // A view too low for both edges keeps a middle that stays still.
        assert_eq!(speed(20.0, 0.0, 40.0), 0.0);
        assert_eq!(speed(0.0, 0.0, 0.0), 0.0);
    }
}
