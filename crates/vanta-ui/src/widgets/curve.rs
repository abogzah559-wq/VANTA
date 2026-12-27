//! [`CurveEditor`] (`06` M5): a curve and the points that shape it, over
//! what it works on (an equaliser over the sound's spectrum).
//!
//! What it shows is the app's, as shares of its plot: the curve, the two
//! waves behind it (before and after it), the points and the gridlines'
//! figures. A point goes where it is dragged; one that has no height moves
//! across only. Pressing the plot chooses the point nearest; a double click
//! sets it back to the middle. From the keyboard: the arrows move the
//! chosen point a hundredth, with Page Up and Page Down a tenth up and
//! down; Tab leaves it. What it shows is a scale from low to high sound,
//! never mirrored: Left goes left.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ELLIPSE};
use windows::UI::Composition::CompositionRoundedRectangleGeometry;
use windows_numerics::Vector2;

use super::{
    centred, line_height, pixel, rect, v2, Access, Base, Context, Drawing, Handler, Look, Pin,
    Role, Widget,
};
use crate::input::{Event, Interactive, Key, Mods};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::scene::Scene;
use crate::surface::d2d;
use crate::text::Style;
use crate::tokens::chart::{LINE, LINE_CHART_WIDTH, WASH};
use crate::tokens::{
    radius, text_on, Color, BG_INSET, BG_RAISED, LINE_STRONG, LINE_SUBTLE, TEXT_PRIMARY,
    TEXT_TERTIARY,
};
use crate::window::Window;

/// A point's radius, and how far from its middle it is still taken.
const POINT: f32 = 12.0;
const REACH: f32 = 28.0;
/// How far a key moves a point.
const STEP: f32 = 0.01;

/// A point of the curve, as shares of the plot: across from the left, and
/// up from the bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    /// It shapes the curve now.
    pub on: bool,
    /// It moves up and down too.
    pub lifts: bool,
}

/// The gridlines: where, and the figure on each (none: a line alone).
#[derive(Debug, Clone, Default)]
pub struct Lines {
    pub across: Vec<(f32, String)>,
    pub up: Vec<(f32, String)>,
}

/// A curve with its points (see the module). Cloning gives another handle
/// to the same one.
#[derive(Clone)]
pub struct CurveEditor(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    base: Base,
    name: String,
    data: Rc<Data>,
    /// The point the keys move.
    chosen: Cell<usize>,
    /// Where the chosen point and the pointer were when it was taken.
    grab: Cell<Option<(f32, f32)>>,
    text: RefCell<String>,
    shown: RefCell<Option<Shown>>,
    on_move: Handler<(usize, f32, f32)>,
    on_pick: Handler<usize>,
    on_settle: Handler<()>,
}

struct Data {
    lines: Lines,
    waves: RefCell<[Vec<f32>; 2]>,
    curve: RefCell<Vec<f32>>,
    points: RefCell<Vec<Point>>,
    /// The chosen point, as the drawing has it.
    chosen: Cell<usize>,
}

struct Shown {
    clip: CompositionRoundedRectangleGeometry,
    ground: Drawing,
    waves: Drawing,
    front: Drawing,
}

/// The point of `points` a press at `(x, y)` takes, in a plot of `size`.
fn nearest(points: &[Point], (x, y): (f32, f32), (w, h): (f32, f32)) -> Option<usize> {
    let far = |p: &Point| (p.x * w - x).hypot((1.0 - p.y) * h - y);
    let all = points.iter().enumerate().map(|(i, p)| (i, far(p)));
    all.filter(|(_, d)| *d <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// How far a key moves a point, across and up.
fn keyed(key: Key) -> Option<(f32, f32)> {
    Some(match key {
        Key::LEFT => (-STEP, 0.0),
        Key::RIGHT => (STEP, 0.0),
        Key::UP => (0.0, STEP),
        Key::DOWN => (0.0, -STEP),
        Key::PAGE_UP => (0.0, 10.0 * STEP),
        Key::PAGE_DOWN => (0.0, -10.0 * STEP),
        _ => return None,
    })
}

impl CurveEditor {
    /// An editor `high` DIP and as wide as its place, named `name`.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        high: f32,
        lines: Lines,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
                let w = if space.w.is_finite() {
                    space.w
                } else {
                    LINE_CHART_WIDTH
                };
                Size::new(w, high)
            }))),
            Props::default(),
        );
        let base = Base::new(cx, node, radius::MD)?;
        // A drag moves a point: the plot stays under the pointer.
        base.without_shrink();
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            base,
            name: name.to_owned(),
            data: Rc::new(Data {
                lines,
                waves: RefCell::default(),
                curve: RefCell::default(),
                points: RefCell::default(),
                chosen: Cell::new(0),
            }),
            chosen: Cell::new(0),
            grab: Cell::new(None),
            text: RefCell::default(),
            shown: RefCell::default(),
            on_move: Handler::default(),
            on_pick: Handler::default(),
            on_settle: Handler::default(),
        })))
    }

    /// Shows the curve (its height at even steps across) and its points;
    /// `text` is what assistive technology reads of the chosen one.
    pub fn set(&self, curve: Vec<f32>, points: Vec<Point>, text: &str) -> Result<()> {
        let me = &self.0;
        text.clone_into(&mut me.text.borrow_mut());
        let same = *me.data.curve.borrow() == curve && *me.data.points.borrow() == points;
        if same {
            return Ok(());
        }
        *me.data.curve.borrow_mut() = curve;
        *me.data.points.borrow_mut() = points;
        me.repaint_front()
    }

    /// The waves behind it: what comes in, and what it makes of it, each at
    /// even steps across.
    pub fn set_waves(&self, before: &[f32], after: &[f32]) -> Result<()> {
        let me = &self.0;
        {
            let mut waves = me.data.waves.borrow_mut();
            if waves[0] == before && waves[1] == after {
                return Ok(());
            }
            *waves = [before.to_vec(), after.to_vec()];
        }
        match me.shown.borrow().as_ref() {
            Some(s) => s.waves.repaint(),
            None => Ok(()),
        }
    }

    pub fn chosen(&self) -> usize {
        self.0.chosen.get()
    }

    /// The app chooses a point (not reported).
    pub fn choose(&self, point: usize) -> Result<()> {
        self.0.choose(point, false)
    }

    /// `f` is called as the user moves a point: which one, and where to.
    pub fn on_move(&self, f: impl Fn((usize, f32, f32)) + 'static) {
        self.0.on_move.set(f);
    }

    /// `f` is called when the user chooses a point.
    pub fn on_pick(&self, f: impl Fn(usize) + 'static) {
        self.0.on_pick.set(f);
    }

    /// `f` is called when a point is let go of.
    pub fn on_settle(&self, f: impl Fn() + 'static) {
        self.0.on_settle.set(move |()| f());
    }
}

impl Inner {
    fn repaint_front(&self) -> Result<()> {
        match self.shown.borrow().as_ref() {
            Some(s) => s.front.repaint(),
            None => Ok(()),
        }
    }

    fn choose(&self, point: usize, report: bool) -> Result<()> {
        if self.chosen.replace(point) == point {
            return Ok(());
        }
        self.data.chosen.set(point);
        self.repaint_front()?;
        if report {
            self.on_pick.call(point);
        }
        Ok(())
    }

    /// The user moves the chosen point to `(x, y)`.
    fn go(&self, x: f32, y: f32) {
        let i = self.chosen.get();
        let Some(p) = self.data.points.borrow().get(i).copied() else {
            return;
        };
        let y = if p.lifts { y.clamp(0.0, 1.0) } else { p.y };
        let to = (x.clamp(0.0, 1.0), y);
        if to != (p.x, p.y) {
            self.on_move.call((i, to.0, to.1));
        }
    }
}

/// The curve through `heights`, at even steps across `(w, h)`.
fn through(heights: &[f32], (w, h): (f32, f32)) -> Vec<Vector2> {
    let last = heights.len().saturating_sub(1).max(1) as f32;
    heights
        .iter()
        .enumerate()
        .map(|(i, y)| Vector2 {
            X: i as f32 / last * w,
            Y: (1.0 - y.clamp(-0.2, 1.2)) * h,
        })
        .collect()
}

fn draw_path(
    dc: &ID2D1DeviceContext,
    points: &[Vector2],
    floor: Option<f32>,
    colour: Color,
    width: f32,
) -> Result<()> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Ok(());
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw; the
    // sink is closed before its geometry is used.
    unsafe {
        let path = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        if let Some(y) = floor {
            sink.BeginFigure(Vector2 { X: first.X, Y: y }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(points);
            sink.AddLine(Vector2 { X: last.X, Y: y });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            dc.FillGeometry(&path, &brush, None);
        } else {
            sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&points[1..]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            dc.DrawGeometry(&path, &brush, width, None);
        }
    }
    Ok(())
}

fn draw_ground(cx: &Context, dc: &ID2D1DeviceContext, lines: &Lines, w: f32, h: f32) -> Result<()> {
    let px = pixel(dc);
    let snap = |v: f32| (v / px).round() * px;
    let words = cx.colour(TEXT_TERTIARY);
    let half = line_height(cx, Style::CAPTION) / 2.0;
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    let brush = unsafe { dc.CreateSolidColorBrush(&d2d(cx.colour(LINE_SUBTLE)), None)? };
    for (at, text) in &lines.across {
        let x = snap(at * w);
        // SAFETY: as above.
        unsafe { dc.FillRectangle(&rect(x, 0.0, px, h), &brush) };
        let tw = cx.measure(text, Style::CAPTION);
        // At its line's right, over the bottom edge.
        if !text.is_empty() && x + 4.0 + tw < w {
            let at = (x + 4.0 + tw / 2.0, h - 2.0 - half);
            centred(cx, dc, text, Style::CAPTION, words, at)?;
        }
    }
    for (at, text) in &lines.up {
        let y = snap((1.0 - at) * h);
        // SAFETY: as above.
        unsafe { dc.FillRectangle(&rect(0.0, y, w, px), &brush) };
        if !text.is_empty() {
            let tw = cx.measure(text, Style::CAPTION);
            // At the low end, where a sound is seldom shaped.
            let at = (6.0 + tw / 2.0, y - half);
            centred(cx, dc, text, Style::CAPTION, words, at)?;
        }
    }
    Ok(())
}

fn draw_front(cx: &Context, dc: &ID2D1DeviceContext, data: &Data, w: f32, h: f32) -> Result<()> {
    let curve = through(&data.curve.borrow(), (w, h));
    draw_path(dc, &curve, None, cx.accent, LINE)?;
    let chosen = data.chosen.get();
    let points = data.points.borrow();
    // The chosen one over the others.
    let others = (0..points.len()).filter(|i| *i != chosen);
    for i in others.chain((chosen < points.len()).then_some(chosen)) {
        let p = points[i];
        let at = Vector2 {
            X: (p.x * w).clamp(POINT + 1.0, (w - POINT - 1.0).max(POINT + 1.0)),
            Y: ((1.0 - p.y) * h).clamp(POINT + 1.0, (h - POINT - 1.0).max(POINT + 1.0)),
        };
        let (fill, edge, words) = if i == chosen {
            (cx.accent, cx.accent, text_on(cx.accent))
        } else if p.on {
            (cx.colour(BG_RAISED), cx.accent, cx.colour(TEXT_PRIMARY))
        } else {
            (
                cx.colour(BG_RAISED),
                cx.colour(LINE_STRONG),
                cx.colour(TEXT_TERTIARY),
            )
        };
        let round = |r: f32| D2D1_ELLIPSE {
            point: at,
            radiusX: r,
            radiusY: r,
        };
        // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
        unsafe {
            let under = dc.CreateSolidColorBrush(&d2d(cx.colour(BG_INSET)), None)?;
            dc.FillEllipse(&round(POINT), &under);
            let fill = dc.CreateSolidColorBrush(&d2d(fill), None)?;
            dc.FillEllipse(&round(POINT), &fill);
            let edge = dc.CreateSolidColorBrush(&d2d(edge), None)?;
            dc.DrawEllipse(&round(POINT - 0.75), &edge, 1.5, None);
        }
        let number = (i + 1).to_string();
        centred(cx, dc, &number, Style::CAPTION, words, (at.X, at.Y))?;
    }
    Ok(())
}

impl Widget for CurveEditor {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let r = me.base.show(tree, scene)?;
        let ground = Look::new(
            radius::MD,
            cx.colour(BG_INSET),
            Some(cx.colour(LINE_SUBTLE)),
        );
        cx.layer(&me.base.root, &cx.plate(ground.flat(), false)?)?;
        let holder = cx.container(&me.base.root)?;
        let c = cx.ui.compositor();
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(radius::MD, radius::MD))?;
        clip.SetSize(v2(r.w, r.h))?;
        holder.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let drawn = |paint: fn(&Context, &ID2D1DeviceContext, &Data, f32, f32) -> Result<()>| {
            let (cx, data) = (Rc::clone(cx), Rc::clone(&me.data));
            Drawing::on(
                &me.cx.ui,
                me.cx.scale,
                &holder,
                (r.w, r.h),
                Box::new(move |dc, size| paint(&cx, dc, &data, size.Width, size.Height)),
            )
        };
        let ground = drawn(|cx, dc, data, w, h| draw_ground(cx, dc, &data.lines, w, h))?;
        let waves = drawn(|cx, dc, data, w, h| {
            let waves = data.waves.borrow();
            let faint = cx.colour(TEXT_TERTIARY).with_alpha(2.0 * WASH);
            draw_path(dc, &through(&waves[0], (w, h)), Some(h), faint, 0.0)?;
            let after = cx.accent.with_alpha(2.0 * WASH);
            draw_path(dc, &through(&waves[1], (w, h)), Some(h), after, 0.0)
        })?;
        let front = drawn(draw_front)?;
        *me.shown.borrow_mut() = Some(Shown {
            clip,
            ground,
            waves,
            front,
        });
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let r = me.base.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.clip.SetSize(v2(r.w, r.h))?;
            for d in [&s.ground, &s.waves, &s.front] {
                d.resize(&me.cx, (r.w, r.h))?;
            }
        }
        Ok(())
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
        if !me.base.enabled() {
            return Ok(false);
        }
        if me.base.pointer(event, |_| Ok(()))? {
            if let Event::Press(_, false) = *event {
                me.grab.set(None);
            }
            return Ok(true);
        }
        let mine = |n: NodeId| n == me.base.node;
        match *event {
            Event::Down(n, p, clicks) if mine(n) => {
                let at = me.base.local(p);
                let found = nearest(&me.data.points.borrow(), at, me.base.size());
                if let Some(i) = found {
                    me.choose(i, true)?;
                    let point = me.data.points.borrow().get(i).copied();
                    me.grab.set(point.map(|p| (p.x, p.y)));
                    if let (2, Some(p)) = (clicks, point) {
                        me.go(p.x, 0.5);
                        me.on_settle.call(());
                    }
                }
            }
            Event::Drag(n, (dx, dy)) if mine(n) => {
                if let Some((x, y)) = me.grab.get() {
                    let (w, h) = me.base.size();
                    me.go(x + dx / w.max(1.0), y - dy / h.max(1.0));
                }
            }
            Event::DragStart(n) | Event::Invoke(n, _) | Event::Focus(n, _) if mine(n) => {}
            Event::DragEnd(n, _) if mine(n) => {
                if me.grab.take().is_some() {
                    me.on_settle.call(());
                }
            }
            Event::Key(Some(n), chord) if mine(n) && chord.mods == Mods::NONE => {
                let Some((dx, dy)) = keyed(chord.key) else {
                    return Ok(false);
                };
                let at = me.data.points.borrow().get(me.chosen.get()).copied();
                if let Some(p) = at {
                    me.go(p.x + dx, p.y + dy);
                    me.on_settle.call(());
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        a.enabled = me.base.enabled();
        a.value = Some(me.text.borrow().clone());
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.base.set_pin(pin).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(x: f32, y: f32) -> Point {
        Point {
            x,
            y,
            on: true,
            lifts: true,
        }
    }

    #[test]
    fn a_press_takes_the_nearest_point_within_reach() {
        let points = [point(0.2, 0.5), point(0.25, 0.5), point(0.8, 0.9)];
        let size = (400.0, 200.0);
        assert_eq!(nearest(&points, (84.0, 100.0), size), Some(0));
        assert_eq!(nearest(&points, (99.0, 104.0), size), Some(1));
        assert_eq!(nearest(&points, (320.0, 20.0), size), Some(2));
        assert_eq!(nearest(&points, (320.0, 120.0), size), None);
        assert_eq!(nearest(&[], (0.0, 0.0), size), None);
    }

    #[test]
    fn the_keys_move_the_point_the_way_they_point() {
        assert_eq!(keyed(Key::LEFT), Some((-STEP, 0.0)));
        assert_eq!(keyed(Key::UP), Some((0.0, STEP)));
        assert_eq!(keyed(Key::PAGE_DOWN), Some((0.0, -10.0 * STEP)));
        assert_eq!(keyed(Key::SPACE), None);
    }

    #[test]
    fn a_curve_goes_from_edge_to_edge() {
        let line = through(&[0.0, 0.5, 1.0], (100.0, 50.0));
        let line: Vec<(f32, f32)> = line.iter().map(|p| (p.X, p.Y)).collect();
        assert_eq!(line, [(0.0, 50.0), (50.0, 25.0), (100.0, 0.0)]);
        assert!(through(&[], (100.0, 50.0)).is_empty());
    }
}
