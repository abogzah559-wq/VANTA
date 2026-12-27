//! The player's timeline (`05` C8): small frames from all along the video,
//! the moments that were marked, and where it is. The frame under the
//! pointer shows larger over it, with its time. While a part is cut out, a
//! frame with two handles stands round the part, and the rest is dim.
//!
//! It is a slider, or three: the position, where the part begins and where
//! it ends, each with the keys a slider has. A video runs left to right in
//! Arabic too, as in Windows' own player.
//!
//! `#![allow(unsafe_code)]`: drawing with Direct2D (COM calls).
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use vanta_ui::input::{Event, Interactive, Key, Mods, Value as Set};
use vanta_ui::layout::{Align, Kind, Leaf, NodeId, Props, Size, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::surface::{d2d, ui_color, Paint};
use vanta_ui::text::{Style, TextAlign};
use vanta_ui::tokens::{
    radius, space, text_on, Color, Theme, BG_INSET, BG_OVERLAY, LINE_STRONG, LINE_SUBTLE,
    TEXT_PRIMARY,
};
use vanta_ui::widgets::picture::{draw_pixels_round, Pixels};
use vanta_ui::widgets::range::{keyed, snapped, tenth};
use vanta_ui::widgets::{
    Access, Base, Context, Drawing, Handler, Look, Pin, Range, Role, Widget, CLEAR,
};
use vanta_ui::window::Window;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows::UI::Composition::{
    CompositionRoundedRectangleGeometry, ContainerVisual, SpriteVisual,
};
use windows_numerics::{Vector2, Vector3};

use super::capture_shelf::length_words;
use crate::i18n::tr;

/// How high it is, and how wide a handle.
pub const HEIGHT: f32 = 56.0;
const HANDLE: f32 = 16.0;
/// The part's edge over and under it.
const EDGE: f32 = 3.0;
/// The line where the video is, and its dark edge.
const LINE: f32 = 2.0;
/// A marked moment: a dot on a line, both with a dark edge.
const MARK: f32 = 2.0;
const DOT: f32 = 4.0;
const DOT_AT: f32 = 10.0;
/// How dim what is not kept is.
const DIM: f32 = 0.6;
/// The larger frame over it, and how far over.
const CARD: (f32, f32) = (176.0, 99.0);
const CARD_FOOT: f32 = 24.0;
const CARD_GAP: f32 = space::SCALE[2];
/// A second, in the 100 ns the video is measured in.
pub const SECOND: i64 = 10_000_000;

/// What the pointer holds, or a key moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Position,
    From,
    Until,
}

const ALL: [Held; 3] = [Held::Position, Held::From, Held::Until];

/// What a move is told as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// The video is to be there now; `true`: the user is done moving.
    To(i64, bool),
    /// The part is from here until there.
    Part(i64, i64),
}

type FrameAt = Rc<dyn Fn(f32) -> Option<Rc<Pixels>>>;

#[derive(Clone)]
pub struct Timeline(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    bases: [Base; 3],
    /// How long the video is, 100 ns.
    long: i64,
    marks: Vec<i64>,
    /// The frame at a share of the way through.
    frame_at: FrameAt,
    at: Cell<i64>,
    part: Cell<Option<(i64, i64)>>,
    held: Cell<Option<(Held, f32)>>,
    on_moved: Handler<Moved>,
    shown: RefCell<Option<Shown>>,
}

struct Shown {
    strip: Drawing,
    clip: CompositionRoundedRectangleGeometry,
    /// What is before and after the part.
    dim: [SpriteVisual; 2],
    /// Its edge: over it, under it, and the two handles.
    edge: [SpriteVisual; 2],
    handles: [SpriteVisual; 2],
    /// The ring of a handle that has the focus.
    rings: [SpriteVisual; 2],
    line: ContainerVisual,
    card: ContainerVisual,
    pictured: Drawing,
    under: Rc<RefCell<Under>>,
}

/// What the card shows.
#[derive(Default)]
struct Under {
    frame: Option<Rc<Pixels>>,
    time: String,
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

fn black(a: f32) -> Color {
    Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a,
    }
}

/// The handles of a part of `long`, at least so far apart.
fn least(long: i64) -> i64 {
    (SECOND / 2).min(long)
}

impl Timeline {
    /// Of a video `long` (100 ns) with these marks; `frame_at` gives the
    /// frame at a share of the way through.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        long: i64,
        marks: &[i64],
        frame_at: FrameAt,
    ) -> Result<Self> {
        let fill = || Props::aligned(Align::Stretch, Align::Stretch);
        let node = tree.add(Kind::Overlay, Props::aligned(Align::Stretch, Align::Start));
        let mut base = || {
            let leaf = Kind::Leaf(Leaf::Fixed(Size::new(0.0, HEIGHT)));
            let n = tree.add(leaf, fill());
            tree.append(node, n);
            let base = Base::new(cx, n, radius::SM)?;
            base.without_shrink();
            Ok::<_, windows::core::Error>(base)
        };
        let bases = [base()?, base()?, base()?];
        for handle in &bases[1..] {
            handle.without_ring();
        }
        Ok(Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            bases,
            long: long.max(1),
            marks: marks.to_vec(),
            frame_at,
            at: Cell::new(0),
            part: Cell::new(None),
            held: Cell::new(None),
            on_moved: Handler::default(),
            shown: RefCell::default(),
        })))
    }

    pub fn on_moved(&self, f: impl Fn(Moved) + 'static) {
        self.0.on_moved.set(f);
    }

    /// Where the video is.
    pub fn set_at(&self, at: i64) -> Result<()> {
        self.0.at.set(at.clamp(0, self.0.long));
        self.0.arrange()
    }

    pub fn at(&self) -> i64 {
        self.0.at.get()
    }

    /// The part that is cut out; none: nothing is.
    pub fn part(&self) -> Option<(i64, i64)> {
        self.0.part.get()
    }

    /// Shows the handles round `part`, or takes them away.
    pub fn set_part(&self, part: Option<(i64, i64)>) -> Result<()> {
        self.0.part.set(part);
        self.0.cx.remap();
        self.0.arrange()
    }

    /// How far from its start the line and the two handles are, DIPs
    /// (tests).
    pub fn places(&self) -> Option<[f32; 3]> {
        let shown = self.0.shown.borrow();
        let s = shown.as_ref()?;
        let line = s.line.Offset().ok()?.X + 1.0 + LINE / 2.0;
        let from = s.handles[0].Offset().ok()?.X + HANDLE;
        Some([line, from, s.handles[1].Offset().ok()?.X])
    }

    /// Whether the frame under the pointer shows (tests).
    pub fn frame_shown(&self) -> bool {
        let shown = self.0.shown.borrow();
        shown
            .as_ref()
            .is_some_and(|s| s.card.IsVisible().unwrap_or_default())
    }

    /// The nodes of the position and of the two handles.
    pub fn nodes(&self) -> [NodeId; 3] {
        self.0.bases.each_ref().map(|b| b.node)
    }

    /// Another frame is made.
    pub fn repaint(&self) -> Result<()> {
        match self.0.shown.borrow().as_ref() {
            Some(s) => s.strip.repaint(),
            None => Ok(()),
        }
    }
}

impl Inner {
    fn width(&self) -> f32 {
        self.bases[0].size().0
    }

    /// The video lies between the handles' outer edges, so that a handle
    /// never leaves the timeline.
    fn x(&self, at: i64) -> f32 {
        let room = (self.width() - 2.0 * HANDLE).max(1.0);
        HANDLE + room * (at as f64 / self.long as f64) as f32
    }

    fn time(&self, x: f32) -> i64 {
        let room = (self.width() - 2.0 * HANDLE).max(1.0);
        let share = f64::from((x - HANDLE) / room).clamp(0.0, 1.0);
        (share * self.long as f64) as i64
    }

    /// What is at `x`: a handle, a little beside it too, or the position.
    fn under(&self, x: f32) -> Held {
        let Some((from, until)) = self.part.get() else {
            return Held::Position;
        };
        let reach = HANDLE + space::SCALE[1];
        let (a, b) = (self.x(from), self.x(until));
        if (a - reach..=a + space::SCALE[1]).contains(&x) {
            Held::From
        } else if (b - space::SCALE[1]..=b + reach).contains(&x) {
            Held::Until
        } else {
            Held::Position
        }
    }

    /// The values `held` may take, seconds, and the one it has.
    fn range(&self, held: Held) -> Range {
        let s = |t: i64| t as f64 / SECOND as f64;
        let (from, until) = self.part.get().unwrap_or((0, self.long));
        let least = least(self.long);
        let (min, max, value) = match held {
            Held::Position => (0, self.long, self.at.get()),
            Held::From => (0, until - least, from),
            Held::Until => (from + least, self.long, until),
        };
        Range {
            min: s(min),
            max: s(max),
            value: s(value),
            step: 0.0,
        }
    }

    /// Moves `held` to `seconds`; `done`: the user lets go of it.
    fn set(&self, held: Held, seconds: f64, done: bool) -> Result<()> {
        let to = (snapped(&self.range(held), seconds) * SECOND as f64).round() as i64;
        let moved = match (held, self.part.get()) {
            (Held::From, Some((_, until))) => {
                self.part.set(Some((to, until)));
                Moved::Part(to, until)
            }
            (Held::Until, Some((from, _))) => {
                self.part.set(Some((from, to)));
                Moved::Part(from, to)
            }
            _ => Moved::To(to, done),
        };
        // The picture at the handle shows, to see what is kept.
        self.at.set(to);
        self.arrange()?;
        self.on_moved.call(moved);
        if held != Held::Position {
            self.on_moved.call(Moved::To(to, done));
        }
        Ok(())
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let w = self.width();
        let at = self.cx.snap(self.x(self.at.get()));
        s.line.SetOffset(v3(at - LINE / 2.0 - 1.0, 0.0))?;
        let part = self.part.get();
        for v in s.dim.iter().chain(&s.edge).chain(&s.handles) {
            v.SetIsVisible(part.is_some())?;
        }
        let Some((from, until)) = part else {
            return Ok(());
        };
        let (a, b) = (self.cx.snap(self.x(from)), self.cx.snap(self.x(until)));
        s.dim[0].SetSize(v2((a - HANDLE).max(0.0), HEIGHT))?;
        s.dim[1].SetOffset(v3(b + HANDLE, 0.0))?;
        s.dim[1].SetSize(v2((w - b - HANDLE).max(0.0), HEIGHT))?;
        s.handles[0].SetOffset(v3(a - HANDLE, 0.0))?;
        s.handles[1].SetOffset(v3(b, 0.0))?;
        for (edge, y) in s.edge.iter().zip([0.0, HEIGHT - EDGE]) {
            edge.SetOffset(v3(a, y))?;
            edge.SetSize(v2((b - a).max(0.0), EDGE))?;
        }
        Ok(())
    }

    /// The frame at `x` over the timeline, or nothing.
    fn point(&self, x: Option<f32>) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let Some(x) = x else {
            return s.card.SetIsVisible(false);
        };
        let at = self.time(x);
        let frame = (self.frame_at)(at as f32 / self.long as f32);
        if frame.is_none() {
            return s.card.SetIsVisible(false);
        }
        *s.under.borrow_mut() = Under {
            frame,
            time: length_words((at / SECOND) as u64),
        };
        s.pictured.repaint()?;
        let left = (x - CARD.0 / 2.0).clamp(0.0, (self.width() - CARD.0).max(0.0));
        let high = CARD.1 + CARD_FOOT;
        s.card.SetOffset(v3(self.cx.snap(left), -high - CARD_GAP))?;
        s.card.SetIsVisible(true)
    }

    /// Where a key moves `held` to, seconds: an arrow by one, Page Up and
    /// Page Down by a tenth of the way.
    fn stepped(&self, held: Held, key: Key) -> Option<f64> {
        let r = self.range(held);
        let page = tenth(&r).max(1.0);
        match key {
            Key::UP | Key::RIGHT => Some(r.value + 1.0),
            Key::DOWN | Key::LEFT => Some(r.value - 1.0),
            _ => keyed(&r, r.value, key, false, page),
        }
    }

    /// Whether `held` can be reached now.
    fn there(&self, held: Held) -> bool {
        held == Held::Position || self.part.get().is_some()
    }

    fn held_of(&self, node: NodeId) -> Option<Held> {
        let i = self.bases.iter().position(|b| b.node == node)?;
        Some(ALL[i])
    }
}

/// The frames side by side, each filling its place, and the marks.
fn paint_strip(me: &Weak<Inner>) -> Paint {
    let me = me.clone();
    Box::new(move |dc, size| {
        let Some(me) = me.upgrade() else {
            return Ok(());
        };
        // So many as fit at their own shape, from those there are.
        let each = (size.Height * 16.0 / 9.0).max(1.0);
        let n = (size.Width / each).ceil().max(1.0);
        let each = size.Width / n;
        for i in 0..n as usize {
            let share = (i as f32 + 0.5) / n;
            // One that is not made yet leaves its place as it is.
            if let Some(frame) = (me.frame_at)(share) {
                let at = (i as f32 * each, 0.0, each, size.Height);
                draw_pixels_round(dc, &frame, at, 0.0)?;
            }
        }
        // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
        unsafe {
            for mark in &me.marks {
                let x = me.cx.snap(me.x(*mark));
                for (colour, more) in [(black(DIM), 1.0), (me.cx.accent, 0.0)] {
                    let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
                    let half = MARK / 2.0 + more;
                    let line = D2D_RECT_F {
                        left: x - half,
                        top: DOT_AT,
                        right: x + half,
                        bottom: size.Height,
                    };
                    dc.FillRectangle(&line, &brush);
                    let dot = D2D1_ELLIPSE {
                        point: v2(x, DOT_AT),
                        radiusX: DOT + more,
                        radiusY: DOT + more,
                    };
                    dc.FillEllipse(&dot, &brush);
                }
            }
        }
        Ok(())
    })
}

fn paint_card(cx: &Rc<Context>, under: &Rc<RefCell<Under>>) -> Paint {
    let (cx, under) = (Rc::clone(cx), Rc::clone(under));
    Box::new(move |dc, size| {
        let under = under.borrow();
        let inner = radius::MD - 1.0;
        if let Some(frame) = &under.frame {
            draw_pixels_round(dc, frame, (1.0, 1.0, size.Width - 2.0, CARD.1), inner)?;
        }
        let para = cx.para().align(TextAlign::Center);
        let time = cx
            .text
            .layout(&under.time, Style::CAPTION, para, size.Width)?;
        let y = CARD.1 + (CARD_FOOT - time.size().h) / 2.0;
        time.draw(dc, 0.0, y, cx.colour(TEXT_PRIMARY))
    })
}

impl Widget for Timeline {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        for b in &me.bases {
            b.show(tree, scene)?;
        }
        let root = &me.bases[0].root;
        let c = cx.ui.compositor();
        let (w, _) = me.bases[0].size();
        // What the frames lie in, its corners round.
        let well = cx.container(root)?;
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(radius::MD, radius::MD))?;
        clip.SetSize(v2(w, HEIGHT))?;
        well.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let look = Look::new(radius::MD, cx.colour(BG_INSET), None).flat();
        cx.layer(&well, &cx.plate(look, false)?)?;
        let strip = Drawing::new(cx, &well, (w, HEIGHT), paint_strip(&Rc::downgrade(me)))?;
        let solid = |colour: Color| c.CreateColorBrushWithColor(ui_color(colour));
        let sprite = |colour: Color, size: (f32, f32)| -> Result<SpriteVisual> {
            let s = c.CreateSpriteVisual()?;
            s.SetBrush(&solid(colour)?)?;
            s.SetSize(v2(size.0, size.1))?;
            well.Children()?.InsertAtTop(&s)?;
            Ok(s)
        };
        let dim = [
            sprite(black(DIM), (0.0, HEIGHT))?,
            sprite(black(DIM), (0.0, HEIGHT))?,
        ];
        let edge = Look::new(radius::MD, CLEAR, Some(cx.colour(LINE_SUBTLE))).flat();
        cx.layer(&well, &cx.plate(edge, false)?)?;
        let edge = [
            sprite(cx.accent, (0.0, EDGE))?,
            sprite(cx.accent, (0.0, EDGE))?,
        ];
        // The handles: the accent, a grip on each.
        let corners = [
            [radius::SM, 0.0, 0.0, radius::SM],
            [0.0, radius::SM, radius::SM, 0.0],
        ];
        let mut rings = Vec::new();
        let mut handles = Vec::new();
        for corners in corners {
            let look = Look::new(0.0, cx.accent, None).corners(corners).flat();
            let plate = cx.plate(look, false)?;
            let handle = cx.sprite(root, &plate, (HANDLE, HEIGHT))?;
            let grip = c.CreateSpriteVisual()?;
            grip.SetBrush(&solid(text_on(cx.accent))?)?;
            grip.SetSize(v2(LINE, HEIGHT / 3.0))?;
            grip.SetOffset(v3((HANDLE - LINE) / 2.0, HEIGHT / 3.0))?;
            handle.Children()?.InsertAtTop(&grip)?;
            let ring = Look::new(0.0, CLEAR, Some(cx.colour(TEXT_PRIMARY)));
            let ring = cx.plate(ring.corners(corners).flat(), false)?;
            let ring = cx.sprite(&handle.cast::<ContainerVisual>()?, &ring, (HANDLE, HEIGHT))?;
            ring.SetIsVisible(false)?;
            rings.push(ring);
            handles.push(handle);
        }
        // Where it is: a light line with a dark edge, over all of it.
        let line = c.CreateContainerVisual()?;
        for (colour, wide, x) in [
            (black(DIM), LINE + 2.0, 0.0),
            (TEXT_PRIMARY.get(Theme::Dark), LINE, 1.0),
        ] {
            let s = c.CreateSpriteVisual()?;
            s.SetBrush(&solid(colour)?)?;
            s.SetSize(v2(wide, HEIGHT))?;
            s.SetOffset(v3(x, 0.0))?;
            line.Children()?.InsertAtTop(&s)?;
        }
        root.Children()?.InsertAtTop(&line)?;
        let card = c.CreateContainerVisual()?;
        let size = (CARD.0, CARD.1 + CARD_FOOT);
        card.SetSize(v2(size.0, size.1))?;
        let line_strong = Some(cx.colour(LINE_STRONG));
        let look = Look::new(radius::MD, cx.colour(BG_OVERLAY), line_strong).flat();
        cx.layer(&card, &cx.plate(look, false)?)?;
        let under = Rc::new(RefCell::new(Under::default()));
        let pictured = Drawing::new(cx, &card, size, paint_card(cx, &under))?;
        card.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&card)?;
        let (Ok(handles), Ok(rings)) = (handles.try_into(), rings.try_into()) else {
            return Ok(());
        };
        *me.shown.borrow_mut() = Some(Shown {
            strip,
            clip,
            dim,
            edge,
            handles,
            rings,
            line,
            card,
            pictured,
            under,
        });
        me.arrange()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let before = me.width();
        for b in &me.bases {
            b.place(tree)?;
        }
        if me.width() != before {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.strip.resize(&me.cx, (me.width(), HEIGHT))?;
                s.clip.SetSize(v2(me.width(), HEIGHT))?;
            }
        }
        me.arrange()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        // The three lie over each other: a handle that isn't there takes
        // nothing.
        for (b, held) in me.bases.iter().zip(ALL) {
            if me.there(held) {
                map.insert(
                    b.node,
                    Interactive {
                        draggable: true,
                        follows_pointer: true,
                        ..b.interactive()
                    },
                );
            }
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = match *event {
            Event::Hover(n, _)
            | Event::Pointer(n, _)
            | Event::Press(n, _)
            | Event::Down(n, _, _)
            | Event::Drag(n, _)
            | Event::DragStart(n)
            | Event::DragEnd(n, _)
            | Event::Focus(n, _)
            | Event::Invoke(n, _)
            | Event::Key(Some(n), _)
            | Event::SetValue(n, _) => n,
            _ => return Ok(false),
        };
        let Some(own) = me.held_of(node) else {
            return Ok(false);
        };
        let seconds = |x: f32| me.time(x) as f64 / SECOND as f64;
        let let_go = || match me.held.take() {
            Some((held, _)) => me.set(held, me.range(held).value, true),
            None => Ok(()),
        };
        match *event {
            Event::Hover(_, false) => me.point(None)?,
            Event::Pointer(_, p) => me.point(Some(me.bases[0].local(p).0))?,
            Event::Down(_, p, _) => {
                let x = me.bases[0].local(p).0;
                let held = me.under(x);
                me.held.set(Some((held, x)));
                let i = ALL.iter().position(|h| *h == held).unwrap_or_default();
                window.focus(Some(me.bases[i].node), Some(false));
                // A handle is taken where it is; the position jumps.
                if held == Held::Position {
                    me.set(held, seconds(x), false)?;
                }
            }
            Event::Drag(_, (dx, _)) => {
                if let Some((held, x)) = me.held.get() {
                    me.set(held, seconds(x + dx), false)?;
                }
            }
            Event::Press(_, false) | Event::DragEnd(_, _) => let_go()?,
            Event::Focus(_, on) => {
                let i = ALL.iter().position(|h| *h == own).unwrap_or_default();
                if let (Some(s), true) = (me.shown.borrow().as_ref(), i > 0) {
                    s.rings[i - 1].SetIsVisible(on && window.focus_shown())?;
                }
            }
            Event::Key(_, chord) if chord.mods == Mods::NONE => {
                let Some(to) = me.stepped(own, chord.key) else {
                    return Ok(false);
                };
                me.set(own, to, true)?;
            }
            Event::SetValue(_, Set::Number(v)) => me.set(own, v, true)?,
            // Space on it plays and pauses: the window's.
            Event::Invoke(..) => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let names = ["Position", "Beginning of the part", "End of the part"];
        for ((b, held), name) in me.bases.iter().zip(ALL).zip(names) {
            if !me.there(held) {
                continue;
            }
            let r = me.range(held);
            let mut a = Access::new(b.node, Role::Slider, tr(name));
            a.range = Some(r);
            a.page = Some(tenth(&r).max(1.0));
            a.value = Some(length_words(r.value.max(0.0) as u64));
            out.push(a);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.bases[0].set_pin(pin).map(drop)
    }
}
