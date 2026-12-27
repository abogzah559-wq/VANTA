//! What the performance overlay's plate shows, and where (`04` S5.2–S5.4):
//! its readings as cells ([`cells`]), laid out by the template ([`lay`]),
//! and painted on one Direct2D surface ([`paint`]).
//!
//! A cell is a label and its numbers, each with its unit; readings in a
//! row with the same label share a cell ("CPU 12 % 55 °C", as 0.1.0
//! grouped them), and the frame-time graph shares the frame time's. A
//! reading this PC does not give (a temperature without the PawnIO
//! driver, the frame rate with no game) has no cell: the plate never
//! shows a dash. Numbers are tabular (`02` §4), so a plate changes width
//! only when a number gains or loses a digit.
//!
//! Every template keeps its padding (`tokens::overlay`) round the ink of
//! its text: from the tallest capital to the baseline in Latin, the whole
//! line in Arabic, whose letters reach above and below. Labels, numbers
//! and units of a row share its baseline. In Arabic the plate is laid out
//! mirrored: the label on the right, then the number, then its unit.

use std::collections::HashMap;

use vanta_core::overlay::{Metric, Overlay, Template};
use vanta_core::settings::ComponentThresholds;

use super::tokens::overlay as t;

/// The readings the plate may show; each none where this PC gives none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readings {
    pub fps: Option<f64>,
    pub low: Option<f64>,
    /// ms.
    pub frame_ms: Option<f64>,
    /// The frame time each second of the last minute, oldest first, ms.
    pub graph: Vec<f32>,
    /// %.
    pub cpu: Option<f64>,
    /// °C.
    pub cpu_temp: Option<f64>,
    /// W.
    pub cpu_power: Option<f64>,
    pub gpu: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_power: Option<f64>,
    /// The graphics card's memory in use, %.
    pub vram: Option<f64>,
    /// %.
    pub ram: Option<f64>,
    /// Bits a second: received, sent.
    pub network: Option<(f64, f64)>,
    /// %.
    pub battery: Option<u8>,
    /// The time as the clock shows it.
    pub clock: Option<String>,
    /// The microphone is muted at its endpoint (the island's, `04` S4).
    pub mic_muted: bool,
}

/// A number's colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// The user's colour for the reading.
    Own([u8; 3]),
    Warn,
    Danger,
}

/// A number with what goes before it (an arrow) and its unit.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub prefix: String,
    pub number: String,
    pub unit: String,
    pub tone: Tone,
}

/// A label and its numbers (and the graph, for the frame time).
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub label: String,
    pub parts: Vec<Part>,
    pub graph: Option<Vec<f32>>,
}

/// The labels (0.1.0's), shared by readings of one part.
fn label(m: Metric) -> &'static str {
    match m {
        Metric::Fps => "FPS",
        Metric::Low => "1% LOW",
        Metric::FrameTime | Metric::FrameGraph => "FT",
        Metric::Cpu | Metric::CpuTemp | Metric::CpuPower => "CPU",
        Metric::Gpu | Metric::GpuTemp | Metric::GpuPower => "GPU",
        Metric::Vram => "VRAM",
        Metric::Ram => "RAM",
        Metric::Network => "NET",
        Metric::Battery => "BATT",
        Metric::Clock => "",
    }
}

/// The key of a reading's warning levels in `Settings::thresholds`.
fn threshold_key(m: Metric) -> Option<&'static str> {
    match m {
        Metric::Cpu => Some("cpu_load"),
        Metric::CpuTemp => Some("cpu"),
        Metric::Gpu => Some("gpu_load"),
        Metric::GpuTemp => Some("gpu"),
        Metric::Ram => Some("ram_load"),
        _ => None,
    }
}

/// A whole number, or one decimal below ten.
fn short(v: f64) -> String {
    if v.abs() < 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

/// Megabits a second.
fn rate(bits: f64) -> String {
    short(bits / 1_000_000.0)
}

/// The label of a reading's cell, translated (the island's System page
/// names its lines with it).
pub fn label_of(m: Metric) -> String {
    crate::i18n::tr(label(m)).to_owned()
}

/// A reading's first number (the island's System page draws its last
/// minute): a network's both ways together.
pub fn value(r: &Readings, m: Metric) -> Option<f64> {
    match m {
        Metric::Fps => r.fps,
        Metric::Low => r.low,
        Metric::FrameTime | Metric::FrameGraph => r.frame_ms,
        Metric::Cpu => r.cpu,
        Metric::CpuTemp => r.cpu_temp,
        Metric::CpuPower => r.cpu_power,
        Metric::Gpu => r.gpu,
        Metric::GpuTemp => r.gpu_temp,
        Metric::GpuPower => r.gpu_power,
        Metric::Vram => r.vram,
        Metric::Ram => r.ram,
        Metric::Network => r.network.map(|(down, up)| down + up),
        Metric::Battery => r.battery.map(f64::from),
        Metric::Clock => None,
    }
}

/// The cells for `r`, in the order `o` shows its readings.
pub fn cells(
    r: &Readings,
    o: &Overlay,
    thresholds: &HashMap<String, ComponentThresholds>,
    tr: &dyn Fn(&str) -> String,
) -> Vec<Cell> {
    let mut cells: Vec<Cell> = metric_cells(r, o, thresholds, tr)
        .into_iter()
        .map(|(_, c)| c)
        .collect();
    // A muted microphone says so first, whatever the readings: a state
    // the user set, not a reading past a limit.
    if r.mic_muted {
        cells.insert(
            0,
            Cell {
                label: tr("MIC"),
                parts: vec![Part {
                    prefix: String::new(),
                    number: tr("OFF"),
                    unit: String::new(),
                    tone: Tone::Danger,
                }],
                graph: None,
            },
        );
    }
    cells
}

/// The cells for `r` with the reading each begins with.
pub fn metric_cells(
    r: &Readings,
    o: &Overlay,
    thresholds: &HashMap<String, ComponentThresholds>,
    tr: &dyn Fn(&str) -> String,
) -> Vec<(Metric, Cell)> {
    let tone = |m: Metric, v: f64| -> Tone {
        if o.warnings {
            let level = threshold_key(m).and_then(|k| thresholds.get(k));
            if let Some(l) = level {
                if l.crit.is_some_and(|c| v >= f64::from(c)) {
                    return Tone::Danger;
                }
                if l.warn.is_some_and(|w| v >= f64::from(w)) {
                    return Tone::Warn;
                }
            }
        }
        o.colour(m).map_or(Tone::Plain, Tone::Own)
    };
    let part = |m: Metric, v: f64, number: String, unit: &str| Part {
        prefix: String::new(),
        number,
        unit: if unit.is_empty() {
            String::new()
        } else {
            tr(unit)
        },
        tone: tone(m, v),
    };
    let mut out: Vec<(Metric, Cell)> = Vec::new();
    for m in o.shown() {
        let parts: Vec<Part> = match m {
            Metric::Fps => r.fps.map(|v| vec![part(m, v, format!("{v:.0}"), "")]),
            Metric::Low => r.low.map(|v| vec![part(m, v, format!("{v:.0}"), "")]),
            Metric::FrameTime => r
                .frame_ms
                .map(|v| vec![part(m, v, format!("{v:.1}"), "ms")]),
            Metric::FrameGraph => (r.graph.len() >= 2).then(Vec::new),
            Metric::Cpu => r.cpu.map(|v| vec![part(m, v, format!("{v:.0}"), "%")]),
            Metric::CpuTemp => r
                .cpu_temp
                .map(|v| vec![part(m, v, format!("{v:.0}"), "°C")]),
            Metric::CpuPower => r.cpu_power.map(|v| vec![part(m, v, short(v), "W")]),
            Metric::Gpu => r.gpu.map(|v| vec![part(m, v, format!("{v:.0}"), "%")]),
            Metric::GpuTemp => r
                .gpu_temp
                .map(|v| vec![part(m, v, format!("{v:.0}"), "°C")]),
            Metric::GpuPower => r.gpu_power.map(|v| vec![part(m, v, short(v), "W")]),
            Metric::Vram => r.vram.map(|v| vec![part(m, v, format!("{v:.0}"), "%")]),
            Metric::Ram => r.ram.map(|v| vec![part(m, v, format!("{v:.0}"), "%")]),
            Metric::Network => r.network.map(|(down, up)| {
                vec![
                    Part {
                        prefix: "↓".into(),
                        ..part(m, down, rate(down), "")
                    },
                    Part {
                        prefix: "↑".into(),
                        ..part(m, up, rate(up), "Mb/s")
                    },
                ]
            }),
            Metric::Battery => r
                .battery
                .map(|v| vec![part(m, f64::from(v), v.to_string(), "%")]),
            Metric::Clock => r.clock.clone().map(|c| {
                vec![Part {
                    prefix: String::new(),
                    number: c,
                    unit: String::new(),
                    tone: o.colour(m).map_or(Tone::Plain, Tone::Own),
                }]
            }),
        }
        .unwrap_or_default();
        let graph = (m == Metric::FrameGraph && r.graph.len() >= 2).then(|| r.graph.clone());
        if parts.is_empty() && graph.is_none() {
            continue;
        }
        let name = label(m);
        match out.last_mut() {
            Some((last, cell)) if !name.is_empty() && label(*last) == name => {
                cell.parts.extend(parts);
                if graph.is_some() {
                    cell.graph = graph;
                }
            }
            _ => out.push((
                m,
                Cell {
                    label: if name.is_empty() {
                        String::new()
                    } else {
                        tr(name)
                    },
                    parts,
                    graph,
                },
            )),
        }
    }
    out
}

/// What a text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Label,
    Number,
    Unit,
}

/// A text's measures, DIPs: its width, and its ink above and below its
/// baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub width: f32,
    pub above: f32,
    pub below: f32,
}

/// What the plate shows, where (DIPs from its top-left corner).
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Text {
        text: String,
        kind: Kind,
        tone: Tone,
        x: f32,
        width: f32,
        base: f32,
    },
    /// A separator: a line a physical pixel wide, `h` high (or across).
    Line { x: f32, y: f32, w: f32, h: f32 },
    /// The frame time over the last minute, in a box.
    Graph {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        points: Vec<f32>,
        tone: Tone,
    },
}

/// A plate laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    pub w: f32,
    pub h: f32,
    pub marks: Vec<Mark>,
}

/// One cell's pieces, measured: (text, kind, tone, ink) and the graph.
struct Measured {
    label: Option<(String, Ink)>,
    parts: Vec<Vec<(String, Kind, Tone, Ink)>>,
    graph: Option<(Vec<f32>, Tone)>,
}

impl Measured {
    fn of(cell: &Cell, measure: &dyn Fn(&str, Kind) -> Ink) -> Self {
        Measured {
            label: (!cell.label.is_empty())
                .then(|| (cell.label.clone(), measure(&cell.label, Kind::Label))),
            parts: cell
                .parts
                .iter()
                .map(|p| {
                    let mut v = Vec::new();
                    if !p.prefix.is_empty() {
                        v.push((
                            p.prefix.clone(),
                            Kind::Unit,
                            Tone::Plain,
                            measure(&p.prefix, Kind::Unit),
                        ));
                    }
                    v.push((
                        p.number.clone(),
                        Kind::Number,
                        p.tone,
                        measure(&p.number, Kind::Number),
                    ));
                    if !p.unit.is_empty() {
                        v.push((
                            p.unit.clone(),
                            Kind::Unit,
                            Tone::Plain,
                            measure(&p.unit, Kind::Unit),
                        ));
                    }
                    v
                })
                .collect(),
            graph: cell.graph.clone().map(|g| {
                let tone = cell.parts.first().map_or(Tone::Plain, |p| p.tone);
                (g, tone)
            }),
        }
    }

    /// Ink above and below the baseline.
    fn extent(&self, number_above: f32) -> (f32, f32) {
        let all = self
            .label
            .iter()
            .map(|(_, i)| i)
            .chain(self.parts.iter().flatten().map(|(.., i)| i));
        let (mut above, mut below) = (0.0f32, 0.0f32);
        for i in all {
            above = above.max(i.above);
            below = below.max(i.below);
        }
        if self.graph.is_some() {
            above = above.max(number_above);
        }
        (above, below)
    }

    /// Each value's width (a number with its unit), then the graph's.
    fn part_widths(&self) -> Vec<f32> {
        let mut widths: Vec<f32> = self
            .parts
            .iter()
            .map(|part| {
                let mut w = 0.0;
                for (k, (.., ink)) in part.iter().enumerate() {
                    w += gap_before(part, k) + ink.width;
                }
                w
            })
            .collect();
        if self.graph.is_some() {
            widths.push(t::GRAPH_WIDTH);
        }
        widths
    }

    /// The values' width: numbers, units and the graph.
    fn values_width(&self) -> f32 {
        spread(&self.part_widths())
    }

    fn label_width(&self) -> f32 {
        self.label.as_ref().map_or(0.0, |(_, i)| i.width)
    }

    fn width(&self) -> f32 {
        let values = self.values_width();
        match &self.label {
            Some((_, i)) if values > 0.0 => i.width + t::LABEL_GAP + values,
            Some((_, i)) => i.width,
            None => values,
        }
    }

    /// Puts the values from `x` on `base`; the graph `graph_h` high.
    fn place_values(&self, x: f32, base: f32, graph_h: f32, marks: &mut Vec<Mark>) {
        let mut x = x;
        for (n, w) in self.part_widths().into_iter().enumerate() {
            if n > 0 {
                x += t::PART_GAP;
            }
            self.place_part(n, x, base, graph_h, marks);
            x += w;
        }
    }

    /// Puts value `n` (the graph after the numbers) from `x` on `base`.
    fn place_part(&self, n: usize, x: f32, base: f32, graph_h: f32, marks: &mut Vec<Mark>) {
        let Some(part) = self.parts.get(n) else {
            if let Some((points, tone)) = &self.graph {
                marks.push(Mark::Graph {
                    x,
                    y: base - graph_h,
                    w: t::GRAPH_WIDTH,
                    h: graph_h,
                    points: points.clone(),
                    tone: *tone,
                });
            }
            return;
        };
        let mut x = x;
        for (k, (text, kind, tone, ink)) in part.iter().enumerate() {
            x += gap_before(part, k);
            marks.push(Mark::Text {
                text: text.clone(),
                kind: *kind,
                tone: *tone,
                x,
                width: ink.width,
                base,
            });
            x += ink.width;
        }
    }
}

/// The room before a value's `k`th text: none before the first or
/// between numbers; a word space before a unit that is a word; else a
/// unit's.
fn gap_before(part: &[(String, Kind, Tone, Ink)], k: usize) -> f32 {
    let Some(before) = k.checked_sub(1).map(|b| part[b].1) else {
        return 0.0;
    };
    let (text, kind, ..) = &part[k];
    if *kind == Kind::Unit && before == Kind::Number && text.starts_with(char::is_alphabetic) {
        t::WORD_GAP
    } else if *kind == Kind::Unit || before == Kind::Unit {
        t::UNIT_GAP
    } else {
        0.0
    }
}

/// Widths side by side, `PART_GAP` between each two.
fn spread(widths: &[f32]) -> f32 {
    let gaps = widths.len().saturating_sub(1) as f32 * t::PART_GAP;
    widths.iter().sum::<f32>() + gaps
}

/// Lays `cells` out on `template`'s plate: `measure` measures a text;
/// `rtl` mirrors it. A bar's plate is as wide as its readings here; its
/// window spans the screen and centres them.
pub fn lay(
    cells: &[Cell],
    template: Template,
    measure: &dyn Fn(&str, Kind) -> Ink,
    rtl: bool,
) -> Laid {
    if cells.is_empty() {
        return Laid::default();
    }
    let measured: Vec<Measured> = cells.iter().map(|c| Measured::of(c, measure)).collect();
    // The graph is as high as a number's capitals.
    let number_above = measure("0", Kind::Number).above;
    let mut laid = match template {
        Template::Vertical => column_plate(&[&measured[..]], number_above),
        Template::Corner => {
            let half = measured.len().div_ceil(2);
            let (a, b) = measured.split_at(half);
            if b.is_empty() {
                column_plate(&[a], number_above)
            } else {
                column_plate(&[a, b], number_above)
            }
        }
        _ => row_plate(&measured, template, number_above),
    };
    if rtl {
        mirror(&mut laid);
    }
    laid
}

/// One row of cells, a separator between each two.
fn row_plate(measured: &[Measured], template: Template, number_above: f32) -> Laid {
    let (mut above, mut below) = (0.0f32, 0.0f32);
    for m in measured {
        let (a, b) = m.extent(number_above);
        above = above.max(a);
        below = below.max(b);
    }
    let h = if template == Template::Bar {
        t::BAR_HEIGHT
    } else {
        2.0 * t::PAD_Y + above + below
    };
    let base = (h - above - below) / 2.0 + above;
    let separator = h * t::SEPARATOR;
    let mut marks = Vec::new();
    let mut x = t::PAD_X;
    for (n, m) in measured.iter().enumerate() {
        if n > 0 {
            x += t::CELL_GAP;
            marks.push(Mark::Line {
                x,
                y: (h - separator) / 2.0,
                w: 0.0,
                h: separator,
            });
            x += t::CELL_GAP;
        }
        if let Some((text, ink)) = &m.label {
            marks.push(Mark::Text {
                text: text.clone(),
                kind: Kind::Label,
                tone: Tone::Plain,
                x,
                width: ink.width,
                base,
            });
        }
        let values_at = x + m.width() - m.values_width();
        m.place_values(values_at, base, number_above, &mut marks);
        x += m.width();
    }
    Laid {
        w: x + t::PAD_X,
        h,
        marks,
    }
}

/// Columns of rows: each row's label at the start, its values in a table
/// at the end (each row's first value under the others' first, and so
/// on, each ending where its table column ends); a separator between two
/// columns.
fn column_plate(columns: &[&[Measured]], number_above: f32) -> Laid {
    // Every row as high as the highest, so rows stand evenly (an Arabic
    // label's dots, a number alone).
    let (mut above, mut below) = (0.0f32, 0.0f32);
    for m in columns.iter().flat_map(|c| c.iter()) {
        let (a, b) = m.extent(number_above);
        above = above.max(a);
        below = below.max(b);
    }
    let mut marks = Vec::new();
    let mut x = t::PAD_X;
    let mut bottom = 0.0f32;
    let mut separators = Vec::new();
    for (c, column) in columns.iter().enumerate() {
        if c > 0 {
            x += t::CELL_GAP;
            separators.push(x);
            x += t::CELL_GAP;
        }
        let labels = column.iter().map(Measured::label_width).fold(0.0, f32::max);
        let mut table: Vec<f32> = Vec::new();
        for m in column.iter() {
            for (n, w) in m.part_widths().into_iter().enumerate() {
                match table.get_mut(n) {
                    Some(widest) => *widest = widest.max(w),
                    None => table.push(w),
                }
            }
        }
        let values = spread(&table);
        // A reading with no label (the time) starts its row, where the
        // labels stand: it is no other reading's.
        let alone = column
            .iter()
            .filter(|m| m.label.is_none())
            .map(Measured::values_width)
            .fold(0.0, f32::max);
        let gap = if labels > 0.0 && values > 0.0 {
            t::COLUMN_GAP
        } else {
            0.0
        };
        let end = x + (labels + gap + values).max(alone);
        let mut y = t::PAD_Y;
        for (n, m) in column.iter().enumerate() {
            if n > 0 {
                y += t::ROW_GAP;
            }
            let base = y + above;
            if let Some((text, ink)) = &m.label {
                marks.push(Mark::Text {
                    text: text.clone(),
                    kind: Kind::Label,
                    tone: Tone::Plain,
                    x,
                    width: ink.width,
                    base,
                });
            }
            if m.label.is_none() {
                m.place_values(x, base, number_above, &mut marks);
            } else {
                let mut at = end - values;
                for (n, w) in m.part_widths().into_iter().enumerate() {
                    m.place_part(n, at + table[n] - w, base, number_above, &mut marks);
                    at += table[n] + t::PART_GAP;
                }
            }
            y = base + below;
        }
        bottom = bottom.max(y);
        x = end;
    }
    let h = bottom + t::PAD_Y;
    let separator = h * t::SEPARATOR;
    for sx in separators {
        marks.push(Mark::Line {
            x: sx,
            y: (h - separator) / 2.0,
            w: 0.0,
            h: separator,
        });
    }
    Laid {
        w: x + t::PAD_X,
        h,
        marks,
    }
}

/// Right to left: every mark at the same distance from the other side.
fn mirror(laid: &mut Laid) {
    let w = laid.w;
    for m in &mut laid.marks {
        match m {
            Mark::Text { x, width, .. } => *x = w - *x - *width,
            Mark::Line { x, w: lw, .. } => *x = w - *x - *lw,
            Mark::Graph { x, w: gw, .. } => *x = w - *x - *gw,
        }
    }
}

/// The plate's colours (the dark theme's: the plate is black, `04` S5.2);
/// in Windows' high contrast the system's (`02` §11): the plate is its
/// window colour, everything on it its window text colour.
pub mod colours {
    use std::cell::Cell;

    use vanta_ui::tokens::{
        over_theme, Color, Theme, DANGER, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, WARN,
    };
    use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT};

    use super::{Kind, Tone};

    thread_local! {
        static CONTRAST: Cell<bool> = const { Cell::new(false) };
        static THEMED: Cell<Option<Themed>> = const { Cell::new(None) };
    }

    /// What a theme (`04` S6) draws the overlay with: its text, its
    /// secondary text, and the colour of the notch's shoulders.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Themed {
        pub text: Color,
        pub secondary: Color,
        pub plate: Color,
    }

    /// The theme's colours from now on (none: the overlay's own).
    pub fn set_theme(themed: Option<Themed>) {
        THEMED.with(|t| t.set(themed));
    }

    fn themed() -> Option<Themed> {
        THEMED.with(Cell::get)
    }

    /// Whether Windows' high contrast is on (the overlay's thread).
    pub fn set_high_contrast(on: bool) {
        CONTRAST.with(|c| c.set(on));
    }

    /// Whether it is (as last set).
    pub fn high_contrast() -> bool {
        CONTRAST.with(Cell::get)
    }

    fn contrast() -> bool {
        high_contrast()
    }

    /// The plate's own colour where the overlay paints it (the notch's
    /// shoulders): `own`, or the system's window colour.
    pub fn plate(own: Color) -> Color {
        if contrast() {
            vanta_ui::glass::system(COLOR_WINDOW)
        } else {
            themed().map_or(own, |t| t.plate)
        }
    }

    pub fn text(kind: Kind, tone: Tone) -> Color {
        if contrast() {
            return vanta_ui::glass::system(COLOR_WINDOWTEXT);
        }
        // Over a theme, light enough for its picture.
        let seen = |c: Color| if themed().is_some() { over_theme(c) } else { c };
        match (kind, tone) {
            (Kind::Number, Tone::Own(rgb)) => seen(own(rgb)),
            (Kind::Number, Tone::Warn) => seen(WARN),
            (Kind::Number, Tone::Danger) => seen(DANGER),
            (Kind::Number, Tone::Plain) => {
                themed().map_or(TEXT_PRIMARY.get(Theme::Dark), |t| t.text)
            }
            _ => themed().map_or(TEXT_SECONDARY.get(Theme::Dark), |t| t.secondary),
        }
    }

    pub fn graph(tone: Tone) -> Color {
        if contrast() {
            return vanta_ui::glass::system(COLOR_WINDOWTEXT);
        }
        match tone {
            Tone::Plain => themed().map_or(TEXT_SECONDARY.get(Theme::Dark), |t| t.secondary),
            other => text(Kind::Number, other),
        }
    }

    pub fn line() -> Color {
        if contrast() {
            return vanta_ui::glass::system(COLOR_WINDOWTEXT);
        }
        LINE_SUBTLE.get(Theme::Dark)
    }

    /// A theme's colour as the overlay's.
    pub fn rgb(rgb: [u8; 3]) -> Color {
        own(rgb)
    }

    fn own(rgb: [u8; 3]) -> Color {
        Color {
            r: f32::from(rgb[0]) / 255.0,
            g: f32::from(rgb[1]) / 255.0,
            b: f32::from(rgb[2]) / 255.0,
            a: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::overlay::Overlay;

    /// Every glyph 7 wide; a label's capitals 8 high, a number's 10, a
    /// unit's 9; nothing below the baseline.
    fn measure(s: &str, kind: Kind) -> Ink {
        let above = match kind {
            Kind::Label => 8.0,
            Kind::Number => 10.0,
            Kind::Unit => 9.0,
        };
        Ink {
            width: 7.0 * s.chars().count() as f32,
            above,
            below: 0.0,
        }
    }

    fn same(s: &str) -> String {
        s.to_string()
    }

    fn readings() -> Readings {
        Readings {
            fps: Some(143.6),
            low: Some(98.2),
            frame_ms: Some(6.96),
            graph: vec![7.0, 6.9, 7.1],
            cpu: Some(12.4),
            cpu_temp: Some(55.2),
            gpu: Some(97.0),
            gpu_temp: Some(71.0),
            ram: Some(48.0),
            ..Readings::default()
        }
    }

    fn texts(laid: &Laid) -> Vec<&str> {
        laid.marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_muted_microphone_says_so_first() {
        let o = Overlay::default();
        let r = Readings {
            mic_muted: true,
            ..readings()
        };
        let c = cells(&r, &o, &HashMap::new(), &same);
        assert_eq!(c[0].label, "MIC");
        assert_eq!(c[0].parts[0].number, "OFF");
        assert_eq!(c[0].parts[0].tone, Tone::Danger);
        assert_eq!(c[1].label, "FPS");
        // With nothing else to show it still shows.
        let alone = Readings {
            mic_muted: true,
            ..Readings::default()
        };
        assert_eq!(cells(&alone, &o, &HashMap::new(), &same).len(), 1);
        assert!(cells(&readings(), &o, &HashMap::new(), &same)
            .iter()
            .all(|c| c.label != "MIC"));
    }

    #[test]
    fn readings_of_one_part_share_a_cell_and_missing_ones_have_none() {
        let o = Overlay::default();
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        // The default: FPS, CPU %, CPU °C, GPU %, GPU °C, RAM.
        assert_eq!(labels, ["FPS", "CPU", "GPU", "RAM"]);
        assert_eq!(c[1].parts.len(), 2);
        assert_eq!(c[1].parts[0].number, "12");
        assert_eq!(c[1].parts[1].unit, "°C");
        // No game, no temperatures: those cells go, nothing shows a dash.
        let r = Readings {
            fps: None,
            cpu_temp: None,
            ..readings()
        };
        let c = cells(&r, &o, &HashMap::new(), &same);
        let labels: Vec<&str> = c.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["CPU", "GPU", "RAM"]);
        assert_eq!(c[0].parts.len(), 1);
        let none = cells(&Readings::default(), &o, &HashMap::new(), &same);
        assert!(none.is_empty());
    }

    #[test]
    fn the_graph_joins_the_frame_time() {
        let o = Overlay {
            metrics: vec![Metric::FrameTime, Metric::FrameGraph, Metric::Fps],
            ..Overlay::default()
        };
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].label, "FT");
        assert_eq!(c[0].parts[0].number, "7.0");
        assert_eq!(c[0].graph.as_deref(), Some(&[7.0, 6.9, 7.1][..]));
        // A graph needs two seconds.
        let r = Readings {
            graph: vec![7.0],
            ..readings()
        };
        assert!(cells(&r, &o, &HashMap::new(), &same)[0].graph.is_none());
    }

    #[test]
    fn warnings_are_off_unless_asked_and_own_colours_hold() {
        let mut thresholds = HashMap::new();
        thresholds.insert(
            "gpu_load".to_string(),
            ComponentThresholds {
                warn: Some(80),
                crit: Some(95),
            },
        );
        let mut o = Overlay {
            metrics: vec![Metric::Gpu, Metric::Fps],
            ..Overlay::default()
        };
        o.colours.push((Metric::Fps, [0x3D, 0xD6, 0x8C]));
        let c = cells(&readings(), &o, &thresholds, &same);
        assert_eq!(c[0].parts[0].tone, Tone::Plain);
        assert_eq!(c[1].parts[0].tone, Tone::Own([0x3D, 0xD6, 0x8C]));
        o.warnings = true;
        let c = cells(&readings(), &o, &thresholds, &same);
        assert_eq!(c[0].parts[0].tone, Tone::Danger);
        let r = Readings {
            gpu: Some(85.0),
            ..readings()
        };
        assert_eq!(
            cells(&r, &o, &thresholds, &same)[0].parts[0].tone,
            Tone::Warn
        );
    }

    #[test]
    fn the_network_shows_both_ways_in_megabits() {
        let o = Overlay {
            metrics: vec![Metric::Network],
            ..Overlay::default()
        };
        let r = Readings {
            network: Some((12_400_000.0, 400_000.0)),
            ..Readings::default()
        };
        let c = cells(&r, &o, &HashMap::new(), &same);
        assert_eq!(c[0].parts[0].prefix, "↓");
        assert_eq!(c[0].parts[0].number, "12");
        assert_eq!(c[0].parts[1].number, "0.4");
        assert_eq!(c[0].parts[1].unit, "Mb/s");
    }

    #[test]
    fn a_row_plate_hugs_its_text() {
        let o = Overlay {
            metrics: vec![Metric::Fps, Metric::Cpu],
            ..Overlay::default()
        };
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        let laid = lay(&c, Template::Island, &measure, false);
        // FPS 144 | CPU 12 %: 8 + (21 + 4 + 21) + 8 + 8 + (21 + 4 + 14 + 2 + 7) + 8.
        let fps = 21.0 + t::LABEL_GAP + 21.0;
        let cpu = 21.0 + t::LABEL_GAP + 14.0 + t::UNIT_GAP + 7.0;
        assert_eq!(laid.w, 2.0 * t::PAD_X + fps + 2.0 * t::CELL_GAP + cpu);
        // The tallest ink is a number's capitals.
        assert_eq!(laid.h, 2.0 * t::PAD_Y + 10.0);
        assert_eq!(texts(&laid), ["FPS", "144", "CPU", "12", "%"]);
        // One baseline; the separator at 40 % of the height, centred.
        let bases: Vec<f32> = laid
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text { base, .. } => Some(*base),
                _ => None,
            })
            .collect();
        assert!(bases.iter().all(|b| *b == t::PAD_Y + 10.0));
        let line = laid.marks.iter().find_map(|m| match m {
            Mark::Line { x, y, h, .. } => Some((*x, *y, *h)),
            _ => None,
        });
        let (x, y, h) = line.unwrap();
        assert_eq!(x, t::PAD_X + fps + t::CELL_GAP);
        assert!((h - laid.h * 0.4).abs() < 1e-4);
        assert!((y + h / 2.0 - laid.h / 2.0).abs() < 1e-4);
    }

    #[test]
    fn a_bar_is_its_height_whatever_the_text() {
        let c = cells(&readings(), &Overlay::default(), &HashMap::new(), &same);
        let laid = lay(&c, Template::Bar, &measure, false);
        assert_eq!(laid.h, t::BAR_HEIGHT);
    }

    #[test]
    fn columns_put_labels_at_the_start_and_values_at_the_end() {
        let o = Overlay {
            metrics: vec![Metric::Fps, Metric::Cpu, Metric::Ram],
            ..Overlay::default()
        };
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        let vertical = lay(&c, Template::Vertical, &measure, false);
        // One column: labels 21 wide (FPS, CPU, RAM), values at most 3 + %.
        let values = 21.0f32.max(14.0 + t::UNIT_GAP + 7.0);
        assert_eq!(vertical.w, 2.0 * t::PAD_X + 21.0 + t::COLUMN_GAP + values);
        assert_eq!(vertical.h, 2.0 * t::PAD_Y + 3.0 * 10.0 + 2.0 * t::ROW_GAP);
        let ends: Vec<f32> = vertical
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text {
                    kind: Kind::Number | Kind::Unit,
                    x,
                    width,
                    text,
                    ..
                } if text != "FPS" => Some(x + width),
                _ => None,
            })
            .collect();
        // Each row's last value ends at the same place.
        assert!(ends.contains(&(vertical.w - t::PAD_X)));
        // Two columns: the first two cells, then the third; one separator.
        let corner = lay(&c, Template::Corner, &measure, false);
        assert_eq!(
            corner
                .marks
                .iter()
                .filter(|m| matches!(m, Mark::Line { .. }))
                .count(),
            1
        );
        assert_eq!(corner.h, 2.0 * t::PAD_Y + 2.0 * 10.0 + t::ROW_GAP);
    }

    #[test]
    fn rows_stand_evenly_and_word_units_take_a_word_space() {
        let o = Overlay {
            metrics: vec![Metric::Cpu, Metric::Ram, Metric::Network, Metric::Clock],
            ..Overlay::default()
        };
        let r = Readings {
            network: Some((12_400_000.0, 400_000.0)),
            clock: Some("9:16".into()),
            ..readings()
        };
        let c = cells(&r, &o, &HashMap::new(), &same);
        let laid = lay(&c, Template::Vertical, &measure, false);
        let mut bases: Vec<f32> = laid
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text { base, .. } => Some(*base),
                _ => None,
            })
            .collect();
        bases.dedup();
        let steps: Vec<f32> = bases.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(
            steps.len() >= 3 && steps.iter().all(|s| *s == steps[0]),
            "{steps:?}"
        );
        // Mb/s after its number: a word's space; % after its: a unit's.
        let at = |s: &str| {
            laid.marks.iter().find_map(|m| match m {
                Mark::Text { text, x, width, .. } if text == s => Some((*x, x + width)),
                _ => None,
            })
        };
        // The time, with no label, starts its row.
        assert_eq!(at("9:16").unwrap().0, t::PAD_X);
        let unit = at("Mb/s").unwrap();
        let number_end = laid
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text {
                    kind: Kind::Number,
                    x,
                    width,
                    ..
                } if x + width <= unit.0 => Some(x + width),
                _ => None,
            })
            .fold(f32::MIN, f32::max);
        assert_eq!(unit.0 - number_end, t::WORD_GAP);
    }

    #[test]
    fn like_values_stand_in_one_column() {
        let o = Overlay {
            metrics: vec![Metric::Cpu, Metric::CpuTemp, Metric::Ram],
            ..Overlay::default()
        };
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        for template in [Template::Vertical, Template::Corner] {
            let laid = lay(&c, template, &measure, false);
            let ends = |unit: &str| -> Vec<f32> {
                laid.marks
                    .iter()
                    .filter_map(|m| match m {
                        Mark::Text { text, x, width, .. } if text == unit => Some(x + width),
                        _ => None,
                    })
                    .collect()
            };
            let (percent, degrees) = (ends("%"), ends("°C"));
            // CPU's and RAM's percentages end together (one column in
            // the vertical card; each column's first in the corner card);
            // the temperature stands after them.
            assert_eq!(percent.len(), 2, "{template:?}");
            if template == Template::Vertical {
                assert_eq!(percent[0], percent[1]);
            }
            assert!(degrees[0] > percent[0], "{template:?}");
        }
    }

    #[test]
    fn in_high_contrast_everything_is_the_system_s_window_text() {
        let windows_text = vanta_ui::glass::system(windows::Win32::Graphics::Gdi::COLOR_WINDOWTEXT);
        let window = vanta_ui::glass::system(windows::Win32::Graphics::Gdi::COLOR_WINDOW);
        let own = colours::text(Kind::Number, Tone::Danger);
        colours::set_high_contrast(true);
        for kind in [Kind::Label, Kind::Number, Kind::Unit] {
            assert_eq!(colours::text(kind, Tone::Danger), windows_text);
        }
        assert_eq!(colours::line(), windows_text);
        assert_eq!(colours::graph(Tone::Warn), windows_text);
        assert_eq!(colours::plate(own), window);
        colours::set_high_contrast(false);
        assert_eq!(colours::text(Kind::Number, Tone::Danger), own);
        assert_eq!(colours::plate(own), own);
    }

    #[test]
    fn right_to_left_mirrors_the_plate() {
        let o = Overlay {
            metrics: vec![Metric::Fps, Metric::Cpu],
            ..Overlay::default()
        };
        let c = cells(&readings(), &o, &HashMap::new(), &same);
        let ltr = lay(&c, Template::Notch, &measure, false);
        let rtl = lay(&c, Template::Notch, &measure, true);
        assert_eq!((ltr.w, ltr.h), (rtl.w, rtl.h));
        for (a, b) in ltr.marks.iter().zip(&rtl.marks) {
            if let (Mark::Text { x: xa, width, .. }, Mark::Text { x: xb, .. }) = (a, b) {
                assert_eq!(*xb, ltr.w - xa - width);
            }
        }
        // The label is now on the right of its number.
        let x_of = |laid: &Laid, s: &str| {
            laid.marks.iter().find_map(|m| match m {
                Mark::Text { text, x, .. } if text == s => Some(*x),
                _ => None,
            })
        };
        assert!(x_of(&rtl, "FPS").unwrap() > x_of(&rtl, "144").unwrap());
    }

    #[test]
    fn nothing_to_show_lays_nothing() {
        assert_eq!(lay(&[], Template::Notch, &measure, false), Laid::default());
    }
}
