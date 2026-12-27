//! The bar's edit mode (`04` S1.7, `_dev/decisions.md`): while it is on
//! (Aesthetics → Taskbar → Edit layout, the layout Custom) every bar shows
//! its three zones as drop guides under its elements, and an editor over
//! them takes the pointer: the buttons do nothing. An element is dragged
//! with the toolkit's drag: the element under the pointer shows the bar's
//! hover plate round all of it (what a drag takes), it dims while it is
//! carried, the zone under
//! the pointer is the lit guide, and an `accent` marker shows where it
//! goes. Dropped on the bar, the custom layout is saved and every bar
//! follows, each element sliding from where it was to its new place
//! (`m.move`); dropped off it, it stays where it was.
//!
//! The guides share the bar between the zones: the centre one at least
//! the middle third, and never less than what the centre zone shows; the
//! leading and trailing ones the rest, each at least what its zone shows.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{NodeId, Rect, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::tokens::motion::MOVE;
use vanta_ui::tokens::{accent_soft, focus, radius, space, widget::SWATCH_DISABLED};
use vanta_ui::widgets::{Context, Look, Plate, Widget, CLEAR};
use vanta_ui::Window;
use windows::core::{Interface, Result, HSTRING};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::{Matrix4x4, Vector2, Vector3};

use super::bar_apps::Apps;
use super::bar_layout::{Element, Zone, Zones};
use super::bar_system::Row;

/// A carried element: at the opacity of a colour shown disabled.
const CARRIED: f32 = SWATCH_DISABLED;
/// Between two guides.
const GUIDE_GAP: f32 = space::SCALE[2];

thread_local! {
    /// The editors shown, to remember where their elements were before a
    /// drop.
    static EDITORS: RefCell<Vec<Weak<Inner>>> = RefCell::default();
    /// Where each bar's elements were before the last drop, by window.
    static BEFORE: RefCell<Vec<(isize, HashMap<Element, Rect>)>> = RefCell::default();
}

/// Remembers where every bar's elements are now: after a drop each
/// slides from there to its new place.
pub fn remember() {
    let editors: Vec<Rc<Inner>> = EDITORS.with(|e| {
        let mut e = e.borrow_mut();
        e.retain(|w| w.strong_count() > 0);
        e.iter().filter_map(Weak::upgrade).collect()
    });
    let before = editors.iter().map(|e| (e.window, e.frames())).collect();
    BEFORE.with(|b| *b.borrow_mut() = before);
}

/// Forgets them: the edit mode ended.
pub fn forget() {
    BEFORE.with(|b| b.borrow_mut().clear());
}

/// `visual` from `dx` DIPs along the bar back to its place with `m.move`;
/// with reduced motion, at its place at once.
fn slide(cx: &Context, visual: &ContainerVisual, dx: f32) -> Result<()> {
    let motion = cx.motion();
    if motion.reduced() || dx.abs() < 0.5 {
        return Ok(());
    }
    let props = cx.ui.compositor().CreatePropertySet()?;
    props.InsertScalar(&HSTRING::from("x"), dx)?;
    let follow = motion.expression(
        "Matrix4x4.CreateTranslation(Vector3(p.x, 0, 0))",
        &[("p", &props.cast()?)],
    )?;
    visual.StartAnimation(&HSTRING::from("TransformMatrix"), &follow)?;
    let spring = motion.spring(MOVE, Some(dx), 0.0)?;
    let (v, p) = (visual.clone(), props.clone());
    motion.batch(
        move || props.StartAnimation(&HSTRING::from("x"), &spring),
        move || {
            // At its place: the expression goes with the number it read.
            let _ = v.StopAnimation(&HSTRING::from("TransformMatrix"));
            let _ = v.SetTransformMatrix(Matrix4x4::translation(0.0, 0.0, 0.0));
            drop(p);
        },
    )
}

/// The edit mode on one bar (see the module). Cloning gives another
/// handle to the same.
#[derive(Clone)]
pub struct Editor(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    /// Its bar's window.
    window: isize,
    /// Over the elements: takes the pointer.
    node: NodeId,
    /// Under them: shows the guides and the marker.
    under: NodeId,
    /// Each zone's node and what it holds, leading first.
    zones: [(NodeId, NodeId); 3],
    rows: Vec<Row>,
    apps: Apps,
    /// What each zone holds now.
    order: Zones,
    /// The bar's hover plates' height: the guides' and the marker's.
    plate: f32,
    /// The room between the bar's ends and the guides there (its
    /// pieces', `Layout::end_room`).
    ends: f32,
    visual: ContainerVisual,
    guides: RefCell<Vec<(ContainerVisual, Plate)>>,
    marker: RefCell<Option<SpriteVisual>>,
    /// The hover plate round the element under the pointer.
    hover: RefCell<Option<(ContainerVisual, Plate)>>,
    hovered: Cell<Option<Element>>,
    /// The part of the bar each zone takes, leading first (DIPs in the
    /// window, along it).
    areas: Cell<[(f32, f32); 3]>,
    /// Where the apps are now.
    apps_frame: Cell<Rect>,
    down: Cell<(f32, f32)>,
    /// How far the pointer moved since, carrying.
    moved: Cell<(f32, f32)>,
    carried: Cell<Option<Element>>,
    lit: Cell<Option<Zone>>,
}

impl Editor {
    /// The editor over the bar whose zones are `zones` (each zone's node
    /// and what it holds, leading first), holding `order`, with its rows
    /// and apps; `under`: a node as large as the editor's, under the
    /// zones, for the guides; `plate`: the hover plates' height; `ends`:
    /// the room between the bar's ends and the guides there.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cx: &Rc<Context>,
        window: &Window,
        tree: &mut Tree,
        under: NodeId,
        zones: [(NodeId, NodeId); 3],
        rows: Vec<Row>,
        apps: Apps,
        order: Zones,
        (plate, ends): (f32, f32),
    ) -> Result<Self> {
        let node = tree.add(
            vanta_ui::layout::Kind::Leaf(vanta_ui::layout::Leaf::Fixed(
                vanta_ui::layout::Size::ZERO,
            )),
            vanta_ui::layout::Props::aligned(
                vanta_ui::layout::Align::Stretch,
                vanta_ui::layout::Align::Stretch,
            ),
        );
        let visual = cx.ui.compositor().CreateContainerVisual()?;
        let me = Rc::new(Inner {
            cx: Rc::clone(cx),
            window: window.hwnd().map_or(0, |h| h.0 as isize),
            node,
            under,
            zones,
            rows,
            apps,
            order,
            plate,
            ends,
            visual,
            guides: RefCell::default(),
            marker: RefCell::default(),
            hover: RefCell::default(),
            hovered: Cell::new(None),
            areas: Cell::new([(0.0, 0.0); 3]),
            apps_frame: Cell::new(Rect::default()),
            down: Cell::new((0.0, 0.0)),
            moved: Cell::new((0.0, 0.0)),
            carried: Cell::new(None),
            lit: Cell::new(None),
        });
        EDITORS.with(|e| {
            let mut e = e.borrow_mut();
            e.retain(|w| w.strong_count() > 0);
            e.push(Rc::downgrade(&me));
        });
        Ok(Self(me))
    }
}

impl Inner {
    fn look(&self, lit: bool) -> Look {
        let soft = accent_soft(self.cx.accent, self.cx.theme);
        Look::new(radius::SM, soft, lit.then_some(self.cx.accent))
    }

    /// Where each element shows now, DIPs in the window.
    fn frames(&self) -> HashMap<Element, Rect> {
        let mut out: HashMap<Element, Rect> = self.rows.iter().flat_map(Row::frames).collect();
        let apps = self.apps_frame.get();
        if apps.w > 0.0 {
            out.insert(Element::Apps, apps);
        }
        out
    }

    /// The zone whose part of the bar holds `x`.
    fn zone_at(&self, x: f32) -> Zone {
        let areas = self.areas.get();
        Zone::ALL
            .into_iter()
            .zip(areas)
            .min_by(|(_, a), (_, b)| {
                let off = |(s, e): (f32, f32)| (s - x).max(x - e).max(0.0);
                off(*a).total_cmp(&off(*b))
            })
            .map_or(Zone::Centre, |(z, _)| z)
    }

    /// Where the carried element would go for the pointer at `x`: its zone,
    /// its index there (counted without it), and the marker's place.
    fn target(&self, carried: Element, x: f32) -> (Zone, usize, f32) {
        let zone = self.zone_at(x);
        let frames = self.frames();
        let list: Vec<Element> = self
            .order
            .zone(zone)
            .iter()
            .copied()
            .filter(|&e| e != carried)
            .collect();
        let shown: Vec<(usize, Rect)> = list
            .iter()
            .enumerate()
            .filter_map(|(i, e)| frames.get(e).map(|r| (i, *r)))
            .collect();
        let rtl = self.cx.rtl();
        let before = |r: &Rect| {
            let centre = r.x + r.w / 2.0;
            if rtl {
                centre > x
            } else {
                centre < x
            }
        };
        let k = shown.iter().filter(|(_, r)| before(r)).count();
        // A frame's leading and trailing edges.
        let edges = |r: &Rect| {
            if rtl {
                (r.x + r.w, r.x)
            } else {
                (r.x, r.x + r.w)
            }
        };
        let (index, at) = match (shown.first(), k) {
            // Where an empty zone puts its first element: at its leading
            // end, its middle or its trailing end.
            (None, _) => {
                let (s, e) = self.areas.get()[zone_index(zone)];
                let (lead, trail) = if rtl {
                    (e - self.ends, s + self.ends)
                } else {
                    (s + self.ends, e - self.ends)
                };
                let at = match zone {
                    Zone::Leading => lead,
                    Zone::Centre => (s + e) / 2.0,
                    Zone::Trailing => trail,
                };
                (0, at)
            }
            (Some((_, first)), 0) => (0, edges(first).0),
            _ => {
                let (i, r) = shown[k - 1];
                (i + 1, edges(&r).1)
            }
        };
        (zone, index, at)
    }

    /// The hover plate round the element at `x`, or none.
    fn hover_at(&self, x: Option<f32>) -> Result<()> {
        let under = x.and_then(|x| {
            self.frames()
                .into_iter()
                .find(|(_, r)| (r.x..r.x + r.w).contains(&x))
        });
        if under.map(|(e, _)| e) == self.hovered.get() {
            return Ok(());
        }
        self.hovered.set(under.map(|(e, _)| e));
        let hover = self.hover.borrow();
        let Some((holder, plate)) = hover.as_ref() else {
            return Ok(());
        };
        if let Some((_, r)) = under {
            let size = self.visual.Size()?;
            holder.SetOffset(Vector3 {
                X: self.cx.snap(r.x),
                Y: self.cx.snap((size.Y - self.plate) / 2.0),
                Z: 0.0,
            })?;
            holder.SetSize(Vector2 {
                X: self.cx.snap(r.w),
                Y: self.plate,
            })?;
        }
        plate.hover(under.is_some(), true)
    }

    /// The guides lit and the marker placed for the pointer at `p`.
    fn follow(&self, p: (f32, f32)) -> Result<()> {
        let Some(carried) = self.carried.get() else {
            return Ok(());
        };
        let (zone, _, at) = self.target(carried, p.0);
        if self.lit.replace(Some(zone)) != Some(zone) {
            for (z, (_, plate)) in Zone::ALL.into_iter().zip(self.guides.borrow().iter()) {
                plate.set_look(&self.cx, self.look(z == zone))?;
            }
        }
        if let Some(m) = self.marker.borrow().as_ref() {
            let size = self.visual.Size()?;
            let wide = focus::RING_PX / self.cx.scale;
            m.SetOffset(Vector3 {
                X: self.cx.snap(at - wide / 2.0),
                Y: self.cx.snap((size.Y - self.plate) / 2.0),
                Z: 0.0,
            })?;
            m.SetSize(Vector2 {
                X: wide,
                Y: self.plate,
            })?;
        }
        Ok(())
    }

    /// Everything shown whole again, no guide lit, no marker.
    fn settle(&self) -> Result<()> {
        self.carried.set(None);
        self.lit.set(None);
        for row in &self.rows {
            row.dim(None, 1.0)?;
        }
        self.apps.dim(1.0)?;
        for (_, plate) in self.guides.borrow().iter() {
            plate.set_look(&self.cx, self.look(false))?;
        }
        if let Some(m) = self.marker.borrow().as_ref() {
            m.SetSize(Vector2 { X: 0.0, Y: 0.0 })?;
        }
        Ok(())
    }

    /// After a drop: each element from where it was (`before`) to where
    /// it is now.
    fn slide_from(&self, before: &HashMap<Element, Rect>) -> Result<()> {
        for (e, now) in self.frames() {
            let Some(was) = before.get(&e) else {
                continue;
            };
            let dx = was.x - now.x;
            if e == Element::Apps {
                slide(&self.cx, self.apps.visual(), dx)?;
            } else {
                for row in &self.rows {
                    for v in row.visuals_of(e) {
                        slide(&self.cx, &v, dx)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn drag_start(&self) -> Result<()> {
        let (x, _) = self.down.get();
        let carried = self
            .frames()
            .into_iter()
            .find(|(_, r)| (r.x..r.x + r.w).contains(&x))
            .map(|(e, _)| e);
        self.carried.set(carried);
        let Some(e) = carried else {
            return Ok(());
        };
        self.hover_at(None)?;
        for row in &self.rows {
            row.dim(Some(e), CARRIED)?;
        }
        if e == Element::Apps {
            self.apps.dim(CARRIED)?;
        }
        self.follow(self.down.get())
    }

    fn drag_end(&self, window: &Window, moved: (f32, f32), cancelled: bool) -> Result<()> {
        let Some(carried) = self.carried.get() else {
            return self.settle();
        };
        let (x, y) = self.down.get();
        let p = (x + moved.0, y + moved.1);
        let (w, h) = window.size();
        let on_bar = (0.0..w).contains(&p.0) && (0.0..h).contains(&p.1);
        let (zone, index, _) = self.target(carried, p.0);
        self.settle()?;
        if cancelled || !on_bar {
            return Ok(());
        }
        // What does not show now (the weather off, say) keeps its place.
        let all = super::bar::zones();
        let moved = all.moved_among(&self.order, carried, zone, index);
        if moved != all {
            remember();
            super::bar::save_zones(&moved);
        }
        Ok(())
    }
}

fn zone_index(zone: Zone) -> usize {
    match zone {
        Zone::Leading => 0,
        Zone::Centre => 1,
        Zone::Trailing => 2,
    }
}

/// The part of a bar `width` wide each zone takes, leading first, its
/// zones showing `shown` (each zone's start and end along the bar, none
/// when it shows nothing), right to left (`rtl`) or not.
pub fn areas(width: f32, shown: [Option<(f32, f32)>; 3], rtl: bool) -> [(f32, f32); 3] {
    let [lead, centre, trail] = shown;
    let (left, right) = if rtl { (trail, lead) } else { (lead, trail) };
    let third = width / 3.0;
    let middle = width / 2.0;
    let a = left
        .map_or(0.0, |(_, e)| e)
        .max(centre.map_or(middle, |(s, _)| s).min(third));
    let b = right
        .map_or(width, |(s, _)| s)
        .min(centre.map_or(middle, |(_, e)| e).max(width - third))
        .max(a);
    let (left, right) = ((0.0, a), (b, width));
    if rtl {
        [right, (a, b), left]
    } else {
        [left, (a, b), right]
    }
}

impl Widget for Editor {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        // Under the elements: they show whole over the guides.
        scene.show(tree, me.under, &me.visual)?;
        let mut guides = Vec::new();
        for _ in Zone::ALL {
            let holder = me.cx.ui.compositor().CreateContainerVisual()?;
            me.visual.Children()?.InsertAtTop(&holder)?;
            let plate = Plate::new(&me.cx, &holder, me.look(false))?;
            guides.push((holder, plate));
        }
        let holder = me.cx.ui.compositor().CreateContainerVisual()?;
        me.visual.Children()?.InsertAtTop(&holder)?;
        let plate = Plate::new(&me.cx, &holder, Look::new(radius::SM, CLEAR, None))?;
        *me.hover.borrow_mut() = Some((holder, plate));
        *me.guides.borrow_mut() = guides;
        let c = me.cx.ui.compositor();
        let brush = c.CreateColorBrushWithColor(ui_color(me.cx.accent))?;
        let marker = me.cx.sprite(&me.visual, &brush.cast()?, (0.0, 0.0))?;
        *me.marker.borrow_mut() = Some(marker);
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.apps_frame.set(tree.absolute(me.apps.node()));
        // In the window, as the pointer is; the guides in the editor,
        // which covers it.
        let whole = tree.absolute(me.node);
        let shown = me.zones.map(|(zone, holds)| {
            let r = tree.absolute(zone);
            (tree.frame(holds).w > 0.0).then_some((r.x - whole.x, r.x + r.w - whole.x))
        });
        let areas = areas(whole.w, shown, me.cx.rtl());
        me.areas.set(areas);
        // Just built after a drop: the elements slide to their places.
        let before = BEFORE.with(|b| {
            let mut b = b.borrow_mut();
            let i = b.iter().position(|(w, _)| *w == me.window)?;
            Some(b.remove(i).1)
        });
        if let Some(before) = before {
            me.slide_from(&before)?;
        }
        let inset = ((whole.h - me.plate) / 2.0).max(0.0);
        for ((holder, _), (s, e)) in me.guides.borrow().iter().zip(areas) {
            // Apart from each other and from the bar's ends, as its
            // elements are.
            let start = if s <= 0.0 {
                me.ends
            } else {
                s + GUIDE_GAP / 2.0
            };
            let end = if e >= whole.w {
                whole.w - me.ends
            } else {
                e - GUIDE_GAP / 2.0
            };
            holder.SetOffset(Vector3 {
                X: me.cx.snap(start),
                Y: me.cx.snap(inset),
                Z: 0.0,
            })?;
            holder.SetSize(Vector2 {
                X: me.cx.snap((end - start).max(0.0)),
                Y: me.plate,
            })?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(
            self.0.node,
            Interactive {
                focusable: false,
                draggable: true,
                follows_pointer: true,
                ring: false,
                ..Interactive::default()
            },
        );
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        match *event {
            Event::Pointer(n, p) if n == me.node => {
                if me.carried.get().is_none() {
                    me.hover_at(Some(p.0))?;
                }
                Ok(true)
            }
            Event::Hover(n, false) if n == me.node => {
                me.hover_at(None)?;
                Ok(true)
            }
            Event::Down(n, p, _) if n == me.node => {
                me.down.set(p);
                me.moved.set((0.0, 0.0));
                Ok(true)
            }
            Event::DragStart(n) if n == me.node => {
                me.drag_start()?;
                Ok(true)
            }
            Event::Drag(n, moved) if n == me.node => {
                let (x, y) = me.down.get();
                me.follow((x + moved.0, y + moved.1))?;
                me.moved.set(moved);
                Ok(true)
            }
            Event::DragEnd(n, cancelled) if n == me.node => {
                me.drag_end(window, me.moved.get(), cancelled)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_guide_is_at_least_the_middle_third() {
        let a = areas(900.0, [None, None, None], false);
        assert_eq!(a, [(0.0, 300.0), (300.0, 600.0), (600.0, 900.0)]);
        // A wide centre zone takes what it shows.
        let a = areas(900.0, [None, Some((200.0, 700.0)), None], false);
        assert_eq!(a[1], (200.0, 700.0));
    }

    #[test]
    fn a_zone_s_guide_reaches_past_what_it_shows() {
        // Apps from the start past the first third, nothing in the centre.
        let a = areas(
            900.0,
            [Some((0.0, 420.0)), None, Some((800.0, 900.0))],
            false,
        );
        assert_eq!(a[0], (0.0, 420.0));
        assert_eq!(a[1], (420.0, 600.0));
        assert_eq!(a[2], (600.0, 900.0));
    }

    #[test]
    fn right_to_left_the_leading_guide_is_on_the_right() {
        let a = areas(900.0, [Some((800.0, 900.0)), None, None], true);
        assert_eq!(a[0], (600.0, 900.0));
        assert_eq!(a[2], (0.0, 300.0));
    }

    #[test]
    fn a_full_bar_leaves_the_centre_guide_no_less_than_nothing() {
        let a = areas(
            900.0,
            [Some((0.0, 700.0)), None, Some((650.0, 900.0))],
            false,
        );
        assert!(a[1].1 >= a[1].0);
    }
}
