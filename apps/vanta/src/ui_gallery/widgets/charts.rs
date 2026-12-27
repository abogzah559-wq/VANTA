//! The Charts page (F1.9): stat tiles with sparklines, a line chart of
//! frame times, meters of drives and gauges of temperatures, and a sound's
//! level and tone curve (M5), all of made-up readings (the page says so);
//! "Next reading" moves them on a second.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_ui::layout::{
    Align, Grid, GridCell, Kind, Leaf, NodeId, Props, Size, Stack, Track, Tree,
};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::chart::{BarMeter, Gauge, LineChart, Sparkline};
use vanta_ui::widgets::curve::{CurveEditor, Lines, Point};
use vanta_ui::widgets::frame::Card;
use vanta_ui::widgets::level::LevelMeter;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::{line, line_height, Context, Drawing, Widget};
use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::{Builder, Item};
use crate::i18n::{tr, trf};

/// Readings a sparkline holds, and the line chart (a minute, one a
/// second).
const RECENT: usize = 24;
const MINUTE: usize = 60;
/// A temperature from which a gauge turns amber, °C.
const HOT: f64 = 90.0;

/// Reading `i` of a made-up wave about `mid`, the same each time.
fn wave(i: usize, mid: f64, swing: f64, seed: f64) -> f64 {
    let t = i as f64;
    mid + swing * (0.6 * (t * 0.55 + seed).sin() + 0.4 * (t * 1.7 + 2.0 * seed).sin())
}

/// Frame `i`'s time, ms: about 6.9, with a stutter now and then.
fn frame_time(i: usize) -> f64 {
    match (i % 23, i % 41) {
        (7, _) => 14.2,
        (_, 19) => 21.5,
        _ => wave(i, 6.9, 0.6, 0.4),
    }
}

/// What a tile shows: its readings and how its figure is written.
struct Metric {
    title: &'static str,
    reading: fn(usize) -> f64,
    figure: fn(f64) -> String,
}

fn metrics() -> [Metric; 4] {
    [
        Metric {
            title: tr("CPU load"),
            reading: |i| wave(i, 34.0, 12.0, 0.3),
            figure: |v| trf("{}%", &[&v.round()]),
        },
        Metric {
            title: tr("GPU load"),
            reading: |i| wave(i, 70.0, 14.0, 1.1),
            figure: |v| trf("{}%", &[&v.round()]),
        },
        Metric {
            title: tr("Memory used"),
            reading: |i| wave(i, 11.2, 0.6, 2.0),
            figure: |v| trf("{} GB", &[&format!("{v:.1}")]),
        },
        Metric {
            title: tr("Frame rate"),
            reading: |i| wave(i, 142.0, 8.0, 0.7),
            figure: |v| trf("{} FPS", &[&v.round()]),
        },
    ]
}

/// A temperature's figure ("86°C"; the glossary writes «86°»).
fn degrees(v: f64) -> String {
    trf("{}°C", &[&v.round()])
}

/// What is left on a drive, as Windows' Explorer says it under the
/// drive's bar: "190 GB free of 500 GB".
fn free_of(used: f64, total: f64) -> String {
    trf("{} free of {}", &[&size(total - used), &size(total)])
}

/// A size of `gb` gigabytes, in TB from 1000 GB as Explorer writes it
/// ("1.86 TB").
fn size(gb: f64) -> String {
    if gb < 1000.0 {
        return trf("{} GB", &[&gb]);
    }
    let tb = format!("{:.2}", gb / 1000.0);
    trf("{} TB", &[&tb.trim_end_matches('0').trim_end_matches('.')])
}

/// A tile's figure, which changes with each reading.
#[derive(Clone)]
pub(super) struct Figure(Rc<FigureInner>);

struct FigureInner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    style: Style,
    text: Rc<RefCell<String>>,
    drawing: RefCell<Option<Drawing>>,
}

/// How a figure is written: large, its digits all one width (F2.3's
/// tiles: "big tabular number").
const FIGURE: Style = Style::DISPLAY.number();

impl Figure {
    /// A line of `text` in `style`, as wide as its column.
    pub(super) fn new(b: &mut Builder, text: String, style: Style) -> Result<Self> {
        let h = line_height(b.cx, style);
        let node = b.tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
                Size::new(if space.w.is_finite() { space.w } else { 0.0 }, h)
            }))),
            Props::default(),
        );
        Ok(Self(Rc::new(FigureInner {
            cx: Rc::clone(b.cx),
            node,
            root: b.cx.ui.compositor().CreateContainerVisual()?,
            style,
            text: Rc::new(RefCell::new(text)),
            drawing: RefCell::default(),
        })))
    }

    pub(super) fn set(&self, text: String) -> Result<()> {
        *self.0.text.borrow_mut() = text;
        if let Some(d) = self.0.drawing.borrow().as_ref() {
            d.repaint()?;
        }
        Ok(())
    }
}

impl Widget for Figure {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        let r = tree.frame(me.node);
        let cx = Rc::clone(&me.cx);
        let text = Rc::clone(&me.text);
        let style = me.style;
        let drawing = Drawing::new(
            &me.cx,
            &me.root,
            (r.w, r.h),
            Box::new(move |dc, size| {
                let colour = cx.colour(TEXT_PRIMARY);
                let (w, h) = (size.Width, size.Height);
                line(&cx, dc, &text.borrow(), style, colour, 0.0, h / 2.0, w, w)
            }),
        )?;
        *me.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.0.node);
        if let Some(d) = self.0.drawing.borrow().as_ref() {
            d.resize(&self.0.cx, (r.w, r.h))?;
        }
        Ok(())
    }
}

/// Makes `node` as wide as its column.
fn wide(b: &mut Builder, node: NodeId) {
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
}

pub(super) fn charts(b: &mut Builder, page: NodeId) -> Result<()> {
    // One grid of four columns, the tiles over the cards (the frame times
    // across two), so that the cards' edges line up.
    let grid = b.tree.add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); 4]).gaps(space::CARD_GAP, space::CARD_GAP)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree.append(page, grid);

    // The tiles: what each measures, its figure and its sparkline.
    let mut tiles = Vec::new();
    for (i, metric) in metrics().into_iter().enumerate() {
        let card = Card::new(b.cx, b.tree, space::SCALE[2])?;
        let props = b.tree.props(card.node());
        let cell = GridCell::at(0, i);
        b.tree.set_props(card.node(), Props { cell, ..props });
        b.tree.append(grid, card.node());
        let content = card.content();
        b.nodes.items.push(Item::Widget(Rc::new(card)));
        b.label(content, metric.title, Style::BODY, TEXT_SECONDARY);
        // The readings before the line chart's last.
        let values: Vec<f64> = (MINUTE - RECENT..MINUTE).map(metric.reading).collect();
        let last = values[RECENT - 1];
        let figure = Figure::new(b, (metric.figure)(last), FIGURE)?;
        let node = figure.node();
        b.still(content, figure.clone());
        wide(b, node);
        let spark = Sparkline::new(b.cx, b.tree, metric.title)?.capacity(RECENT);
        spark.set_values(&values)?;
        spark.set_description(&(metric.figure)(last));
        let node = spark.node();
        b.live(content, spark.clone());
        wide(b, node);
        tiles.push((metric, figure, spark));
    }

    // A minute of frame times.
    let card = b.card_at(
        grid,
        GridCell::at(1, 0).span(1, 2),
        tr("Frame time"),
        Some(tr("The last 60 seconds, a reading a second.")),
    )?;
    let chart = LineChart::new(b.cx, b.tree, tr("Frame time"))?
        .capacity(MINUTE)
        .format(|v| {
            let v = if v.fract() == 0.0 {
                format!("{v:.0}")
            } else {
                format!("{v:.1}")
            };
            trf("{} ms", &[&v])
        })
        .ends(&trf("{} s", &[&MINUTE]), tr("Now"));
    let times: Vec<f64> = (0..MINUTE).map(frame_time).collect();
    chart.set_values(&times)?;
    let describe = |times: &[f64]| {
        let last = times.last().copied().unwrap_or_default();
        let most = times.iter().copied().fold(0.0, f64::max);
        trf(
            "Now {} ms, at most {} ms",
            &[&format!("{last:.1}"), &format!("{most:.1}")],
        )
    };
    chart.set_description(&describe(&times));
    let node = chart.node();
    b.live(card, chart.clone());
    wide(b, node);
    let next = Button::new(b.cx, b.tree, tr("Next reading"), Variant::Secondary)?;
    b.live(card, next.clone());

    // Drives, as full as they are.
    let card = b.card_at(
        grid,
        GridCell::at(1, 2),
        tr("Storage"),
        Some(tr("A bar turns amber past 90% full.")),
    )?;
    for (name, used, total) in [
        (tr("System (C:)"), 310.0, 500.0),
        (tr("Games (D:)"), 1860.0, 2000.0),
        (tr("Clips (E:)"), 0.0, 1000.0),
    ] {
        // As Windows' Explorer shows a drive: its name over its bar, what
        // is free under it.
        let lines = b.stack(card, Stack::column().gap(space::SCALE[2]), Props::default());
        wide(b, lines);
        let of = free_of(used, total);
        b.label(lines, name, Style::BODY, TEXT_PRIMARY);
        let share = used / total;
        let meter = BarMeter::new(b.cx, b.tree, name, share)?;
        meter.set_text(&of);
        if share > 0.9 {
            meter.set_tone(Tone::Warn)?;
        }
        let node = meter.node();
        b.live(lines, meter);
        wide(b, node);
        b.label(lines, &of, Style::CAPTION, TEXT_SECONDARY);
    }

    // Temperatures, an arc each.
    let card = b.card_at(
        grid,
        GridCell::at(1, 3),
        tr("Temperatures"),
        Some(tr("A gauge turns amber from 90°C.")),
    )?;
    // One over the other: side by side they need more than the card's
    // width.
    let pair = b.stack(
        card,
        Stack::column().gap(space::SCALE[4]).align(Align::Center),
        Props::default(),
    );
    wide(b, pair);
    let mut gauges = Vec::new();
    for (name, caption, mid) in [
        (tr("CPU temperature"), tr("CPU"), 64.0),
        (tr("GPU temperature"), tr("GPU"), 89.0),
    ] {
        let gauge = Gauge::new(b.cx, b.tree, name, 0.0)?;
        set_degrees(&gauge, caption, wave(MINUTE - 1, mid, 3.0, mid))?;
        let node = gauge.node();
        b.live(pair, gauge.clone());
        // In the middle of the card, as the pair places them.
        let props = b.tree.props(node);
        b.tree.set_props(
            node,
            Props {
                align: None,
                ..props
            },
        );
        gauges.push((gauge, caption, mid));
    }

    let level = sound(b, grid)?;

    // Each press: a second later.
    let at = Rc::new(Cell::new(MINUTE));
    next.on_invoke(move || {
        let i = at.get();
        at.set(i + 1);
        for (metric, figure, spark) in &tiles {
            let v = (metric.reading)(i);
            let _ = spark.push(v);
            spark.set_description(&(metric.figure)(v));
            let _ = figure.set((metric.figure)(v));
        }
        let _ = chart.push(frame_time(i));
        chart.set_description(&describe(&chart.values()));
        let _ = level(i);
        for (gauge, caption, mid) in &gauges {
            let _ = set_degrees(gauge, caption, wave(i, *mid, 3.0, *mid));
        }
    });
    Ok(())
}

/// Shows `celsius` on `gauge`, out of 100°C, amber when hot.
/// A sound's level and its tone curve, under the rest; what this gives sets
/// the level to reading `i`.
fn sound(b: &mut Builder, grid: NodeId) -> Result<impl Fn(usize) -> Result<()>> {
    let cell = GridCell::at(2, 0).span(1, 4);
    let card = b.card_at(
        grid,
        cell,
        tr("Sound"),
        Some(tr("Drag a point of the curve.")),
    )?;
    let db = |db: f32| trf("{} dB", &[&db.to_string().replace('-', "−")]);
    let parts = [(0.0, Tone::Ok), (0.8, Tone::Warn), (0.95, Tone::Danger)];
    let figures = [-60.0f32, -40.0, -20.0, -6.0].map(|v| (1.0 + v / 60.0, db(v)));
    let meter =
        LevelMeter::new(b.cx, b.tree, tr("Level"), 8.0, &parts)?.figures(b.tree, figures.to_vec());
    let node = meter.node();
    b.still(card, meter.clone());
    wide(b, node);
    let set = move |i: usize| {
        let at = wave(i, 0.7, 0.2, 0.9) as f32;
        meter.set(
            at,
            Some((at + 0.1).min(1.0)),
            &db((at * 60.0 - 60.0).round()),
        )
    };
    set(MINUTE - 1)?;

    let lines = Lines {
        across: vec![
            (0.25, String::new()),
            (0.5, String::new()),
            (0.75, String::new()),
        ],
        up: [-12.0f32, 0.0, 12.0]
            .map(|v| (0.5 + v / 36.0, db(v)))
            .to_vec(),
    };
    let curve = CurveEditor::new(b.cx, b.tree, tr("Tone curve"), 160.0, lines)?;
    let points = Rc::new(RefCell::new([(0.2, 0.6), (0.5, 0.4), (0.8, 0.7)]));
    // Each point lifts what is around it.
    let draw = |points: &[(f32, f32); 3]| {
        let at = |x: f32| {
            let lift = |(px, py): &(f32, f32)| (py - 0.5) * (-((x - px) / 0.09).powi(2)).exp();
            0.5 + points.iter().map(lift).sum::<f32>()
        };
        let line = (0..160).map(|i| at(i as f32 / 159.0)).collect();
        let shown = points.map(|(x, y)| Point {
            x,
            y,
            on: true,
            lifts: true,
        });
        (line, shown.to_vec())
    };
    let show = move |curve: &CurveEditor, points: &[(f32, f32); 3]| {
        let (line, shown) = draw(points);
        let y = points[curve.chosen()].1;
        curve.set(line, shown, &db(((y - 0.5) * 36.0).round()))
    };
    show(&curve, &points.borrow())?;
    let same = curve.clone();
    curve.on_move(move |(i, x, y)| {
        points.borrow_mut()[i] = (x, y);
        let _ = show(&same, &points.borrow());
    });
    let node = curve.node();
    b.live(card, curve);
    wide(b, node);
    Ok(set)
}

fn set_degrees(gauge: &Gauge, caption: &str, celsius: f64) -> Result<()> {
    gauge.set_value(celsius / 100.0)?;
    gauge.set_text(&degrees(celsius), caption)?;
    gauge.set_tone(if celsius >= HOT {
        Tone::Warn
    } else {
        Tone::Accent
    })
}
