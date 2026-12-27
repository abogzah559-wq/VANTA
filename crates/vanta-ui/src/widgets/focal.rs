//! [`FocalPoint`] (`04` S6: "focal point (user-draggable)"): a picture and
//! the point of it that stays in view wherever it is cut.
//!
//! The whole picture, as large as its place allows, its corners `r.sm`,
//! edged with `line.subtle`; the point is a ring (the colour picker's
//! thumb, clear inside) that goes where the picture is pressed and follows
//! a drag. From the keyboard: the arrows a hundredth, Page Up and Page
//! Down a tenth up and down, Home and End to the sides. A picture is not
//! mirrored right to left, so neither is its point: Left goes left.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;
use windows::UI::Composition::CompositionRoundedRectangleGeometry;

use super::colour::Knob;
use super::picture::{draw_pixels, Pixels};
use super::{v2, Access, Base, Context, Drawing, Handler, Look, Pin, Role, Widget, CLEAR};
use crate::input::{Event, Interactive, Key, Mods};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::scene::Scene;
use crate::tokens::{radius, LINE_SUBTLE};
use crate::window::Window;

/// How far a key moves the point.
const STEP: f32 = 0.01;

type Says = Rc<dyn Fn(f32, f32) -> String>;

/// A picture and its focal point (see the module). Cloning gives another
/// handle to the same one.
#[derive(Clone)]
pub struct FocalPoint(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    base: Base,
    name: String,
    pixels: Rc<Pixels>,
    /// 0 to 1 across from the left, and down.
    at: Cell<(f32, f32)>,
    /// Where the pointer pressed, in the window.
    grab: Cell<Option<(f32, f32)>>,
    shown: RefCell<Option<Shown>>,
    says: RefCell<Says>,
    on_change: Handler<(f32, f32)>,
}

struct Shown {
    drawing: Drawing,
    clip: CompositionRoundedRectangleGeometry,
    knob: Knob,
}

/// `picture`'s size made as large as `room` allows.
fn fitted(picture: (u32, u32), room: Size) -> Size {
    let (w, h) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
    let k = (room.w / w).min(room.h / h);
    Size::new((w * k).round().max(1.0), (h * k).round().max(1.0))
}

/// Where a key takes the point from `at`; none: not one of its keys.
fn keyed(at: (f32, f32), key: Key) -> Option<(f32, f32)> {
    let (dx, dy) = match key {
        Key::LEFT => (-STEP, 0.0),
        Key::RIGHT => (STEP, 0.0),
        Key::UP => (0.0, -STEP),
        Key::DOWN => (0.0, STEP),
        Key::PAGE_UP => (0.0, -10.0 * STEP),
        Key::PAGE_DOWN => (0.0, 10.0 * STEP),
        Key::HOME => (-1.0, 0.0),
        Key::END => (1.0, 0.0),
        _ => return None,
    };
    // On the hundredths, so that keys come back to where they began.
    let on = |v: f32| ((v * 100.0).round() / 100.0).clamp(0.0, 1.0);
    Some((on(at.0 + dx), on(at.1 + dy)))
}

impl FocalPoint {
    /// `pixels`, as large as `room` allows, its point in the middle; named
    /// `name` for assistive technology.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        pixels: Rc<Pixels>,
        room: Size,
    ) -> Result<Self> {
        let size = fitted((pixels.width, pixels.height), room);
        let node = tree.add(Kind::Leaf(Leaf::Fixed(size)), Props::default());
        let base = Base::new(cx, node, radius::SM)?;
        // A drag moves the point: the picture stays under the pointer.
        base.without_shrink();
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            base,
            name: name.to_owned(),
            pixels,
            at: Cell::new((0.5, 0.5)),
            grab: Cell::new(None),
            shown: RefCell::default(),
            says: RefCell::new(Rc::new(|x, y| {
                format!("{}, {}", (x * 100.0).round(), (y * 100.0).round())
            })),
            on_change: Handler::default(),
        })))
    }

    /// What assistive technology reads for the point, from how far across
    /// (from the left) and down it is, 0 to 1.
    #[must_use]
    pub fn says(self, f: impl Fn(f32, f32) -> String + 'static) -> Self {
        *self.0.says.borrow_mut() = Rc::new(f);
        self
    }

    /// Where the point is: across from the left and down, 0 to 1.
    pub fn at(&self) -> (f32, f32) {
        self.0.at.get()
    }

    /// Puts the point there (the app's doing: not reported).
    pub fn put(&self, x: f32, y: f32) -> Result<()> {
        self.0.set((x, y), false)
    }

    /// `f` is called with the point after each of the user's moves.
    pub fn on_change(&self, f: impl Fn((f32, f32)) + 'static) {
        self.0.on_change.set(f);
    }
}

impl Inner {
    fn set(&self, (x, y): (f32, f32), report: bool) -> Result<()> {
        let to = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let before = self.at.replace(to);
        self.place_knob()?;
        if report && before != to {
            self.on_change.call(to);
        }
        Ok(())
    }

    fn place_knob(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let (w, h) = self.base.size();
        let (x, y) = self.at.get();
        s.knob.put(&self.cx, x * w, y * h, CLEAR)
    }

    /// The pointer at `p` (in the window).
    fn point(&self, p: (f32, f32)) -> Result<()> {
        let (w, h) = self.base.size();
        let (x, y) = self.base.local(p);
        self.set((x / w.max(1.0), y / h.max(1.0)), true)
    }
}

impl Widget for FocalPoint {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let r = me.base.show(tree, scene)?;
        let holder = cx.container(&me.base.root)?;
        let c = cx.ui.compositor();
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(radius::SM, radius::SM))?;
        clip.SetSize(v2(r.w, r.h))?;
        holder.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let pixels = Rc::clone(&me.pixels);
        let drawing = Drawing::on(
            &cx.ui,
            cx.scale,
            &holder,
            (r.w, r.h),
            Box::new(move |dc, size| draw_pixels(dc, &pixels, (0.0, 0.0, size.Width, size.Height))),
        )?;
        let edge = Look::new(radius::SM, CLEAR, Some(cx.colour(LINE_SUBTLE)));
        cx.layer(&me.base.root, &cx.plate(edge, false)?)?;
        let knob = Knob::new(cx, &me.base.root)?;
        *me.shown.borrow_mut() = Some(Shown {
            drawing,
            clip,
            knob,
        });
        me.place_knob()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let r = me.base.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.clip.SetSize(v2(r.w, r.h))?;
            s.drawing.resize(&me.cx, (r.w, r.h))?;
        }
        me.place_knob()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let base = &self.0.base;
        map.insert(
            base.node,
            Interactive {
                draggable: true,
                ..base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if me.base.pointer(event, |_| Ok(()))? {
            if let Event::Press(_, false) = *event {
                me.grab.set(None);
            }
            return Ok(true);
        }
        match *event {
            Event::Down(n, p, _) if n == me.base.node => {
                me.grab.set(Some(p));
                me.point(p)?;
            }
            Event::Drag(n, (dx, dy)) if n == me.base.node => {
                if let Some((x, y)) = me.grab.get() {
                    me.point((x + dx, y + dy))?;
                }
            }
            Event::DragStart(n) | Event::Invoke(n, _) | Event::Focus(n, _) if n == me.base.node => {
            }
            Event::DragEnd(n, _) if n == me.base.node => me.grab.set(None),
            Event::Key(Some(n), chord) if n == me.base.node && chord.mods == Mods::NONE => {
                let Some(to) = keyed(me.at.get(), chord.key) else {
                    return Ok(false);
                };
                me.set(to, true)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let (x, y) = me.at.get();
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        a.value = Some((me.says.borrow())(x, y));
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.base.set_pin(pin).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_as_large_as_its_place_allows() {
        let room = Size::new(320.0, 200.0);
        assert_eq!(fitted((1920, 1080), room), Size::new(320.0, 180.0));
        assert_eq!(fitted((1080, 1920), room), Size::new(113.0, 200.0));
        // A small one is made larger: it is where the point is chosen.
        assert_eq!(fitted((16, 9), room), Size::new(320.0, 180.0));
        assert_eq!(fitted((0, 0), room), Size::new(200.0, 200.0));
    }

    #[test]
    fn the_keys_move_the_point_the_way_they_point() {
        let at = (0.5, 0.5);
        assert_eq!(keyed(at, Key::LEFT), Some((0.49, 0.5)));
        assert_eq!(keyed(at, Key::RIGHT), Some((0.51, 0.5)));
        assert_eq!(keyed(at, Key::UP), Some((0.5, 0.49)));
        assert_eq!(keyed(at, Key::PAGE_DOWN), Some((0.5, 0.6)));
        assert_eq!(keyed(at, Key::HOME), Some((0.0, 0.5)));
        assert_eq!(keyed(at, Key::END), Some((1.0, 0.5)));
        assert_eq!(keyed((0.995, 0.0), Key::RIGHT), Some((1.0, 0.0)));
        assert_eq!(keyed((1.0, 0.0), Key::UP), Some((1.0, 0.0)));
        assert_eq!(keyed(at, Key::SPACE), None);
    }
}
