//! [`RegionPicker`] (`05` C1: "drag-select with a dimmed overlay"): the
//! whole of a screen, dimmed but for the part chosen on it.
//!
//! A drag over the dimmed screen draws the region, a drag inside moves it,
//! its edges and corners change its size ([`crate::region`]). It is framed
//! in white edged dark, which shows on any picture (as the colour picker's
//! thumb), thicker at the corners and in the middle of each side, where a
//! hand takes hold of it; its size stands over its start corner. The frame
//! lies on the region's own outermost pixels, so it shows on a region as
//! large as the screen too.
//!
//! From the keyboard: the arrows move it a pixel, with Ctrl ten; with
//! Shift they move its far edges instead. The first arrow puts one in the
//! middle when there is none. Enter, Space or a double click takes it.
//! While the keyboard has it, the frame is in the accent. A screen is not
//! mirrored right to left, so nothing here is but the size's corner.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
};
use windows::UI::Composition::{CompositionStretch, ContainerVisual, SpriteVisual};

use super::layer::{GAP, MARGIN, SCRIM};
use super::{
    centred, line_height, pixel, rect, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin,
    Role, Widget,
};
use crate::input::{Cursor, Event, Interactive, Key, Mods};
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Rect, Size, Tree};
use crate::region::{dragged, grab_at, nudged, Bounds, Grab, Region};
use crate::scene::Scene;
use crate::surface::{d2d, ui_color, Surface};
use crate::text::Style;
use crate::tokens::{picker, radius, space, Color, BG_OVERLAY, LINE_STRONG, TEXT_PRIMARY};
use crate::window::Window;

/// How far from an edge the pointer still has hold of it, DIPs.
const REACH: f32 = 8.0;
/// The thick pieces of the frame: how thick, how far a corner's reach
/// along its sides, how long a side's.
const THICK: f32 = 3.0;
const ARM: f32 = 20.0;
const SIDE: f32 = 24.0;
/// The size's plate: its padding, and how far it is from the region.
const LABEL_PAD: (f32, f32) = (space::SCALE[2], space::SCALE[1]);
const LABEL_GAP: f32 = space::SCALE[2];

type SizeText = Rc<dyn Fn(i32, i32) -> String>;
type Says = Rc<dyn Fn(Region) -> String>;

/// A screen and the part of it chosen (see the module). Cloning gives
/// another handle to the same one.
#[derive(Clone)]
pub struct RegionPicker(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    base: Base,
    name: String,
    bounds: Bounds,
    region: Cell<Option<Region>>,
    held: Cell<Option<Held>>,
    dragging: Cell<bool>,
    /// What the pointer is over: its shape says so.
    over: Cell<Grab>,
    /// The press that is on is the second of a double click.
    twice: Cell<bool>,
    /// The keyboard has it.
    ringed: Cell<bool>,
    shown: RefCell<Option<Shown>>,
    size_text: RefCell<SizeText>,
    says: RefCell<Says>,
    on_change: Handler<Option<Region>>,
    on_hold: Handler<bool>,
    on_take: Handler<Region>,
}

/// A press: what it has hold of, where it was (the screen's pixels), and
/// the region then.
#[derive(Clone, Copy)]
struct Held {
    grab: Grab,
    from: (i32, i32),
    before: Option<Region>,
}

struct Shown {
    /// Over, under, left and right of the region.
    dim: [SpriteVisual; 4],
    frame: SpriteVisual,
    corners: Surface,
    /// As large as the region: holds the four of `sides`.
    holder: ContainerVisual,
    /// Top, bottom, left, right.
    sides: [SpriteVisual; 4],
    label: ContainerVisual,
    size: Drawing,
}

impl RegionPicker {
    /// Over a screen of `bounds` pixels, its node filling what it is in;
    /// named `name` for assistive technology.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, bounds: Bounds) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::ZERO)),
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        let base = Base::new(cx, node, 0.0)?;
        // What is under the pointer stays there.
        base.without_shrink();
        // The frame says that the keyboard has it.
        base.without_ring();
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            base,
            name: name.to_owned(),
            bounds,
            region: Cell::new(None),
            held: Cell::new(None),
            dragging: Cell::new(false),
            over: Cell::new(Grab::New),
            twice: Cell::new(false),
            ringed: Cell::new(false),
            shown: RefCell::default(),
            size_text: RefCell::new(Rc::new(|w, h| format!("{w} × {h}"))),
            says: RefCell::new(Rc::new(|r| format!("{} × {}, {}, {}", r.w, r.h, r.x, r.y))),
            on_change: Handler::default(),
            on_hold: Handler::default(),
            on_take: Handler::default(),
        })))
    }

    /// How its size is written, and what assistive technology reads for
    /// it.
    #[must_use]
    pub fn words(
        self,
        size: impl Fn(i32, i32) -> String + 'static,
        says: impl Fn(Region) -> String + 'static,
    ) -> Self {
        *self.0.size_text.borrow_mut() = Rc::new(size);
        *self.0.says.borrow_mut() = Rc::new(says);
        self
    }

    pub fn region(&self) -> Option<Region> {
        self.0.region.get()
    }

    /// What a bar of the size `bar` hangs from ([`super::layer::Place`]'s
    /// `Centred`), DIPs in the window (see [`hang`]).
    pub fn anchor(&self, bar: Size) -> Option<Rect> {
        let me = &self.0;
        let r = me.region.get()?;
        let k = me.cx.scale;
        let frame = me.base.frame();
        let r = (
            r.x as f32 / k,
            r.y as f32 / k,
            r.w as f32 / k,
            r.h as f32 / k,
        );
        let ((x, y), (w, _)) = me.label(r);
        let by = hang(r, (x, y, w), bar, me.base.size().1);
        Some(Rect::new(frame.x + by.x, frame.y + by.y, by.w, by.h))
    }

    /// Whether it is being dragged now.
    pub fn held(&self) -> bool {
        self.0.dragging.get()
    }

    /// Puts it there (the app's doing: not reported).
    pub fn put(&self, region: Option<Region>) -> Result<()> {
        let me = &self.0;
        me.set(region.and_then(|r| me.bounds.take(r)), false)
    }

    /// `f` is called with it after each of the user's changes.
    pub fn on_change(&self, f: impl Fn(Option<Region>) + 'static) {
        self.0.on_change.set(f);
    }

    /// `f` is called as a drag begins (`true`) and ends.
    pub fn on_hold(&self, f: impl Fn(bool) + 'static) {
        self.0.on_hold.set(f);
    }

    /// `f` is called with it when Enter, Space or a double click takes it.
    pub fn on_take(&self, f: impl Fn(Region) + 'static) {
        self.0.on_take.set(f);
    }
}

/// Where the region goes with a key; none: not one of its keys.
fn keyed(now: Option<Region>, key: Key, mods: Mods, bounds: Bounds) -> Option<Region> {
    if mods.alt {
        return None;
    }
    let step = if mods.ctrl { 10 } else { 1 };
    let by = match key {
        Key::LEFT => (-step, 0),
        Key::RIGHT => (step, 0),
        Key::UP => (0, -step),
        Key::DOWN => (0, step),
        _ => return None,
    };
    Some(match now {
        Some(r) => nudged(r, by, mods.shift, bounds),
        None => bounds.middle(),
    })
}

/// The pointer's shape for what it has hold of.
fn cursor(grab: Grab) -> Cursor {
    match grab {
        Grab::New => Cursor::Cross,
        Grab::Whole => Cursor::Move,
        Grab::Edge(_, 0) => Cursor::ResizeColumn,
        Grab::Edge(0, _) => Cursor::ResizeRow,
        Grab::Edge(h, v) if h == v => Cursor::ResizeFalling,
        Grab::Edge(..) => Cursor::ResizeRising,
    }
}

/// Where the size's plate of `(w, h)` goes for the region `r` on a screen
/// `(across, down)`, DIPs: over its start corner, or inside it where there
/// is no room over it, clear of the frame's corner.
fn label_at(
    r: (f32, f32, f32, f32),
    (w, h): (f32, f32),
    (across, down): (f32, f32),
    rtl: bool,
) -> (f32, f32) {
    let over = r.1 - LABEL_GAP - h >= LABEL_GAP;
    let inset = if over { 0.0 } else { THICK + LABEL_GAP };
    let x = if rtl {
        r.0 + r.2 - w - inset
    } else {
        r.0 + inset
    };
    let y = if over {
        r.1 - LABEL_GAP - h
    } else {
        r.1 + inset
    };
    // Never against the screen's edge.
    let inside = |v: f32, most: f32| v.clamp(LABEL_GAP, (most - LABEL_GAP).max(LABEL_GAP));
    (inside(x, across - w), inside(y, down - h))
}

/// What a bar of the size `bar` hangs from, under or over the middle of the
/// region `r` on a screen `down` high, DIPs: the region, with its size's
/// plate (`label`: x, y, width) where the bar would meet it, and as far
/// from both as the plate is from the region. Where there is no room under
/// it nor over it, the bar is inside, clear of the frame as the plate is.
fn hang(r: (f32, f32, f32, f32), label: (f32, f32, f32), bar: Size, down: f32) -> Rect {
    let x = r.0 + (r.2 - bar.w) / 2.0;
    let meets = label.0 < x + bar.w + LABEL_GAP && x < label.0 + label.2 + LABEL_GAP;
    let top = if meets { r.1.min(label.1) } else { r.1 };
    let end = r.1 + r.3;
    let need = LABEL_GAP + bar.h + MARGIN;
    if end + need > down && top < need {
        let y = end - THICK - LABEL_GAP - bar.h - GAP;
        return Rect::new(r.0, y, r.2, 0.0);
    }
    let more = LABEL_GAP - GAP;
    Rect::new(r.0, top - more, r.2, end - top + 2.0 * more)
}

/// How far from its corner the corners' surface is not stretched, pixels.
fn corner_inset(scale: f32) -> f32 {
    (ARM * scale).round() + 2.0
}

/// The frame's four corners and the line between them, on a surface whose
/// middle is stretched.
fn paint_corners(dc: &ID2D1DeviceContext, side: f32, colour: Color) -> Result<()> {
    let px = pixel(dc);
    let whole = |v: f32| (v / px).round().max(1.0) * px;
    let (thick, long, line) = (whole(THICK), whole(ARM), whole(1.0));
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw; what
    // is changed on it is put back.
    unsafe {
        // Each paint replaces what is under it: the dark edge is as dark
        // where two pieces of it meet.
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        for (colour, more) in [(picker::FRAME_EDGE, px), (colour, 0.0)] {
            let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
            let (thick, long, line) = (thick + more, long + more, line + more);
            let fill = |x: f32, y: f32, w: f32, h: f32| {
                dc.FillRectangle(&rect(x, y, w, h), &brush);
            };
            for far in [false, true] {
                let at = |v: f32| if far { side - v } else { 0.0 };
                fill(0.0, at(line), side, line);
                fill(at(line), 0.0, line, side);
                for end in [0.0, side - long] {
                    fill(end, at(thick), long, thick);
                    fill(at(thick), end, thick, long);
                }
            }
        }
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
    }
    Ok(())
}

impl Inner {
    fn set(&self, to: Option<Region>, report: bool) -> Result<()> {
        if self.region.replace(to) == to {
            return Ok(());
        }
        self.lay()?;
        if report {
            self.on_change.call(to);
        }
        Ok(())
    }

    /// A point of the window in the screen's pixels.
    fn pixels(&self, p: (f32, f32)) -> (i32, i32) {
        let (x, y) = self.base.local(p);
        let k = self.cx.scale;
        ((x * k).round() as i32, (y * k).round() as i32)
    }

    fn grab(&self, at: (i32, i32)) -> Grab {
        grab_at(
            self.region.get(),
            at,
            (REACH * self.cx.scale).round() as i32,
        )
    }

    /// The pointer is over something else now.
    fn point(&self, grab: Grab) {
        if cursor(self.over.replace(grab)) != cursor(grab) {
            self.cx.remap();
        }
    }

    /// The frame's colour.
    fn colour(&self) -> Color {
        if self.ringed.get() {
            self.cx.accent
        } else {
            picker::RING
        }
    }

    /// The frame in white or in the accent.
    fn ring(&self, on: bool) -> Result<()> {
        if self.ringed.replace(on) == on {
            return Ok(());
        }
        if let Some(s) = self.shown.borrow().as_ref() {
            s.corners.paint()?;
            let brush = self.cx.plate(self.side_look(), false)?;
            for side in &s.sides {
                side.SetBrush(&brush)?;
            }
        }
        Ok(())
    }

    fn side_look(&self) -> Look {
        Look::new(0.0, self.colour(), Some(picker::FRAME_EDGE)).flat()
    }

    fn text(&self) -> String {
        let r = self.region.get().unwrap_or(Region::new(0, 0, 0, 0));
        let f = Rc::clone(&self.size_text.borrow());
        f(r.w, r.h)
    }

    /// Where the size's plate goes for the region `r` (DIPs), and its
    /// size.
    fn label(&self, r: (f32, f32, f32, f32)) -> ((f32, f32), (f32, f32)) {
        let cx = &self.cx;
        let style = Style::CAPTION.number();
        let size = (
            cx.snap(cx.measure(&self.text(), style) + 2.0 * LABEL_PAD.0),
            cx.snap(line_height(cx, style) + 2.0 * LABEL_PAD.1),
        );
        let (x, y) = label_at(r, size, self.base.size(), cx.rtl());
        ((cx.snap(x), cx.snap(y)), size)
    }

    /// Everything where the region has it.
    fn lay(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let k = cx.scale;
        let (across, down) = self.base.size();
        let put = |v: &SpriteVisual, x: f32, y: f32, w: f32, h: f32| -> Result<()> {
            v.SetOffset(v3(x, y))?;
            v.SetSize(v2(w.max(0.0), h.max(0.0)))
        };
        let there = self.region.get();
        s.frame.SetIsVisible(there.is_some())?;
        s.holder.SetIsVisible(there.is_some())?;
        s.label.SetIsVisible(there.is_some())?;
        let [over, under, left, right] = &s.dim;
        let Some(r) = there else {
            put(over, 0.0, 0.0, across, down)?;
            for v in [under, left, right] {
                put(v, 0.0, 0.0, 0.0, 0.0)?;
            }
            return Ok(());
        };
        let (x, y) = (r.x as f32 / k, r.y as f32 / k);
        let (w, h) = (r.w as f32 / k, r.h as f32 / k);
        put(over, 0.0, 0.0, across, y)?;
        put(under, 0.0, y + h, across, down - y - h)?;
        put(left, 0.0, y, x, h)?;
        put(right, x + w, y, across - x - w, h)?;
        put(&s.frame, x, y, w, h)?;

        // A side's thick piece. Its dark edge on the outside is cut off, as
        // a corner has none there.
        s.holder.SetOffset(v3(x, y))?;
        s.holder.SetSize(v2(w, h))?;
        let px = 1.0 / k;
        let thick = (THICK * k).round() / k + 2.0 * px;
        let long = (SIDE * k).round() / k;
        // On a short side the corners are enough: with a piece between them
        // the frame would read as dashes.
        let room = 2.0 * (2.0 * ARM + SIDE);
        let (mx, my) = (cx.snap((w - long) / 2.0), cx.snap((h - long) / 2.0));
        let [top, bottom, start, end] = &s.sides;
        for (v, fits) in [(top, w), (bottom, w), (start, h), (end, h)] {
            v.SetIsVisible(fits >= room)?;
        }
        put(top, mx, -px, long, thick)?;
        put(bottom, mx, h + px - thick, long, thick)?;
        put(start, -px, my, thick, long)?;
        put(end, w + px - thick, my, thick, long)?;

        let ((lx, ly), size) = self.label((x, y, w, h));
        s.label.SetOffset(v3(lx, ly))?;
        s.label.SetSize(v2(size.0, size.1))?;
        s.size.resize(cx, size)?;
        s.size.repaint()
    }

    fn drag(&self, held: Held, by: (f32, f32)) -> Result<()> {
        let k = self.cx.scale;
        let to = (
            held.from.0 + (by.0 * k).round() as i32,
            held.from.1 + (by.1 * k).round() as i32,
        );
        let r = dragged(held.before, held.grab, held.from, to, self.bounds);
        self.set(Some(r), true)
    }
}

impl Widget for RegionPicker {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        me.base.show(tree, scene)?;
        let root = &me.base.root;
        let c = cx.ui.compositor();
        let dim = c.CreateColorBrushWithColor(ui_color(SCRIM))?.cast()?;
        let none = (0.0, 0.0);
        let dims = || cx.sprite(root, &dim, none);
        let dim = [dims()?, dims()?, dims()?, dims()?];

        let inset = corner_inset(cx.scale);
        let side = (2.0 * inset + 2.0) / cx.scale;
        let weak = Rc::downgrade(me);
        let corners = cx.ui.surfaces().create(
            WinSize {
                Width: side,
                Height: side,
            },
            cx.scale,
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => paint_corners(dc, size.Width, me.colour()),
                None => Ok(()),
            }),
        )?;
        corners.brush().SetStretch(CompositionStretch::Fill)?;
        let nine = c.CreateNineGridBrush()?;
        nine.SetSource(corners.brush())?;
        nine.SetInsets(inset)?;
        nine.SetInsetScales(1.0 / cx.scale)?;
        let frame = cx.sprite(root, &nine.cast()?, none)?;
        let brush = cx.plate(me.side_look(), false)?;
        let holder = c.CreateContainerVisual()?;
        holder.SetClip(&c.CreateInsetClip()?)?;
        root.Children()?.InsertAtTop(&holder)?;
        let piece = || cx.sprite(&holder, &brush, none);
        let sides = [piece()?, piece()?, piece()?, piece()?];

        let label = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&label)?;
        let look = Look::new(
            radius::SM,
            cx.colour(BG_OVERLAY),
            Some(cx.colour(LINE_STRONG)),
        );
        cx.layer(&label, &cx.plate(look, false)?)?;
        let weak = Rc::downgrade(me);
        let size = Drawing::new(
            cx,
            &label,
            none,
            Box::new(move |dc, size| {
                let Some(me) = weak.upgrade() else {
                    return Ok(());
                };
                let middle = (size.Width / 2.0, size.Height / 2.0);
                let style = Style::CAPTION.number();
                let colour = me.cx.colour(TEXT_PRIMARY);
                centred(&me.cx, dc, &me.text(), style, colour, middle)
            }),
        )?;
        *me.shown.borrow_mut() = Some(Shown {
            dim,
            frame,
            corners,
            holder,
            sides,
            label,
            size,
        });
        me.lay()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree)?;
        self.0.lay()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let base = &self.0.base;
        map.insert(
            base.node,
            Interactive {
                draggable: true,
                follows_pointer: true,
                cursor: cursor(self.0.over.get()),
                ..base.interactive()
            },
        );
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = me.base.node;
        if me.base.pointer(event, |_| Ok(()))? {
            return Ok(true);
        }
        match *event {
            Event::Pointer(n, p) if n == node => {
                if !me.dragging.get() {
                    me.point(me.grab(me.pixels(p)));
                }
            }
            Event::Down(n, p, count) if n == node => {
                let from = me.pixels(p);
                let grab = me.grab(from);
                me.held.set(Some(Held {
                    grab,
                    from,
                    before: me.region.get(),
                }));
                me.twice.set(count == 2 && grab == Grab::Whole);
                me.point(grab);
                me.ring(false)?;
            }
            Event::DragStart(n) if n == node => {
                me.twice.set(false);
                me.dragging.set(true);
                me.on_hold.call(true);
            }
            Event::Drag(n, by) if n == node => {
                if let Some(held) = me.held.get() {
                    me.drag(held, by)?;
                }
            }
            Event::DragEnd(n, cancelled) if n == node => {
                me.dragging.set(false);
                if let Some(held) = me.held.take().filter(|_| cancelled) {
                    me.set(held.before, true)?;
                }
                me.on_hold.call(false);
            }
            Event::Invoke(n, by) if n == node => {
                let taken = by != crate::input::By::Pointer || me.twice.replace(false);
                if let Some(r) = me.region.get().filter(|_| taken) {
                    me.on_take.call(r);
                }
            }
            Event::Focus(n, on) if n == node => me.ring(on && window.focus_shown())?,
            Event::Key(Some(n), chord) if n == node => {
                let Some(to) = keyed(me.region.get(), chord.key, chord.mods, me.bounds) else {
                    return Ok(false);
                };
                me.set(Some(to), true)?;
                me.ring(window.focus_shown())?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        let says = Rc::clone(&me.says.borrow());
        a.value = me.region.get().map(|r| says(r));
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.ring(pin == Some(Pin::Focus))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDS: Bounds = Bounds {
        w: 1920,
        h: 1080,
        least: 128,
    };
    const HERE: Region = Region::new(400, 300, 800, 450);

    #[test]
    fn the_keys_move_it_and_its_far_edges() {
        let key = |key, mods| keyed(Some(HERE), key, mods, BOUNDS);
        let ctrl = Mods {
            ctrl: true,
            ..Mods::NONE
        };
        let shift = Mods {
            shift: true,
            ..Mods::NONE
        };
        assert_eq!(
            key(Key::LEFT, Mods::NONE),
            Some(Region::new(399, 300, 800, 450))
        );
        assert_eq!(key(Key::DOWN, ctrl), Some(Region::new(400, 310, 800, 450)));
        assert_eq!(
            key(Key::RIGHT, shift),
            Some(Region::new(400, 300, 802, 450))
        );
        assert_eq!(key(Key::HOME, Mods::NONE), None);
        assert_eq!(
            keyed(None, Key::UP, Mods::NONE, BOUNDS),
            Some(BOUNDS.middle())
        );
    }

    #[test]
    fn the_pointer_says_what_a_drag_would_do() {
        assert_eq!(cursor(Grab::New), Cursor::Cross);
        assert_eq!(cursor(Grab::Whole), Cursor::Move);
        assert_eq!(cursor(Grab::Edge(-1, 0)), Cursor::ResizeColumn);
        assert_eq!(cursor(Grab::Edge(0, 1)), Cursor::ResizeRow);
        // The upper left and the lower right corner lie on one diagonal.
        assert_eq!(cursor(Grab::Edge(-1, -1)), Cursor::ResizeFalling);
        assert_eq!(cursor(Grab::Edge(1, 1)), Cursor::ResizeFalling);
        assert_eq!(cursor(Grab::Edge(1, -1)), Cursor::ResizeRising);
    }

    #[test]
    fn the_size_stands_over_the_start_corner_or_inside_it() {
        let screen = (1536.0, 864.0);
        let size = (80.0, 24.0);
        let r = (200.0, 100.0, 400.0, 300.0);
        assert_eq!(label_at(r, size, screen, false), (200.0, 68.0));
        assert_eq!(label_at(r, size, screen, true), (520.0, 68.0));
        // No room over it: inside, clear of the corner's thick piece.
        let r = (200.0, 10.0, 400.0, 300.0);
        assert_eq!(label_at(r, size, screen, false), (211.0, 21.0));
        assert_eq!(label_at(r, size, screen, true), (509.0, 21.0));
        // Never against the screen's edge: a narrow one at its right end.
        let r = (1486.0, 100.0, 50.0, 300.0);
        assert_eq!(label_at(r, size, screen, false), (1448.0, 68.0));
    }

    #[test]
    fn a_bar_is_as_far_from_the_region_as_its_size() {
        let bar = Size::new(200.0, 48.0);
        // Where the layer puts it: under what it hangs from, or over it.
        let under = |by: Rect| by.y + by.h + GAP;
        let over = |by: Rect| by.y - GAP - bar.h;
        let r = (200.0, 100.0, 400.0, 300.0);
        let by = hang(r, (200.0, 68.0, 80.0), bar, 864.0);
        assert_eq!(under(by), 408.0);
        assert_eq!((by.x, by.w), (200.0, 400.0));
        // At the bottom of the screen, over it: beside the size's plate
        // where there is room, over the plate where there is none.
        let r = (0.0, 700.0, 568.0, 164.0);
        let by = hang(r, (8.0, 668.0, 80.0), bar, 864.0);
        assert_eq!(over(by), 644.0);
        let r = (0.0, 700.0, 240.0, 164.0);
        let by = hang(r, (8.0, 668.0, 80.0), bar, 864.0);
        assert_eq!(over(by), 612.0);
        // The whole screen: inside, clear of the frame.
        let r = (0.0, 0.0, 1536.0, 864.0);
        let by = hang(r, (11.0, 11.0, 80.0), bar, 864.0);
        assert_eq!(under(by), 864.0 - 11.0 - 48.0);
    }
}
