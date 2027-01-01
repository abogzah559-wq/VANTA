//! What the island is drawn with: round pictures, filled media signs, a
//! clock of dots, a line that runs when it is too long, the track's place,
//! and the buttons of its pages.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use vanta_shell::icons::IconImage;
use vanta_ui::icon::{self, Icon};
use vanta_ui::input::{Event, Interactive, Key as Typed, Mods};
use vanta_ui::layout::{Direction, Kind, Leaf, NodeId, Props, Size, Tree};
use vanta_ui::motion::start_endless;
use vanta_ui::scene::Scene;
use vanta_ui::surface::d2d;
use vanta_ui::text::{Para, Style, Text, TextLayout};
use vanta_ui::tokens::{Color, TEXT_PRIMARY};
use vanta_ui::widgets::picture::{draw_pixels, draw_pixels_round, Pixels};
use vanta_ui::widgets::{Access, Base, Context, Drawing, Look, Plate, Range, Role, Widget, CLEAR};
use vanta_ui::window::Window;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory1, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1,
};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::tokens::island as t;

/// A picture as it is drawn.
pub type Image = Rc<Pixels>;

/// `image` as it is drawn.
pub fn image(image: &IconImage) -> Image {
    Rc::new(Pixels {
        width: image.width,
        height: image.height,
        bgra: image.bgra.clone(),
    })
}

/// A rectangle, its corners rounded `r`, filled with `colour`.
pub fn rounded(
    dc: &ID2D1DeviceContext,
    (x, y, w, h): (f32, f32, f32, f32),
    r: f32,
    colour: Color,
) -> Result<()> {
    // SAFETY: Direct2D calls on a context in BeginDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                radiusX: r,
                radiusY: r,
            },
            &brush,
        );
    }
    Ok(())
}

/// A circle line `stroke` wide round `(x, y)`, its middle `r` from it.
pub fn ring(
    dc: &ID2D1DeviceContext,
    (x, y): (f32, f32),
    r: f32,
    stroke: f32,
    colour: Color,
) -> Result<()> {
    // SAFETY: Direct2D calls on a context in BeginDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.DrawEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: x, Y: y },
                radiusX: r,
                radiusY: r,
            },
            &brush,
            stroke,
            None,
        );
    }
    Ok(())
}

/// A shape of straight sides through `points`, filled, its corners round by
/// half of `round`.
fn solid(dc: &ID2D1DeviceContext, points: &[(f32, f32)], round: f32, colour: Color) -> Result<()> {
    let at = |p: &(f32, f32)| Vector2 { X: p.0, Y: p.1 };
    let Some((first, rest)) = points.split_first() else {
        return Ok(());
    };
    // SAFETY: Direct2D calls on a context in BeginDraw; the path is closed
    // before it is drawn.
    unsafe {
        let factory: ID2D1Factory1 = dc.GetFactory()?.cast()?;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(at(first), D2D1_FIGURE_BEGIN_FILLED);
        for p in rest {
            sink.AddLine(at(p));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let style = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            },
            None,
        )?;
        let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.FillGeometry(&path, &brush, None);
        dc.DrawGeometry(&path, &brush, round, &style);
    }
    Ok(())
}

/// A sign on a media button. They look the same in both directions, as a
/// player's do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Play,
    Pause,
    Previous,
    Next,
}

/// `sign` filled with `colour`, `s` high, its middle at `(x, y)`.
pub fn sign(
    dc: &ID2D1DeviceContext,
    sign: Sign,
    (x, y): (f32, f32),
    s: f32,
    colour: Color,
) -> Result<()> {
    let round = s * 0.12;
    let h = s / 2.0 - round / 2.0;
    match sign {
        Sign::Play => {
            // Its weight is left of its middle: a little to the right.
            let (l, r) = (x - h * 0.72, x + h * 1.02);
            solid(dc, &[(l, y - h), (r, y), (l, y + h)], round, colour)
        }
        Sign::Pause => {
            let (w, gap) = (s * 0.30, s * 0.16);
            for left in [x - gap / 2.0 - w, x + gap / 2.0] {
                rounded(dc, (left, y - s / 2.0, w, s), s * 0.08, colour)?;
            }
            Ok(())
        }
        Sign::Previous | Sign::Next => {
            let way = if sign == Sign::Next { 1.0 } else { -1.0 };
            let (h, bar) = (h * 0.82, s * 0.13);
            let (from, to) = (x - way * h * 0.95, x + way * h * 0.75);
            solid(dc, &[(from, y - h), (to, y), (from, y + h)], round, colour)?;
            let at = to + way * bar * 1.4;
            rounded(
                dc,
                (at - bar / 2.0, y - h - round / 2.0, bar, 2.0 * h + round),
                bar / 2.0,
                colour,
            )
        }
    }
}

/// The digits of the clock of dots, five dots wide and seven high: a row a
/// number, its highest bit at the left.
const DIGITS: [[u8; 7]; 10] = [
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
];

/// The dots of `text` (digits and colons): column, row, lit or not, and how
/// many columns they take.
fn dots(text: &str) -> (Vec<(u32, u32, bool)>, u32) {
    let mut out = Vec::new();
    let mut at = 0;
    for c in text.chars() {
        let (rows, wide): ([u8; 7], u32) = match c.to_digit(10) {
            Some(d) => (DIGITS[d as usize], 5),
            None => ([0, 0, 1, 0, 1, 0, 0], 1),
        };
        for (row, bits) in rows.iter().enumerate() {
            for col in 0..wide {
                let lit = bits >> (wide - 1 - col) & 1 == 1;
                // A colon is its two dots alone.
                if lit || wide == 5 {
                    out.push((at + col, row as u32, lit));
                }
            }
        }
        at += wide + 1;
    }
    (out, at.saturating_sub(1))
}

/// How wide the clock of dots is for `text`, a dot every `pitch`.
pub fn dots_width(text: &str, pitch: f32) -> f32 {
    dots(text).1 as f32 * pitch
}

/// `text` as a clock of dots, its top left corner at `(x, y)`: lit dots in
/// `colour`, the others just seen.
pub fn draw_dots(
    dc: &ID2D1DeviceContext,
    text: &str,
    (x, y): (f32, f32),
    pitch: f32,
    colour: Color,
) -> Result<()> {
    // SAFETY: Direct2D calls on a context in BeginDraw.
    unsafe {
        let lit = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        let dark = dc.CreateSolidColorBrush(&d2d(colour.with_alpha(0.10)), None)?;
        let r = pitch * 0.40;
        for (col, row, on) in dots(text).0 {
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: x + (col as f32 + 0.5) * pitch,
                        Y: y + (row as f32 + 0.5) * pitch,
                    },
                    radiusX: r,
                    radiusY: r,
                },
                if on { &lit } else { &dark },
            );
        }
    }
    Ok(())
}

/// Someone's picture, round, its middle at `(x, y)`; the first letter of
/// their name until it has come.
pub fn face(
    dc: &ID2D1DeviceContext,
    text: &Text,
    picture: Option<&Image>,
    name: &str,
    (x, y): (f32, f32),
    r: f32,
) -> Result<()> {
    if let Some(p) = picture {
        return draw_pixels_round(dc, p, (x - r, y - r, 2.0 * r, 2.0 * r), r);
    }
    rounded(dc, (x - r, y - r, 2.0 * r, 2.0 * r), r, t::NO_PICTURE)?;
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let style = if r > 14.0 { Style::TITLE } else { Style::MICRO };
    let l = text.layout(
        &letter,
        style,
        Para::new(Direction::Ltr).single_line(),
        f32::INFINITY,
    )?;
    l.draw(
        dc,
        x - l.size().w / 2.0,
        y + l.cap_height() / 2.0 - l.baseline(),
        vanta_ui::tokens::WHITE,
    )
}

/// How many more there are ("+3"), in a circle like a face.
pub fn count(
    dc: &ID2D1DeviceContext,
    text: &Text,
    more: usize,
    (x, y): (f32, f32),
    r: f32,
) -> Result<()> {
    rounded(dc, (x - r, y - r, 2.0 * r, 2.0 * r), r, t::NO_PICTURE)?;
    let style = if r > 14.0 {
        Style::BODY_STRONG
    } else {
        Style::MICRO
    };
    let l = text.layout(
        &format!("+{more}"),
        style,
        Para::new(Direction::Ltr).single_line(),
        f32::INFINITY,
    )?;
    l.draw(
        dc,
        x - l.size().w / 2.0,
        y + l.cap_height() / 2.0 - l.baseline(),
        vanta_ui::tokens::WHITE,
    )
}

/// A note, for a track without artwork, `s` large round `(x, y)`.
pub fn note(dc: &ID2D1DeviceContext, (x, y): (f32, f32), s: f32, colour: Color) -> Result<()> {
    icon::draw(
        dc,
        Icon::EighthNotes,
        (x - s / 2.0, y - s / 2.0),
        s,
        colour,
        Direction::Ltr,
    )
}

/// Discord's mark (Simple Icons, CC0), white, `side` pixels square, this
/// much of it seen.
fn mark(side: u32, seen: u8) -> Option<Image> {
    thread_local! {
        static MADE: RefCell<HashMap<(u32, u8), Image>> = RefCell::default();
    }
    if let Some(made) = MADE.with(|m| m.borrow().get(&(side, seen)).cloned()) {
        return Some(made);
    }
    let drawn = crate::glyph_icon::draw_svg(DISCORD, Some([255, 255, 255]), side)?;
    let bgra = drawn
        .pixels()
        .flat_map(|p| {
            // White, so its colour times its alpha is its alpha.
            let a = (u16::from(p.0[3]) * u16::from(seen) / 255) as u8;
            [a, a, a, a]
        })
        .collect();
    let made: Image = Rc::new(Pixels {
        width: side,
        height: side,
        bgra,
    });
    MADE.with(|m| m.borrow_mut().insert((side, seen), Rc::clone(&made)));
    Some(made)
}

const DISCORD: &str = include_str!("../../fixtures/island/discord.svg");

/// Discord's mark, `s` DIPs square at `(x, y)`, `alpha` of it seen.
pub fn draw_mark(
    dc: &ID2D1DeviceContext,
    (x, y): (f32, f32),
    s: f32,
    scale: f32,
    alpha: f32,
) -> Result<()> {
    let seen = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    match mark((s * scale).round().max(1.0) as u32, seen) {
        Some(m) => draw_pixels(dc, &m, (x, y, s, s)),
        None => Ok(()),
    }
}

/// Discord's mark on its colour: a circle of `r` round `(x, y)`.
pub fn badge(dc: &ID2D1DeviceContext, (x, y): (f32, f32), r: f32, scale: f32) -> Result<()> {
    rounded(dc, (x - r, y - r, 2.0 * r, 2.0 * r), r, t::BLURPLE)?;
    let s = r * 1.15;
    draw_mark(dc, (x - s / 2.0, y - s / 2.0), s, scale, 1.0)
}

/// The main text's colour, this much of it (`t::SOFT`).
pub fn ink(cx: &Context, much: f32) -> Color {
    let c = cx.colour(TEXT_PRIMARY);
    c.with_alpha(c.a * much)
}

/// The colour a picture is most of, strong enough to tint with and dark
/// enough for white text; none for one without any.
pub fn colour_of(p: &Pixels) -> Option<Color> {
    // The pixels by their hue, the strong ones counting for more: a light
    // or a pale part, large as it is, is not what a picture is known by.
    const HUES: usize = 36;
    let mut all = [(0.0_f32, [0.0_f32; 3]); HUES];
    let step = (p.bgra.len() / 4 / 4096).max(1);
    for px in p.bgra.as_chunks::<4>().0.iter().step_by(step) {
        let [b, g, r, a] = *px;
        if a < 128 {
            continue;
        }
        let [r, g, b] = [r, g, b].map(f32::from);
        let (high, low) = (r.max(g).max(b), r.min(g).min(b));
        let wide = high - low;
        if wide < 1.0 {
            continue;
        }
        let hue = if high == r {
            (g - b) / wide
        } else if high == g {
            (b - r) / wide + 2.0
        } else {
            (r - g) / wide + 4.0
        };
        let weight = wide / high * (high / 255.0).sqrt() * wide / 255.0;
        let n = (hue.rem_euclid(6.0) / 6.0 * HUES as f32) as usize;
        let entry = &mut all[n.min(HUES - 1)];
        entry.0 += weight;
        for (sum, v) in entry.1.iter_mut().zip([r, g, b]) {
            *sum += v * weight;
        }
    }
    // A hue and those beside it are one colour.
    let (weight, sum) = (0..HUES)
        .map(|n| {
            (HUES - 2..=HUES + 2).fold((0.0, [0.0; 3]), |(w, s), k| {
                let (more, of) = all[(n + k) % HUES];
                (w + more, [0, 1, 2].map(|i| s[i] + of[i]))
            })
        })
        .max_by(|a: &(f32, [f32; 3]), b| a.0.total_cmp(&b.0))
        .filter(|(w, _)| *w > 0.0)?;
    let rgb = sum.map(|v| v / weight / 255.0);
    let light = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let k = (t::TINT_LIGHT / light.max(0.001)).min(1.0);
    Some(Color {
        r: rgb[0] * k,
        g: rgb[1] * k,
        b: rgb[2] * k,
        a: 1.0,
    })
}

/// A time as a player shows it ("3:07", "1:02:03").
pub fn clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A call's time ("00:07", "1:02:03").
pub fn call_clock(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        clock(d)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// How a part is drawn in its `w` by `h`.
pub type Paint = Rc<dyn Fn(&Context, &ID2D1DeviceContext, f32, f32) -> Result<()>>;

/// A drawn part of a page, read out by its name.
#[derive(Clone)]
pub struct Painted(Rc<PaintedInner>);

struct PaintedInner {
    base: Base,
    paint: Paint,
    drawing: RefCell<Option<Drawing>>,
    name: RefCell<String>,
}

impl Painted {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        (w, h): (f32, f32),
        paint: Paint,
    ) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), Props::default());
        Ok(Self(Rc::new(PaintedInner {
            base: Base::new(cx, node, 0.0)?,
            paint,
            drawing: RefCell::default(),
            name: RefCell::default(),
        })))
    }

    pub fn name(&self, name: &str) {
        name.clone_into(&mut self.0.name.borrow_mut());
    }

    pub fn repaint(&self) -> Result<()> {
        match self.0.drawing.borrow().as_ref() {
            Some(d) => d.repaint(),
            None => Ok(()),
        }
    }
}

impl Widget for Painted {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let cx = Rc::clone(&me.base.cx);
        let paint = Rc::clone(&me.paint);
        let drawing = Drawing::new(
            &me.base.cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| paint(&cx, dc, size.Width, size.Height)),
        )?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some(d) = me.drawing.borrow().as_ref() {
            d.resize(&me.base.cx, me.base.size())?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let name = self.0.name.borrow();
        if !name.is_empty() {
            out.push(Access::new(self.0.base.node, Role::Text, name.clone()));
        }
    }
}

/// A line of text that runs when it is wider than its place, so all of it
/// is read: it stands a moment, goes by once round, and stands again. With
/// Windows' animations off it stands, cut with an ellipsis, and its tooltip
/// says it whole.
#[derive(Clone)]
pub struct Running(Rc<RunningInner>);

struct RunningInner {
    base: Base,
    style: Style,
    /// How much of the main text's colour it has.
    much: f32,
    text: RefCell<String>,
    /// What moves, and the drawing in it.
    shown: RefCell<Option<(ContainerVisual, Drawing)>>,
    runs: Cell<bool>,
    /// Nobody sees it: it stands.
    held: Cell<bool>,
}

/// The characters of a line that are shown: a surface has an end.
const LONGEST: usize = 200;

impl Running {
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        (w, h): (f32, f32),
        style: Style,
        much: f32,
    ) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), Props::default());
        Ok(Self(Rc::new(RunningInner {
            base: Base::new(cx, node, 0.0)?,
            style,
            much,
            text: RefCell::default(),
            shown: RefCell::default(),
            runs: Cell::new(false),
            held: Cell::new(false),
        })))
    }

    /// Stands while it is not seen (`on`), and runs again after.
    pub fn hold(&self, on: bool) -> Result<()> {
        if self.0.held.replace(on) == on {
            return Ok(());
        }
        // One that fits stands either way.
        if self.0.whole()? <= self.0.base.size().0 {
            return Ok(());
        }
        self.0.lay()
    }

    /// Whether it runs now (tests).
    pub fn runs(&self) -> bool {
        self.0.runs.get()
    }

    pub fn text(&self) -> String {
        self.0.text.borrow().clone()
    }

    pub fn set(&self, text: &str) -> Result<()> {
        let text = match text.char_indices().nth(LONGEST) {
            Some((end, _)) => &text[..end],
            None => text,
        };
        if *self.0.text.borrow() == text {
            return Ok(());
        }
        text.clone_into(&mut self.0.text.borrow_mut());
        self.0.lay()
    }
}

impl RunningInner {
    fn para(&self) -> Para {
        let text = self.text.borrow();
        Para::new(vanta_ui::text::content_direction(
            &text,
            self.base.cx.direction,
        ))
        .single_line()
    }

    fn layout(&self, width: f32) -> Result<Rc<TextLayout>> {
        self.base
            .cx
            .text
            .layout(&self.text.borrow(), self.style, self.para(), width)
    }

    /// How wide its text is, all of it.
    fn whole(&self) -> Result<f32> {
        Ok(self.layout(f32::INFINITY)?.size().w.ceil())
    }

    /// Takes its text: still, or running when it does not fit.
    fn lay(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some((moves, drawing)) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.base.cx;
        let (w, h) = self.base.size();
        let whole = self.whole()?;
        let runs = whole > w && !self.held.get() && !cx.motion().reduced();
        self.runs.set(runs);
        let offset = windows::core::HSTRING::from("Offset.X");
        moves.StopAnimation(&offset)?;
        moves.SetOffset(Vector3::default())?;
        if !runs {
            drawing.resize(cx, (w, h))?;
            return drawing.repaint();
        }
        // Twice, a gap between: the second is where the first was when it
        // has gone by.
        drawing.resize(cx, (2.0 * whole + t::RUN_GAP, h))?;
        drawing.repaint()?;
        let round = whole + t::RUN_GAP;
        let time = t::RUN_REST + round / t::RUN_SPEED;
        let rest = t::RUN_REST / time;
        // Text that reads right to left comes in from the left.
        let back = self.para().direction == Direction::Rtl;
        let keys = if back {
            let from = w - 2.0 * whole - t::RUN_GAP;
            [(0.0, from), (rest, from), (1.0, w - whole)]
        } else {
            [(0.0, 0.0), (rest, 0.0), (1.0, -round)]
        };
        let run = cx.motion().keyframes(time, &keys)?;
        run.SetIterationBehavior(windows::UI::Composition::AnimationIterationBehavior::Forever)?;
        start_endless(&moves.cast()?, "Offset.X", &run.cast()?)
    }

    fn paint(&self, dc: &ID2D1DeviceContext, w: f32) -> Result<()> {
        let cx = &self.base.cx;
        let colour = ink(cx, self.much);
        if !self.runs.get() {
            let l = self.layout(w.max(1.0))?;
            return l.draw(dc, 0.0, 0.0, colour);
        }
        let l = self.layout(f32::INFINITY)?;
        let whole = l.size().w.ceil();
        l.draw(dc, 0.0, 0.0, colour)?;
        l.draw(dc, whole + t::RUN_GAP, 0.0, colour)
    }
}

impl Widget for Running {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let c = me.base.cx.ui.compositor();
        // What passes its place is out of view.
        let frame = c.CreateContainerVisual()?;
        frame.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        frame.SetClip(&c.CreateInsetClip()?)?;
        me.base.root.Children()?.InsertAtTop(&frame)?;
        let moves = c.CreateContainerVisual()?;
        frame.Children()?.InsertAtTop(&moves)?;
        let weak = Rc::downgrade(me);
        let drawing = Drawing::new(
            &me.base.cx,
            &moves,
            me.base.size(),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => me.paint(dc, size.Width),
                None => Ok(()),
            }),
        )?;
        *me.shown.borrow_mut() = Some((moves, drawing));
        me.lay()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let before = self.0.base.size();
        self.0.base.place(tree)?;
        if self.0.base.size() == before {
            return Ok(());
        }
        self.0.lay()
    }

    fn access(&self, out: &mut Vec<Access>) {
        let text = self.0.text.borrow();
        if !text.is_empty() {
            out.push(Access::new(self.0.base.node, Role::Text, text.clone()));
        }
    }
}

/// A button of the island's: drawn by its page, on a round plate.
#[derive(Clone)]
pub struct Key(Rc<KeyInner>);

struct KeyInner {
    base: Base,
    paint: Paint,
    corner: f32,
    fill: Cell<Color>,
    name: RefCell<String>,
    /// Its name is not on it: its tooltip says it.
    tip: bool,
    shown: RefCell<Option<(Plate, Drawing)>>,
    on_invoke: RefCell<Option<Rc<dyn Fn()>>>,
}

impl Key {
    /// `tip`: it shows no words of its own, its tooltip says its name.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        (w, h): (f32, f32),
        name: &str,
        tip: bool,
        paint: Paint,
    ) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), Props::default());
        let corner = h / 2.0;
        Ok(Self(Rc::new(KeyInner {
            base: Base::control(cx, node, corner)?,
            paint,
            corner,
            fill: Cell::new(CLEAR),
            name: RefCell::new(name.to_owned()),
            tip,
            shown: RefCell::default(),
            on_invoke: RefCell::default(),
        })))
    }

    pub fn on_invoke(&self, f: impl Fn() + 'static) {
        *self.0.on_invoke.borrow_mut() = Some(Rc::new(f));
    }

    pub fn name(&self) -> String {
        self.0.name.borrow().clone()
    }

    pub fn set_name(&self, name: &str) {
        name.clone_into(&mut self.0.name.borrow_mut());
    }

    pub fn enabled(&self) -> bool {
        self.0.base.enabled()
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.repaint()?;
        }
        Ok(())
    }

    /// The plate under it is `colour` from now on.
    pub fn set_fill(&self, colour: Color) -> Result<()> {
        if self.0.fill.replace(colour) != colour {
            self.restyle()?;
        }
        Ok(())
    }

    pub fn repaint(&self) -> Result<()> {
        match self.0.shown.borrow().as_ref() {
            Some((_, d)) => d.repaint(),
            None => Ok(()),
        }
    }

    fn restyle(&self) -> Result<()> {
        let me = &self.0;
        if let Some((plate, _)) = me.shown.borrow().as_ref() {
            plate.set_look(&me.base.cx, me.look())?;
            plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

impl KeyInner {
    fn look(&self) -> Look {
        Look::new(self.corner, self.fill.get(), None).flat()
    }
}

impl Widget for Key {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let cx = Rc::clone(&me.base.cx);
        let plate = Plate::new(&cx, &me.base.root, me.look())?;
        let paint = Rc::clone(&me.paint);
        let weak = Rc::downgrade(me);
        let drawing = Drawing::new(
            &me.base.cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(_) => paint(&cx, dc, size.Width, size.Height),
                None => Ok(()),
            }),
        )?;
        *me.shown.borrow_mut() = Some((plate, drawing));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some((_, d)) = me.shown.borrow().as_ref() {
            d.resize(&me.base.cx, me.base.size())?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(self.0.base.node, self.0.base.interactive());
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| match me.shown.borrow().as_ref() {
            Some((plate, _)) => plate.hover(on, true),
            None => Ok(()),
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        if matches!(*event, Event::Invoke(n, _) if n == me.base.node) {
            let f = me.on_invoke.borrow().clone();
            if let Some(f) = f {
                f();
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let name = me.name.borrow().clone();
        let mut a = Access::new(me.base.node, Role::Button, name.clone());
        a.enabled = me.base.enabled();
        if me.tip {
            a.description = name;
        }
        out.push(a);
    }
}

/// The track's place: its time, a bar, its length. It runs left to right
/// in both directions, as a player's does. Taken by the pointer it says
/// where to go once it is let go; a key goes [`t::SEEK_STEP`] seconds.
#[derive(Clone)]
pub struct Seek(Rc<SeekInner>);

struct SeekInner {
    base: Base,
    name: String,
    /// The track's place and its length, seconds.
    at: Cell<(f64, f64)>,
    /// Where the pointer took hold of it, and where it holds it.
    grab: Cell<Option<(f32, f64)>>,
    drawing: RefCell<Option<Drawing>>,
    on_seek: RefCell<Option<OnSeek>>,
}

type OnSeek = Rc<dyn Fn(f64)>;

impl Seek {
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, (w, h): (f32, f32), name: &str) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), Props::default());
        let base = Base::new(cx, node, h / 2.0)?;
        base.without_shrink();
        Ok(Self(Rc::new(SeekInner {
            base,
            name: name.to_owned(),
            at: Cell::new((0.0, 0.0)),
            grab: Cell::new(None),
            drawing: RefCell::default(),
            on_seek: RefCell::default(),
        })))
    }

    /// `f` is told where to go, 0 to 1 of the track.
    pub fn on_seek(&self, f: impl Fn(f64) + 'static) {
        *self.0.on_seek.borrow_mut() = Some(Rc::new(f));
    }

    /// The track is at `at` of `length` seconds, and lets one seek or not.
    pub fn set(&self, at: f64, length: f64, seeks: bool) -> Result<()> {
        let now = (at.clamp(0.0, length.max(0.0)), length.max(0.0));
        let changed = self.0.at.replace(now) != now;
        let turned = self.0.base.set_enabled(seeks)?;
        if changed || turned {
            self.0.repaint()?;
        }
        Ok(())
    }

    /// Whether there is anything to show: a track that says its length.
    pub fn set_shown(&self, on: bool) -> Result<()> {
        self.0.base.root.SetIsVisible(on)
    }

    /// Where it stands, and the track's length, seconds.
    pub fn at(&self) -> (f64, f64) {
        self.0.at.get()
    }
}

impl SeekInner {
    /// The bar's start and width in its frame.
    fn bar(&self) -> (f32, f32) {
        let w = self.base.size().0;
        (t::SEEK_TIME, (w - 2.0 * t::SEEK_TIME).max(1.0))
    }

    /// Where it shows the track: held, where the pointer holds it.
    fn share(&self) -> f64 {
        if let Some((_, held)) = self.grab.get() {
            return held;
        }
        let (at, length) = self.at.get();
        if length > 0.0 {
            (at / length).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn share_at(&self, x: f32) -> f64 {
        let (start, w) = self.bar();
        let local = self.base.local((x, 0.0)).0;
        f64::from(((local - start) / w).clamp(0.0, 1.0))
    }

    fn go(&self, share: f64) {
        let (_, length) = self.at.get();
        self.at.set((share * length, length));
        let f = self.on_seek.borrow().clone();
        if let Some(f) = f {
            f(share);
        }
    }

    fn repaint(&self) -> Result<()> {
        match self.drawing.borrow().as_ref() {
            Some(d) => d.repaint(),
            None => Ok(()),
        }
    }

    fn times(&self) -> (String, String) {
        let (_, length) = self.at.get();
        let secs = |s: f64| std::time::Duration::from_secs_f64(s.max(0.0));
        (clock(secs(self.share() * length)), clock(secs(length)))
    }

    fn paint(&self, dc: &ID2D1DeviceContext, w: f32, h: f32) -> Result<()> {
        let cx = &self.base.cx;
        let (at, length) = self.times();
        let soft = ink(cx, t::SOFT);
        for (words, end) in [(at, false), (length, true)] {
            let l = cx.text.layout(
                &words,
                Style::CAPTION.number(),
                Para::new(Direction::Ltr).single_line(),
                f32::INFINITY,
            )?;
            let x = if end { w - l.size().w } else { 0.0 };
            l.draw(dc, x, h / 2.0 + l.cap_height() / 2.0 - l.baseline(), soft)?;
        }
        let (start, wide) = self.bar();
        let over = self.base.hovered() || self.grab.get().is_some();
        let high = if over { t::SEEK_BAR_OVER } else { t::SEEK_BAR };
        let top = (h - high) / 2.0;
        rounded(dc, (start, top, wide, high), high / 2.0, ink(cx, 0.22))?;
        let done = (wide * self.share() as f32).max(high);
        rounded(dc, (start, top, done, high), high / 2.0, ink(cx, 1.0))
    }
}

impl Widget for Seek {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        me.base.show(tree, scene)?;
        let weak = Rc::downgrade(me);
        let drawing = Drawing::new(
            &me.base.cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => me.paint(dc, size.Width, size.Height),
                None => Ok(()),
            }),
        )?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some(d) = me.drawing.borrow().as_ref() {
            d.resize(&me.base.cx, me.base.size())?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(
            self.0.base.node,
            Interactive {
                draggable: true,
                ..self.0.base.interactive()
            },
        );
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = me.base.node;
        let lets_go = || {
            if let Some((_, share)) = me.grab.take() {
                me.go(share);
            }
            me.repaint()
        };
        match *event {
            // Taken away from the pointer: nothing is sought.
            Event::DragEnd(n, true) if n == node => {
                me.grab.set(None);
                me.repaint()?;
            }
            Event::Press(n, false) | Event::DragEnd(n, false) if n == node => lets_go()?,
            _ if !me.base.enabled() => return Ok(false),
            Event::Hover(n, on) if n == node => {
                me.base.set_hovered(on);
                me.repaint()?;
            }
            Event::Press(n, true) | Event::DragStart(n) | Event::Invoke(n, _) if n == node => {}
            Event::Down(n, p, _) if n == node => {
                me.grab.set(Some((p.0, me.share_at(p.0))));
                me.repaint()?;
            }
            Event::Drag(n, (dx, _)) if n == node => {
                if let Some((x, _)) = me.grab.get() {
                    me.grab.set(Some((x, me.share_at(x + dx))));
                    me.repaint()?;
                }
            }
            Event::Key(Some(n), chord) if n == node && chord.mods == Mods::NONE => {
                let (at, length) = me.at.get();
                let to = match chord.key {
                    Typed::LEFT => at - t::SEEK_STEP,
                    Typed::RIGHT => at + t::SEEK_STEP,
                    _ => return Ok(false),
                };
                if length > 0.0 {
                    me.go((to / length).clamp(0.0, 1.0));
                    me.repaint()?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let (at, length) = me.at.get();
        let mut a = Access::new(me.base.node, Role::Slider, me.name.clone());
        a.enabled = me.base.enabled();
        a.range = Some(Range {
            min: 0.0,
            max: length,
            value: at,
            step: t::SEEK_STEP,
        });
        let (now, all) = me.times();
        a.value = Some(format!("{now} / {all}"));
        out.push(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn times_read_as_a_player_shows_them() {
        let s = Duration::from_secs;
        assert_eq!(clock(s(9)), "0:09");
        assert_eq!(clock(s(133)), "2:13");
        assert_eq!(clock(s(3723)), "1:02:03");
        assert_eq!(call_clock(s(1)), "00:01");
        assert_eq!(call_clock(s(3723)), "1:02:03");
    }

    #[test]
    fn the_clock_of_dots_holds_its_digits() {
        let (all, wide) = dots("00:01");
        // Four digits of five columns, a colon of one, a column between.
        assert_eq!(wide, 4 * 5 + 1 + 4);
        assert!(all.iter().all(|(c, r, _)| *c < wide && *r < 7));
        // A colon is two dots.
        let colon: Vec<_> = all.iter().filter(|(c, _, _)| *c == 12).collect();
        assert_eq!(colon.len(), 2);
        // Ten digits, no two alike.
        for (i, digit) in DIGITS.iter().enumerate() {
            assert!(!DIGITS[..i].contains(digit), "{i}");
        }
    }

    fn filled(parts: &[([u8; 4], usize)]) -> Pixels {
        let bgra: Vec<u8> = parts
            .iter()
            .flat_map(|(px, n)| std::iter::repeat_n(*px, *n).flatten())
            .collect();
        Pixels {
            width: (bgra.len() / 4) as u32,
            height: 1,
            bgra,
        }
    }

    #[test]
    fn a_picture_tints_with_its_strongest_colour() {
        // Mostly grey, some red: red.
        let c = colour_of(&filled(&[
            ([90, 90, 90, 255], 300),
            ([20, 20, 200, 255], 100),
        ]))
        .unwrap();
        assert!(c.r > 2.0 * c.g && c.r > 2.0 * c.b, "{c:?}");
        // A large pale part does not hide the colour round it, though that
        // one runs through many shades.
        let mut parts = vec![([184, 226, 255, 255], 400)];
        parts.extend((0..40_u8).map(|i| ([100 + i, 40 + i, 200 + i, 255], 10)));
        let c = colour_of(&filled(&parts)).unwrap();
        assert!(c.r > 1.5 * c.b && c.b > 1.2 * c.g, "{c:?}");
        // A bright one is darkened until white text reads on it.
        let c = colour_of(&filled(&[([0, 240, 255, 255], 50)])).unwrap();
        let light = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        assert!(light <= t::TINT_LIGHT + 0.001, "{c:?}");
        // Grey, or nothing at all: none.
        assert!(colour_of(&filled(&[([90, 90, 90, 255], 10)])).is_none());
        assert!(colour_of(&filled(&[([0, 0, 0, 0], 10)])).is_none());
    }
}
