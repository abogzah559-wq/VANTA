//! Charts (`02` §7): [`Sparkline`], [`LineChart`], [`BarMeter`] and
//! [`Gauge`]. 02 names them and gives no more; their marks follow the data
//! pages' reference (obsidianui.dev's dashboard) and Windows' Task Manager:
//!
//! - A line is [`LINE`] wide, round where it turns and at its ends, in the
//!   accent, over a wash of the accent at [`WASH`] down to the baseline;
//!   its last value is a dot [`DOT`] in radius, ringed with [`DOT_RING`] of
//!   the surface the chart is on.
//! - Time runs from the start edge: the newest value is at the end edge
//!   (right to left, at the left).
//! - A line chart's scale runs from 0 (or from the range the app gives) to
//!   a round number, in at most [`TICKS`] gridlines a step of 1, 2, 2.5 or 5
//!   times a power of ten apart. The gridlines are hairlines of
//!   `line.subtle`; their figures are `caption` in `text.secondary` beside
//!   the plot at the start edge, written as the app says. Under the plot
//!   the app may name its two ends ("60 s", "Now").
//! - A meter is a bar [`METER`] high, round at its ends, in its tone (the
//!   accent, unless the app says a value needs a warning); its track is the
//!   tone as `accent.soft` has the accent. A gauge is such a bar on
//!   [`GAUGE_SWEEP`] of a circle open at the bottom, filling clockwise
//!   (right to left, anticlockwise), with the app's figure and caption in
//!   its middle. A new value moves there with `m.move`; with reduced
//!   motion, at once.
//!
//! Charts take no input. Assistive technology sees a line as a group with
//! the app's description of it, and a meter or a gauge as a progress bar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{Interface, Result, HSTRING};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE,
    D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::UI::Composition::{
    CompositionBrush, CompositionEllipseGeometry, CompositionSpriteShape, CompositionStrokeCap,
    ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::status::Tone;
use super::{
    centred, line, line_height, pixel, rect, v2, v3, Access, Context, Drawing, Look, Range, Role,
    Widget,
};
use crate::layout::{Kind, Leaf, NodeId, Props, Size, Tree};
use crate::motion::{Animated, MOVE};
use crate::scene::Scene;
use crate::surface::{d2d, ui_color, Paint};
use crate::text::Style;
use crate::tokens::chart::{
    DOT, DOT_RING, GAUGE, GAUGE_STROKE, GAUGE_SWEEP, LINE, LINE_CHART, LINE_CHART_WIDTH, METER,
    METER_WIDTH, SPARKLINE, SPARKLINE_WIDTH, TICKS, TICK_GAP, WASH,
};
use crate::tokens::{
    Color, Token, BG_RAISED, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY,
};

/// A leaf `h` high, as wide as its place (`w` where nothing bounds it).
fn wide_leaf(tree: &mut Tree, w: f32, h: f32) -> NodeId {
    tree.add(
        Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
            Size::new(if space.w.is_finite() { space.w } else { w }, h)
        }))),
        Props::default(),
    )
}

// ---------------------------------------------------------------- Scale

/// The step between gridlines for a scale `span` wide with at most `most`
/// of them: 1, 2, 2.5 or 5 times a power of ten.
fn step(span: f64, most: usize) -> f64 {
    let raw = span / (most.max(2) - 1) as f64;
    let power = 10f64.powi(raw.log10().floor() as i32);
    let f = raw / power;
    let nice = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .find(|&n| n >= f - 1e-9)
        .unwrap_or(10.0);
    nice * power
}

/// The scale `values` are drawn on: its bottom, its top and the step
/// between its gridlines. The app's range is kept as it is; otherwise it
/// runs from 0 to the first gridline at or above the highest value. None
/// with neither a range nor a value.
fn scale(range: Option<(f64, f64)>, values: &[f64]) -> Option<(f64, f64, f64)> {
    if let Some((low, high)) = range {
        let span = if high > low { high - low } else { 1.0 };
        return Some((low, low + span, step(span, TICKS)));
    }
    let high = values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))?;
    let span = if high > 0.0 { high } else { 1.0 };
    let s = step(span, TICKS);
    Some((0.0, s * (span / s - 1e-9).ceil(), s))
}

/// The gridlines' values, from the bottom.
fn ticks(low: f64, high: f64, step: f64) -> Vec<f64> {
    let n = ((high - low) / step + 1e-9).floor() as usize;
    (0..=n).map(|i| low + step * i as f64).collect()
}

/// `v` with as many decimals as `step` needs (at most three).
fn figure(v: f64, step: f64) -> String {
    let decimals = (0..3)
        .find(|&d| {
            let scaled = step * 10f64.powi(d);
            (scaled - scaled.round()).abs() < 1e-6
        })
        .unwrap_or(3) as usize;
    format!("{v:.decimals$}")
}

// --------------------------------------------------------------- Series

/// How the app writes a value on a line chart's scale.
pub type Format = Box<dyn Fn(f64) -> String>;

/// The values a line shows, the newest last.
struct Series {
    values: RefCell<Vec<f64>>,
    /// How many values the width holds (none: those there are).
    capacity: Cell<Option<usize>>,
    /// The app's range of the scale.
    range: Cell<Option<(f64, f64)>>,
    /// The colour the last value's dot is ringed with.
    surface: Cell<Token>,
}

impl Series {
    fn new() -> Self {
        Self {
            values: RefCell::default(),
            capacity: Cell::new(None),
            range: Cell::new(None),
            surface: Cell::new(BG_RAISED),
        }
    }

    fn set(&self, values: &[f64]) {
        let keep = self
            .capacity
            .get()
            .map_or(values.len(), |c| c.min(values.len()));
        *self.values.borrow_mut() = values[values.len() - keep..].to_vec();
    }

    fn push(&self, v: f64) {
        let mut values = self.values.borrow_mut();
        values.push(v);
        if let Some(c) = self.capacity.get() {
            let extra = values.len().saturating_sub(c);
            values.drain(..extra);
        }
    }

    /// Where its values go in `plot` (left, top, right, bottom), from
    /// `low` at its bottom to `high` at its top.
    fn points(&self, cx: &Context, plot: [f32; 4], low: f64, high: f64) -> Vec<Vector2> {
        let values = self.values.borrow();
        let n = values.len();
        let slots = self.capacity.get().unwrap_or(n).max(2);
        let [left, top, right, bottom] = plot;
        let gap = (right - left) / (slots - 1) as f32;
        let span = if high > low { high - low } else { 1.0 };
        values
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let back = (n - 1 - i) as f32 * gap;
                let x = if cx.rtl() { left + back } else { right - back };
                let share = ((v - low) / span).clamp(0.0, 1.0) as f32;
                Vector2 {
                    X: x,
                    Y: bottom - share * (bottom - top),
                }
            })
            .collect()
    }
}

/// Draws a line through `points` over a wash down to `floor`, the last
/// point a dot ringed with `surface`.
fn draw_line(
    dc: &ID2D1DeviceContext,
    points: &[Vector2],
    floor: f32,
    colour: Color,
    surface: Color,
) -> Result<()> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Ok(());
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw; the
    // sinks are closed before their geometries are used.
    unsafe {
        let factory = dc.GetFactory()?;
        if points.len() > 1 {
            let wash = factory.CreatePathGeometry()?;
            let sink = wash.Open()?;
            sink.BeginFigure(
                Vector2 {
                    X: first.X,
                    Y: floor,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            sink.AddLines(points);
            sink.AddLine(Vector2 {
                X: last.X,
                Y: floor,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            let brush = dc.CreateSolidColorBrush(&d2d(colour.with_alpha(WASH)), None)?;
            dc.FillGeometry(&wash, &brush, None);

            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&points[1..]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            let round = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 4.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
            dc.DrawGeometry(&path, &brush, LINE, &round);
        }
        let dot = |r: f32| D2D1_ELLIPSE {
            point: *last,
            radiusX: r,
            radiusY: r,
        };
        let ring = dc.CreateSolidColorBrush(&d2d(surface), None)?;
        dc.FillEllipse(&dot(DOT + DOT_RING), &ring);
        let fill = dc.CreateSolidColorBrush(&d2d(colour), None)?;
        dc.FillEllipse(&dot(DOT), &fill);
    }
    Ok(())
}

/// What a line chart and a sparkline share: their node, visual, drawing
/// and description.
struct Plot {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    description: RefCell<String>,
    drawing: RefCell<Option<Drawing>>,
}

impl Plot {
    fn new(cx: &Rc<Context>, node: NodeId, name: &str) -> Result<Self> {
        Ok(Self {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            name: name.to_owned(),
            description: RefCell::default(),
            drawing: RefCell::default(),
        })
    }

    fn show(&self, tree: &Tree, scene: &mut Scene, paint: Paint) -> Result<()> {
        scene.show(tree, self.node, &self.root)?;
        let r = tree.frame(self.node);
        *self.drawing.borrow_mut() = Some(Drawing::new(&self.cx, &self.root, (r.w, r.h), paint)?);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.node);
        if let Some(d) = self.drawing.borrow().as_ref() {
            d.resize(&self.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn repaint(&self) -> Result<()> {
        if let Some(d) = self.drawing.borrow().as_ref() {
            d.repaint()?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let mut a = Access::new(self.node, Role::Group, self.name.clone());
        a.description = self.description.borrow().clone();
        out.push(a);
    }
}

// ------------------------------------------------------------- Sparkline

/// A sparkline (see the module): the shape of recent values, with no
/// scale, as wide as its place and [`SPARKLINE`] high. Its values span its
/// width, or [`Sparkline::capacity`] of them do.
#[derive(Clone)]
pub struct Sparkline(Rc<SparkInner>);

struct SparkInner {
    plot: Plot,
    series: Rc<Series>,
}

impl Sparkline {
    /// A sparkline named `name` (what it shows), for assistive technology.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str) -> Result<Self> {
        let node = wide_leaf(tree, SPARKLINE_WIDTH, SPARKLINE);
        Ok(Self(Rc::new(SparkInner {
            plot: Plot::new(cx, node, name)?,
            series: Rc::new(Series::new()),
        })))
    }

    /// Its width holds `n` values: newer ones push the oldest out.
    pub fn capacity(self, n: usize) -> Self {
        self.0.series.capacity.set(Some(n.max(2)));
        self
    }

    /// Draws its values from `low` to `high` (by default, from the lowest
    /// to the highest it has).
    pub fn range(self, low: f64, high: f64) -> Self {
        self.0.series.range.set(Some((low, high)));
        self
    }

    /// It is on `surface` (`bg.raised` by default): its last dot is ringed
    /// with it.
    pub fn on(self, surface: Token) -> Self {
        self.0.series.surface.set(surface);
        self
    }

    pub fn values(&self) -> Vec<f64> {
        self.0.series.values.borrow().clone()
    }

    pub fn set_values(&self, values: &[f64]) -> Result<()> {
        self.0.series.set(values);
        self.0.plot.repaint()
    }

    /// Adds the newest value.
    pub fn push(&self, value: f64) -> Result<()> {
        self.0.series.push(value);
        self.0.plot.repaint()
    }

    /// What assistive technology says of it (its latest value, say).
    pub fn set_description(&self, text: &str) {
        *self.0.plot.description.borrow_mut() = text.to_owned();
    }
}

/// Paints a sparkline `size` big.
fn paint_sparkline(
    cx: &Context,
    series: &Series,
    dc: &ID2D1DeviceContext,
    size: WinSize,
) -> Result<()> {
    let (w, h) = (size.Width, size.Height);
    let room = DOT + DOT_RING;
    let (low, high) = series.range.get().unwrap_or_else(|| {
        let values = series.values.borrow();
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if high > low {
            (low, high)
        } else {
            // All the same: across the middle.
            (low - 1.0, low + 1.0)
        }
    });
    let plot = if cx.rtl() {
        [room, room, w, h - room]
    } else {
        [0.0, room, w - room, h - room]
    };
    let points = series.points(cx, plot, low, high);
    draw_line(dc, &points, h, cx.accent, cx.colour(series.surface.get()))
}

impl Widget for Sparkline {
    fn node(&self) -> NodeId {
        self.0.plot.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.0.plot.cx);
        let series = Rc::clone(&self.0.series);
        self.0.plot.show(
            tree,
            scene,
            Box::new(move |dc, size| paint_sparkline(&cx, &series, dc, size)),
        )
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.plot.place(tree)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.0.plot.access(out);
    }
}

// ------------------------------------------------------------- LineChart

/// A line chart (see the module): values over time on a scale with
/// gridlines, as wide as its place and [`LINE_CHART`] high.
#[derive(Clone)]
pub struct LineChart(Rc<ChartInner>);

struct ChartInner {
    plot: Plot,
    chart: Rc<Chart>,
}

/// What a line chart's paint reads.
struct Chart {
    series: Series,
    /// The app's way of writing the scale's figures.
    format: RefCell<Option<Format>>,
    /// The names of the plot's two ends: the oldest's and the newest's.
    ends: RefCell<Option<(String, String)>>,
}

impl LineChart {
    /// A line chart named `name` (what it shows), for assistive technology.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str) -> Result<Self> {
        let node = wide_leaf(tree, LINE_CHART_WIDTH, LINE_CHART);
        Ok(Self(Rc::new(ChartInner {
            plot: Plot::new(cx, node, name)?,
            chart: Rc::new(Chart {
                series: Series::new(),
                format: RefCell::default(),
                ends: RefCell::default(),
            }),
        })))
    }

    /// It is `h` high.
    pub fn height(self, tree: &mut Tree, h: f32) -> Self {
        let node = self.0.plot.node;
        tree.set_kind(
            node,
            Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
                Size::new(
                    if space.w.is_finite() {
                        space.w
                    } else {
                        LINE_CHART_WIDTH
                    },
                    h,
                )
            }))),
        );
        self
    }

    /// Its width holds `n` values: newer ones push the oldest out.
    pub fn capacity(self, n: usize) -> Self {
        self.0.chart.series.capacity.set(Some(n.max(2)));
        self
    }

    /// Its scale runs from `low` to `high` (by default, from 0 to a round
    /// number at or above its highest value).
    pub fn range(self, low: f64, high: f64) -> Self {
        self.0.chart.series.range.set(Some((low, high)));
        self
    }

    /// It is on `surface` (`bg.raised` by default): its last dot is ringed
    /// with it.
    pub fn on(self, surface: Token) -> Self {
        self.0.chart.series.surface.set(surface);
        self
    }

    /// Writes the scale's figures with `format` (by default, the number
    /// with the decimals its step needs).
    pub fn format(self, format: impl Fn(f64) -> String + 'static) -> Self {
        *self.0.chart.format.borrow_mut() = Some(Box::new(format));
        self
    }

    /// Names the plot's two ends under it: the oldest value's and the
    /// newest's ("60 s", "Now").
    pub fn ends(self, oldest: &str, newest: &str) -> Self {
        *self.0.chart.ends.borrow_mut() = Some((oldest.to_owned(), newest.to_owned()));
        self
    }

    pub fn values(&self) -> Vec<f64> {
        self.0.chart.series.values.borrow().clone()
    }

    pub fn set_values(&self, values: &[f64]) -> Result<()> {
        self.0.chart.series.set(values);
        self.0.plot.repaint()
    }

    /// Adds the newest value.
    pub fn push(&self, value: f64) -> Result<()> {
        self.0.chart.series.push(value);
        self.0.plot.repaint()
    }

    /// The scale's gridlines, from the bottom, as it is now.
    pub fn gridlines(&self) -> Vec<f64> {
        let series = &self.0.chart.series;
        scale(series.range.get(), &series.values.borrow())
            .map_or_else(Vec::new, |(low, high, step)| ticks(low, high, step))
    }

    /// What assistive technology says of it (its latest value and its
    /// highest, say).
    pub fn set_description(&self, text: &str) {
        *self.0.plot.description.borrow_mut() = text.to_owned();
    }
}

/// Paints a line chart `size` big.
fn paint_chart(cx: &Context, chart: &Chart, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
    let (w, h) = (size.Width, size.Height);
    let series = &chart.series;
    let caption = Style::CAPTION.number();
    let cap = line_height(cx, caption);
    let px = pixel(dc);
    let snap = |v: f32| (v / px).round() * px;
    let figures = cx.colour(TEXT_SECONDARY);
    let bounds = scale(series.range.get(), &series.values.borrow());
    let marks: Vec<(f64, String)> = bounds.map_or_else(Vec::new, |(low, high, step)| {
        let format = chart.format.borrow();
        ticks(low, high, step)
            .into_iter()
            .map(|v| {
                let text = match format.as_ref() {
                    Some(f) => f(v),
                    None => figure(v, step),
                };
                (v, text)
            })
            .collect()
    });
    let measure = |text: &str| -> Result<f32> {
        Ok(cx
            .text
            .measure(text, caption, cx.para().single_line(), f32::INFINITY)?
            .w
            .ceil())
    };
    let mut widest: f32 = 0.0;
    for (_, text) in &marks {
        widest = widest.max(measure(text)?);
    }
    let gutter = if marks.is_empty() {
        0.0
    } else {
        widest + TICK_GAP
    };
    let ends = chart.ends.borrow();
    let top = cap / 2.0;
    let bottom = if ends.is_some() {
        h - cap - TICK_GAP / 2.0
    } else {
        h - cap / 2.0
    };
    let room = DOT + DOT_RING;
    // From the start edge: the figures, then the plot, then room for the
    // last dot.
    let (left, right) = if cx.rtl() {
        (room, w - gutter)
    } else {
        (gutter, w - room)
    };
    let (low, high) = bounds.map_or((0.0, 1.0), |(low, high, _)| (low, high));
    let y = |v: f64| {
        let share = if high > low {
            ((v - low) / (high - low)) as f32
        } else {
            0.0
        };
        bottom - share.clamp(0.0, 1.0) * (bottom - top)
    };
    // SAFETY: drawing calls on a context between BeginDraw and EndDraw.
    let grid = unsafe { dc.CreateSolidColorBrush(&d2d(cx.colour(LINE_SUBTLE)), None)? };
    let gridline = |at: f32| {
        let at = snap(at);
        // SAFETY: as above.
        unsafe { dc.FillRectangle(&rect(left, at - px / 2.0, right - left, px), &grid) };
    };
    if marks.is_empty() {
        gridline(bottom);
    }
    for (v, text) in &marks {
        let at = y(*v);
        gridline(at);
        let tw = measure(text)?;
        line(
            cx,
            dc,
            text,
            caption,
            figures,
            gutter - TICK_GAP - tw,
            at,
            tw,
            w,
        )?;
    }
    if let Some((oldest, newest)) = ends.as_ref() {
        let mid = h - cap / 2.0;
        let span = w - gutter - room;
        line(cx, dc, oldest, caption, figures, gutter, mid, span, w)?;
        let tw = measure(newest)?;
        line(cx, dc, newest, caption, figures, w - room - tw, mid, tw, w)?;
    }
    let points = series.points(cx, [left, top, right, bottom], low, high);
    draw_line(
        dc,
        &points,
        bottom,
        cx.accent,
        cx.colour(series.surface.get()),
    )
}

impl Widget for LineChart {
    fn node(&self) -> NodeId {
        self.0.plot.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let cx = Rc::clone(&self.0.plot.cx);
        let chart = Rc::clone(&self.0.chart);
        self.0.plot.show(
            tree,
            scene,
            Box::new(move |dc, size| paint_chart(&cx, &chart, dc, size)),
        )
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.plot.place(tree)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.0.plot.access(out);
    }
}

// -------------------------------------------------------------- BarMeter

/// A meter (see the module): a share of a whole (0 to 1), as wide as its
/// place and [`METER`] high.
#[derive(Clone)]
pub struct BarMeter(Rc<MeterInner>);

struct MeterInner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    value: Cell<f64>,
    tone: Cell<Tone>,
    /// What assistive technology hears as its value (by default, the
    /// share as a percentage).
    text: RefCell<Option<String>>,
    shown: RefCell<Option<MeterShown>>,
}

struct MeterShown {
    track: SpriteVisual,
    fill: SpriteVisual,
    moves: Animated,
    width: Cell<f32>,
}

impl BarMeter {
    /// A meter named `name` (what it measures), showing `value` (0 to 1).
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, value: f64) -> Result<Self> {
        let node = wide_leaf(tree, METER_WIDTH, METER);
        Ok(Self(Rc::new(MeterInner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            name: name.to_owned(),
            value: Cell::new(value.clamp(0.0, 1.0)),
            tone: Cell::new(Tone::Accent),
            text: RefCell::default(),
            shown: RefCell::default(),
        })))
    }

    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Shows `value` (0 to 1), moving there with `m.move`.
    pub fn set_value(&self, value: f64) -> Result<()> {
        self.0.value.set(value.clamp(0.0, 1.0));
        self.0.fill(true)
    }

    pub fn tone(&self) -> Tone {
        self.0.tone.get()
    }

    /// Shows it in `tone` (the accent, or a status when its value needs
    /// one).
    pub fn set_tone(&self, tone: Tone) -> Result<()> {
        if self.0.tone.replace(tone) == tone {
            return Ok(());
        }
        self.0.paint()
    }

    /// What assistive technology hears as its value ("310 of 500 GB").
    pub fn set_text(&self, text: &str) {
        *self.0.text.borrow_mut() = Some(text.to_owned());
    }

    /// Where its fill ends, from the start edge, DIPs (where it is going).
    pub fn filled(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map_or(0.0, |s| s.moves.target(crate::motion::Prop::Size)[0])
    }
}

impl MeterInner {
    /// The track's and the fill's plates in its tone.
    fn brushes(&self) -> Result<(CompositionBrush, CompositionBrush)> {
        let cx = &self.cx;
        let tone = self.tone.get();
        let colour = tone.colour(cx).unwrap_or(cx.colour(TEXT_TERTIARY));
        let pill = |c| cx.plate(Look::new(METER / 2.0, c, None).flat(), false);
        Ok((pill(tone.fill(cx))?, pill(colour)?))
    }

    fn paint(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let (track, fill) = self.brushes()?;
        s.track.SetBrush(&track)?;
        s.fill.SetBrush(&fill)
    }

    fn fill(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let w = s.width.get();
        let v = self.value.get() as f32;
        // Round at both ends once there is anything.
        let fw = if v > 0.0 { (w * v).max(METER) } else { 0.0 };
        let spring = (animate && !cx.motion().reduced()).then_some(MOVE);
        s.moves.size(v2(fw, METER), spring)?;
        s.moves.offset(v3(cx.x(0.0, fw, w), 0.0), spring)
    }
}

impl Widget for BarMeter {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        scene.show(tree, me.node, &me.root)?;
        let r = tree.frame(me.node);
        let (track_brush, fill_brush) = me.brushes()?;
        let track = cx.layer(&me.root, &track_brush)?;
        let fill = cx.sprite(&me.root, &fill_brush, (0.0, METER))?;
        *me.shown.borrow_mut() = Some(MeterShown {
            moves: Animated::new(cx.motion(), &fill.cast()?)?,
            track,
            fill,
            width: Cell::new(r.w),
        });
        me.fill(false)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.0.node);
        let resized = match self.0.shown.borrow().as_ref() {
            Some(s) => s.width.replace(r.w) != r.w,
            None => false,
        };
        if resized {
            self.0.fill(false)?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.node, Role::ProgressBar, me.name.clone());
        let v = me.value.get();
        a.range = Some(Range {
            min: 0.0,
            max: 1.0,
            value: v,
            step: 0.0,
        });
        a.value = Some(
            me.text
                .borrow()
                .clone()
                .unwrap_or_else(|| format!("{} %", (v * 100.0).round())),
        );
        out.push(a);
    }
}

// ----------------------------------------------------------------- Gauge

/// A gauge (see the module): a share of a whole (0 to 1) on an arc open at
/// the bottom, with the app's figure and caption in its middle.
#[derive(Clone)]
pub struct Gauge(Rc<GaugeInner>);

struct GaugeInner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    name: String,
    size: f32,
    value: Cell<f64>,
    tone: Cell<Tone>,
    /// Its figure and caption.
    words: Rc<RefCell<(String, String)>>,
    shown: RefCell<Option<GaugeShown>>,
}

struct GaugeShown {
    track: CompositionSpriteShape,
    arc_shape: CompositionSpriteShape,
    arc: CompositionEllipseGeometry,
    drawing: Drawing,
    _visual: ShapeVisual,
}

/// Turns a circle drawn from its top clockwise (as the compositor draws
/// one) about its middle `c`: mirrored first when `mirrored`, then turned
/// `degrees` clockwise.
fn turn(degrees: f32, mirrored: bool, c: f32) -> Matrix3x2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    if mirrored {
        Matrix3x2 {
            M11: -cos,
            M12: -sin,
            M21: -sin,
            M22: cos,
            M31: c + c * cos + c * sin,
            M32: c + c * sin - c * cos,
        }
    } else {
        Matrix3x2 {
            M11: cos,
            M12: sin,
            M21: -sin,
            M22: cos,
            M31: c - c * cos + c * sin,
            M32: c - c * sin - c * cos,
        }
    }
}

impl Gauge {
    /// A gauge named `name` (what it measures), showing `value` (0 to 1),
    /// [`GAUGE`] across.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, name: &str, value: f64) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(GAUGE, GAUGE))),
            Props::default(),
        );
        Ok(Self(Rc::new(GaugeInner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            name: name.to_owned(),
            size: GAUGE,
            value: Cell::new(value.clamp(0.0, 1.0)),
            tone: Cell::new(Tone::Accent),
            words: Rc::default(),
            shown: RefCell::default(),
        })))
    }

    pub fn value(&self) -> f64 {
        self.0.value.get()
    }

    /// Shows `value` (0 to 1), moving there with `m.move`.
    pub fn set_value(&self, value: f64) -> Result<()> {
        self.0.value.set(value.clamp(0.0, 1.0));
        self.0.fill(true)
    }

    pub fn tone(&self) -> Tone {
        self.0.tone.get()
    }

    /// Shows it in `tone` (the accent, or a status when its value needs
    /// one).
    pub fn set_tone(&self, tone: Tone) -> Result<()> {
        if self.0.tone.replace(tone) == tone {
            return Ok(());
        }
        self.0.paint()
    }

    /// The figure in its middle ("72 %") and the caption under it.
    pub fn set_text(&self, figure: &str, caption: &str) -> Result<()> {
        *self.0.words.borrow_mut() = (figure.to_owned(), caption.to_owned());
        if let Some(s) = self.0.shown.borrow().as_ref() {
            s.drawing.repaint()?;
        }
        Ok(())
    }

    /// How much of its arc is drawn (0 to 1 of the sweep), where it is
    /// going.
    pub fn drawn(&self) -> f32 {
        self.0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.arc.TrimEnd().ok())
            .map_or(0.0, |t| t / GAUGE_SWEEP)
    }
}

impl GaugeInner {
    /// The track and the arc in its tone.
    fn paint(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let c = cx.ui.compositor();
        let tone = self.tone.get();
        let colour = tone.colour(cx).unwrap_or(cx.colour(TEXT_TERTIARY));
        s.track
            .SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(tone.fill(cx)))?)?;
        s.arc_shape
            .SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)
    }

    fn fill(&self, animate: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let motion = self.cx.motion();
        let to = GAUGE_SWEEP * self.value.get() as f32;
        let trim = HSTRING::from("TrimEnd");
        if animate && !motion.reduced() {
            let spring = motion.spring(MOVE, None, to)?;
            let arc = s.arc.clone();
            return motion.batch(move || arc.StartAnimation(&trim, &spring), || {});
        }
        s.arc.StopAnimation(&trim)?;
        s.arc.SetTrimEnd(to)
    }
}

/// An arc of a circle `radius` about `c`, stroked `thickness` wide, round
/// at its ends, from the gauge's start, `trim` of the circle long.
fn gauge_arc(
    cx: &Context,
    c: f32,
    radius: f32,
    trim: f32,
) -> Result<(CompositionSpriteShape, CompositionEllipseGeometry)> {
    let compositor = cx.ui.compositor();
    let geometry = compositor.CreateEllipseGeometry()?;
    geometry.SetCenter(v2(c, c))?;
    geometry.SetRadius(v2(radius, radius))?;
    geometry.SetTrimEnd(trim)?;
    let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
    shape.SetStrokeThickness(GAUGE_STROKE)?;
    shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
    shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
    // From the bottom of its start side, over the top.
    let open = (1.0 - GAUGE_SWEEP) * 180.0;
    let rtl = cx.rtl();
    shape.SetTransformMatrix(turn(if rtl { 180.0 - open } else { 180.0 + open }, rtl, c))?;
    Ok((shape, geometry))
}

impl Widget for Gauge {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.node, &me.root)?;
        let size = me.size;
        let c = size / 2.0;
        let radius = (size - GAUGE_STROKE) / 2.0;
        let visual = cx.ui.compositor().CreateShapeVisual()?;
        visual.SetSize(v2(size, size))?;
        let (track, _) = gauge_arc(&cx, c, radius, GAUGE_SWEEP)?;
        let (arc_shape, arc) = gauge_arc(&cx, c, radius, 0.0)?;
        visual.Shapes()?.Append(&track)?;
        visual.Shapes()?.Append(&arc_shape)?;
        me.root.Children()?.InsertAtTop(&visual)?;
        let words = Rc::clone(&me.words);
        let paint_cx = Rc::clone(&cx);
        let drawing = Drawing::new(
            &cx,
            &me.root,
            (size, size),
            Box::new(move |dc, s| {
                let (figure, caption) = &*words.borrow();
                let big = Style::DISPLAY.number();
                let small = Style::CAPTION;
                let (bh, sh) = (line_height(&paint_cx, big), line_height(&paint_cx, small));
                let mid = s.Height / 2.0;
                centred(
                    &paint_cx,
                    dc,
                    figure,
                    big,
                    paint_cx.colour(TEXT_PRIMARY),
                    (s.Width / 2.0, mid),
                )?;
                if !caption.is_empty() {
                    centred(
                        &paint_cx,
                        dc,
                        caption,
                        small,
                        paint_cx.colour(TEXT_SECONDARY),
                        (s.Width / 2.0, mid + (bh + sh) / 2.0),
                    )?;
                }
                Ok(())
            }),
        )?;
        *me.shown.borrow_mut() = Some(GaugeShown {
            track,
            arc_shape,
            arc,
            drawing,
            _visual: visual,
        });
        me.paint()?;
        me.fill(false)
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.node, Role::ProgressBar, me.name.clone());
        let v = me.value.get();
        a.range = Some(Range {
            min: 0.0,
            max: 1.0,
            value: v,
            step: 0.0,
        });
        let (figure, caption) = &*me.words.borrow();
        a.value = Some(if figure.is_empty() {
            format!("{} %", (v * 100.0).round())
        } else {
            figure.clone()
        });
        a.description = caption.clone();
        out.push(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_end_on_round_numbers() {
        // Frame times up to 33 ms: 0, 10, 20, 30, 40.
        let (low, high, s) = scale(None, &[6.9, 12.0, 33.0]).unwrap();
        assert_eq!((low, high, s), (0.0, 40.0, 10.0));
        assert_eq!(ticks(low, high, s), [0.0, 10.0, 20.0, 30.0, 40.0]);
        // A top that is a gridline already stays.
        assert_eq!(scale(None, &[40.0]).unwrap(), (0.0, 40.0, 10.0));
        // Small values: steps of 0.25, written with two decimals.
        let (_, high, s) = scale(None, &[0.9]).unwrap();
        assert_eq!((high, s), (1.0, 0.25));
        assert_eq!(figure(0.5, s), "0.50");
        // The app's range is kept; percentages step by 25.
        let (low, high, s) = scale(Some((0.0, 100.0)), &[]).unwrap();
        assert_eq!(ticks(low, high, s), [0.0, 25.0, 50.0, 75.0, 100.0]);
        // Nothing to draw: no scale; all zero: 0 to 1.
        assert_eq!(scale(None, &[]), None);
        assert_eq!(scale(None, &[0.0, 0.0]).unwrap().1, 1.0);
        assert_eq!(figure(20.0, 10.0), "20");
        assert_eq!(figure(2.5, 2.5), "2.5");
    }

    #[test]
    fn a_series_keeps_its_newest_values() {
        let s = Series::new();
        s.capacity.set(Some(3));
        s.set(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(*s.values.borrow(), [2.0, 3.0, 4.0]);
        s.push(5.0);
        assert_eq!(*s.values.borrow(), [3.0, 4.0, 5.0]);
    }

    #[test]
    fn a_gauge_opens_at_the_bottom() {
        // Where the circle's top goes, and a point a quarter round from it.
        let at = |m: Matrix3x2, (x, y): (f32, f32)| {
            (x * m.M11 + y * m.M21 + m.M31, x * m.M12 + y * m.M22 + m.M32)
        };
        let (c, r) = (60.0, 50.0);
        let near = |(x, y): (f32, f32), (ex, ey): (f32, f32)| {
            (x - ex).abs() < 1e-3 && (y - ey).abs() < 1e-3
        };
        let d = r * std::f32::consts::FRAC_1_SQRT_2;
        let open = (1.0 - GAUGE_SWEEP) * 180.0;
        // Left to right: it starts at the bottom left and goes clockwise
        // (the right of the top goes up the left side).
        let ltr = turn(180.0 + open, false, c);
        assert!(near(at(ltr, (c, c - r)), (c - d, c + d)));
        assert!(near(at(ltr, (c + r, c)), (c - d, c - d)));
        // Right to left: from the bottom right, anticlockwise.
        let rtl = turn(180.0 - open, true, c);
        assert!(near(at(rtl, (c, c - r)), (c + d, c + d)));
        assert!(near(at(rtl, (c + r, c)), (c + d, c - d)));
        // Mirrored and not turned: the ring's mirror (`progress::from_top`).
        let m = turn(0.0, true, c);
        assert_eq!((m.M11, m.M31), (-1.0, 2.0 * c));
    }
}
