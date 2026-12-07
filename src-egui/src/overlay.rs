//! Compact click-through overlay mode (issue #183): a metric registry plus a
//! small renderer for a corner-anchored or free-dragged strip of chosen
//! metrics, meant to sit over a game without stealing input.

use crate::runtime::PanelThresholds;
use crate::tempcolor::{color_unknown, temp_color};
use crate::theme;
use crate::PollStats;
use eframe::egui;
use egui::{Color32, CornerRadius, Stroke};

const GIB: f64 = 1_073_741_824.0;

/// Chip label/value font size at `scale == 1.0`.
const CHIP_FONT_SIZE: f32 = 13.0;
/// `draw_overlay`'s background frame margin at `scale == 1.0` — kept as
/// constants (not literals) so the frame's actual margin and
/// `estimate_window_size`'s prediction of it can never drift apart.
const FRAME_MARGIN_X: f32 = 8.0;
const FRAME_MARGIN_Y: f32 = 3.0;
/// Space between a label and its value, at scale 1.
const LABEL_GAP: f32 = 4.0;
/// Space between two cells ("CPU 16% 45°C" and "GPU …"), at scale 1.
const GROUP_GAP: f32 = 12.0;
/// Space between two rows, at scale 1.
const ROW_GAP: f32 = 2.0;

/// One selectable overlay metric: how to label it, extract its value from a
/// [`PollStats`] snapshot, and (optionally) how to colour it from the
/// current thresholds. `color` takes the full snapshot (not just the
/// extracted value) because some metrics need more than a scalar + a single
/// warn/crit pair — e.g. battery needs the `charging` flag too, to match
/// the main dashboard's battery panel.
pub struct OverlayMetric {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub extract: fn(&PollStats) -> Option<f64>,
    pub color: Option<fn(&PollStats, &PanelThresholds) -> Color32>,
}

fn ram_pct(s: &PollStats) -> Option<f64> {
    (s.ram_total > 0).then(|| s.ram_used as f64 / s.ram_total as f64 * 100.0)
}

fn ram_used_gb(s: &PollStats) -> Option<f64> {
    Some(s.ram_used as f64 / GIB)
}

fn gpu_vram_pct(s: &PollStats) -> Option<f64> {
    match (s.gpu_vram_used_mb, s.gpu_vram_total_mb) {
        (Some(used), Some(total)) if total > 0.0 => Some(used / total * 100.0),
        _ => None,
    }
}

fn cpu_freq_ghz(s: &PollStats) -> Option<f64> {
    (s.cpu_freq_mhz > 0.0).then_some(s.cpu_freq_mhz / 1000.0)
}

fn battery_pct(s: &PollStats) -> Option<f64> {
    s.battery_charge_pct.map(|p| p as f64)
}

fn cpu_load_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(Some(s.cpu_load as f64), t.cpu_load.0, t.cpu_load.1)
}

fn cpu_temp_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(s.cpu_temp, t.cpu.0, t.cpu.1)
}

fn gpu_load_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(s.gpu_load, t.gpu_load.0, t.gpu_load.1)
}

fn gpu_temp_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(s.gpu_temp, t.gpu.0, t.gpu.1)
}

fn ram_pct_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(ram_pct(s), t.ram_load.0, t.ram_load.1)
}

/// Low charge is bad (inverted vs. every other threshold here) and charging
/// overrides to accent regardless of level — same rule as the main
/// dashboard's battery panel, via the shared `charge_color`.
fn battery_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    match s.battery_charge_pct {
        Some(pct) => charge_color(
            pct,
            s.battery_charging.unwrap_or(false),
            t.battery.0,
            t.battery.1,
        ),
        None => color_unknown(),
    }
}

/// All metrics selectable in the Overlay settings tab, in the order they're
/// offered there. `key` values are what's persisted in `Settings.overlay_metrics`.
pub const ALL_OVERLAY_METRICS: &[OverlayMetric] = &[
    OverlayMetric {
        key: "fps",
        label: "FPS",
        unit: "",
        extract: |s| s.fps.map(f64::from),
        color: None,
    },
    OverlayMetric {
        key: "fps_low",
        label: "1% LOW",
        unit: "",
        extract: |s| s.fps_low.map(f64::from),
        color: None,
    },
    OverlayMetric {
        key: "frame_time",
        label: "FT",
        unit: " ms",
        extract: |s| s.frame_ms.map(f64::from),
        color: None,
    },
    // Drawn, not written: the last minute of frame times as a line. Shares
    // the frame time's label, so the two sit in one cell.
    OverlayMetric {
        key: FRAME_GRAPH,
        label: "FT",
        unit: "",
        extract: |s| s.frame_ms.map(f64::from),
        color: None,
    },
    OverlayMetric {
        key: "cpu_load",
        label: "CPU",
        unit: "%",
        extract: |s| Some(s.cpu_load as f64),
        color: Some(cpu_load_color),
    },
    OverlayMetric {
        key: "cpu_temp",
        label: "CPU",
        unit: "°C",
        extract: |s| s.cpu_temp,
        color: Some(cpu_temp_color),
    },
    OverlayMetric {
        key: "cpu_freq",
        label: "CPU",
        unit: " GHz",
        extract: cpu_freq_ghz,
        color: None,
    },
    OverlayMetric {
        key: "cpu_power",
        label: "CPU",
        unit: " W",
        extract: |s| s.cpu_power,
        color: None,
    },
    OverlayMetric {
        key: "gpu_load",
        label: "GPU",
        unit: "%",
        extract: |s| s.gpu_load,
        color: Some(gpu_load_color),
    },
    OverlayMetric {
        key: "gpu_temp",
        label: "GPU",
        unit: "°C",
        extract: |s| s.gpu_temp,
        color: Some(gpu_temp_color),
    },
    OverlayMetric {
        key: "gpu_core_clock",
        label: "GPU CLK",
        unit: " MHz",
        extract: |s| s.gpu_freq_mhz,
        color: None,
    },
    OverlayMetric {
        key: "gpu_mem_clock",
        label: "GPU MEM",
        unit: " MHz",
        extract: |s| s.gpu_mem_freq_mhz,
        color: None,
    },
    OverlayMetric {
        key: "gpu_vram_used",
        label: "VRAM",
        unit: " MB",
        extract: |s| s.gpu_vram_used_mb,
        color: None,
    },
    OverlayMetric {
        key: "gpu_vram_pct",
        label: "VRAM",
        unit: "%",
        extract: gpu_vram_pct,
        color: None,
    },
    OverlayMetric {
        key: "gpu_power",
        label: "GPU",
        unit: " W",
        extract: |s| s.gpu_power,
        color: None,
    },
    OverlayMetric {
        key: "gpu_fan",
        label: "GPU FAN",
        unit: "%",
        extract: |s| s.gpu_fan,
        color: None,
    },
    OverlayMetric {
        key: "ram_used",
        label: "RAM",
        unit: " GB",
        extract: ram_used_gb,
        color: None,
    },
    OverlayMetric {
        key: "ram_pct",
        label: "RAM",
        unit: "%",
        extract: ram_pct,
        color: Some(ram_pct_color),
    },
    OverlayMetric {
        key: "net_up",
        label: "UP",
        unit: " Mbps",
        extract: |s| Some(s.net_up_mbps),
        color: None,
    },
    OverlayMetric {
        key: "net_down",
        label: "DOWN",
        unit: " Mbps",
        extract: |s| Some(s.net_down_mbps),
        color: None,
    },
    OverlayMetric {
        key: "net_ping",
        label: "PING",
        unit: " ms",
        extract: |s| s.net_ping_ms,
        color: None,
    },
    OverlayMetric {
        key: "disk_read",
        label: "READ",
        unit: " MB/s",
        extract: |s| Some(s.disk_read_mbps),
        color: None,
    },
    OverlayMetric {
        key: "disk_write",
        label: "WRITE",
        unit: " MB/s",
        extract: |s| Some(s.disk_write_mbps),
        color: None,
    },
    OverlayMetric {
        key: "battery_pct",
        label: "BATT",
        unit: "%",
        extract: battery_pct,
        color: Some(battery_color),
    },
];

/// The metric that is a small graph of frame times.
const FRAME_GRAPH: &str = "frame_graph";
/// The graph's width at the overlay's own font size.
const GRAPH_W: f32 = 58.0;
/// How many readings the graph holds: a minute, one a second.
const GRAPH_POINTS: usize = 60;

fn is_graph(m: &OverlayMetric) -> bool {
    m.key == FRAME_GRAPH
}

fn graph_width(font_size: f32) -> f32 {
    (GRAPH_W * font_size / CHIP_FONT_SIZE).round()
}

/// The frame times of the last minute, oldest first, and how many readings
/// in a row had none (no game in front).
static FRAME_TIMES: std::sync::Mutex<(std::collections::VecDeque<f32>, u8)> =
    std::sync::Mutex::new((std::collections::VecDeque::new(), 0));

/// Told each reading's frame time, once a second. A few readings without
/// one (the game closed, or went behind) empty the graph.
pub fn note_frame_time(ms: Option<f32>) {
    use crate::lock_ext::LockSafe;
    let mut g = FRAME_TIMES.lock_safe();
    match ms.filter(|m| m.is_finite() && *m > 0.0) {
        Some(ms) => {
            g.1 = 0;
            g.0.push_back(ms);
            while g.0.len() > GRAPH_POINTS {
                g.0.pop_front();
            }
        }
        None => {
            g.1 = g.1.saturating_add(1);
            if g.1 >= 3 {
                g.0.clear();
            }
        }
    }
}

fn frame_times() -> Vec<f32> {
    use crate::lock_ext::LockSafe;
    FRAME_TIMES.lock_safe().0.iter().copied().collect()
}

/// The graph's line inside `rect`: the newest reading at the right edge,
/// one step per reading, a longer frame higher. The top of the graph is a
/// little above the longest frame, and never under twice the usual one, so
/// a steady game draws a calm line low down and a stutter stands out.
fn graph_line(times: &[f32], rect: egui::Rect) -> Vec<egui::Pos2> {
    if times.len() < 2 {
        return Vec::new();
    }
    let mut sorted = times.to_vec();
    sorted.sort_by(f32::total_cmp);
    let usual = sorted[sorted.len() / 2];
    let longest = sorted[sorted.len() - 1];
    let top = (longest * 1.1).max(usual * 2.0).max(0.001);
    let step = rect.width() / (GRAPH_POINTS as f32 - 1.0);
    let first_x = rect.right() - step * (times.len() as f32 - 1.0);
    times
        .iter()
        .enumerate()
        .map(|(i, ms)| {
            egui::pos2(
                first_x + step * i as f32,
                rect.bottom() - rect.height() * (ms / top).clamp(0.0, 1.0),
            )
        })
        .collect()
}

fn find_metric(key: &str) -> Option<&'static OverlayMetric> {
    ALL_OVERLAY_METRICS.iter().find(|m| m.key == key)
}

/// Whether a metric reads as a whole number: frame rates, percentages,
/// temperatures, watts and clocks. Decimals there only flicker.
fn whole_number(m: &OverlayMetric) -> bool {
    m.key.starts_with("fps") || matches!(m.unit, "%" | "°C" | " W" | " MHz")
}

fn chip_value(m: &OverlayMetric, value: Option<f64>) -> String {
    match value {
        Some(v) if whole_number(m) => format!("{v:.0}{}", m.unit),
        Some(v) => format!("{v:.1}{}", m.unit),
        // Nothing to show yet (no game for FPS, no sensor for a
        // temperature): the cell shows its label alone, never dashes.
        None => String::new(),
    }
}

/// The widest value a metric shows in practice, used only to measure a
/// stable cell width (never drawn): wide enough that the cell doesn't
/// jump as values change, tight enough that there is no gap between a label
/// and a short value.
fn probe_value(m: &OverlayMetric) -> f64 {
    if m.key.starts_with("fps") {
        return 999.0;
    }
    match m.unit {
        "%" | "°C" => 100.0,
        " W" => 999.0,
        " MHz" => 9999.0,
        " MB" => 99999.0,
        " GHz" => 9.9,
        " ms" | " GB" => 99.9,
        _ => 999.9,
    }
}

/// The font the overlay draws in: its bold family when the app's fonts are
/// installed in `ctx` (and bold is on), else the default.
fn chip_font(ctx: &egui::Context, size: f32, bold: bool) -> egui::FontId {
    let name = egui::FontFamily::Name(crate::fonts::OVERLAY.into());
    if bold && ctx.fonts_mut(|f| f.definitions().families.contains_key(&name)) {
        egui::FontId::new(size, name)
    } else {
        egui::FontId::proportional(size)
    }
}

/// Metrics that follow each other with the same label share one cell, the
/// label shown once: "CPU 16% 45°C".
struct Group<'a> {
    label: &'static str,
    metrics: Vec<&'a OverlayMetric>,
}

fn groups<'a>(selected: &[&'a OverlayMetric]) -> Vec<Group<'a>> {
    let mut out: Vec<Group<'a>> = Vec::new();
    for m in selected {
        match out.last_mut() {
            Some(g) if g.label == m.label => g.metrics.push(m),
            _ => out.push(Group {
                label: m.label,
                metrics: vec![m],
            }),
        }
    }
    out
}

/// Space between a label and its values, between groups, and between rows,
/// for a font size.
fn gaps(font_size: f32) -> (f32, f32, f32) {
    let k = font_size / CHIP_FONT_SIZE;
    (LABEL_GAP * k, GROUP_GAP * k, ROW_GAP * k)
}

/// The width of each group's cell and the line height, with `value` giving
/// each metric's text.
fn group_widths(
    ctx: &egui::Context,
    groups: &[Group<'_>],
    font_id: &egui::FontId,
    value: impl Fn(&OverlayMetric) -> String,
) -> (Vec<f32>, f32) {
    let (label_gap, _, _) = gaps(font_id.size);
    let mut line_h = 0.0_f32;
    let widths = ctx.fonts_mut(|f| {
        groups
            .iter()
            .map(|g| {
                let label = f.layout_no_wrap(g.label.to_owned(), font_id.clone(), Color32::WHITE);
                line_h = line_h.max(label.size().y);
                let mut w = label.size().x;
                for m in &g.metrics {
                    if is_graph(m) {
                        w += label_gap + graph_width(font_id.size);
                        continue;
                    }
                    let v = f.layout_no_wrap(value(m), font_id.clone(), Color32::WHITE);
                    line_h = line_h.max(v.size().y);
                    w += label_gap + v.size().x;
                }
                w.ceil()
            })
            .collect()
    });
    (widths, line_h)
}

/// Width of each column: the widest cell among those that land in it
/// (row-major fill, `cols` per row; `0` = all on one row).
fn grid_column_widths(widths: &[f32], cols: usize) -> Vec<f32> {
    let cols = if cols == 0 { widths.len() } else { cols };
    let cols = cols.clamp(1, widths.len().max(1));
    let mut col_w = vec![0.0_f32; cols];
    for (i, w) in widths.iter().enumerate() {
        col_w[i % cols] = col_w[i % cols].max(*w);
    }
    col_w
}

/// The size of the text block for cells of `widths` laid out in `cols`
/// columns.
fn block_size(widths: &[f32], cols: usize, line_h: f32, font_size: f32) -> egui::Vec2 {
    if widths.is_empty() {
        return egui::vec2(0.0, line_h);
    }
    let (_, group_gap, row_gap) = gaps(font_size);
    let col_w = grid_column_widths(widths, cols);
    let rows = widths.len().div_ceil(col_w.len()) as f32;
    egui::vec2(
        col_w.iter().sum::<f32>() + group_gap * (col_w.len() as f32 - 1.0),
        line_h * rows + row_gap * (rows - 1.0),
    )
}

fn metric_color(
    th: &theme::AppTheme,
    latest: &PollStats,
    thresholds: &PanelThresholds,
    m: &OverlayMetric,
) -> Color32 {
    match m.color {
        Some(f) => f(latest, thresholds),
        None => th.stat_label,
    }
}

/// A value's colour on the overlay: the text colour, or amber/red past its
/// warning/critical level when the look asks for state colours.
fn value_color(
    th: &theme::AppTheme,
    latest: &PollStats,
    thresholds: &PanelThresholds,
    m: &OverlayMetric,
    look: &OverlayLook,
) -> Color32 {
    if look.state_colors {
        let c = metric_color(th, latest, thresholds, m);
        if c == crate::tempcolor::color_warn() || c == crate::tempcolor::color_hot() {
            return c;
        }
    }
    look.text
}

/// Whether the background is edged in red: only with warning colours on,
/// and then when a value is past its critical level.
fn frame_alerts(state_colors: bool, any_critical: impl FnOnce() -> bool) -> bool {
    state_colors && any_critical()
}

/// The background card's own inner padding around content, in window-local
/// px at the given `scale` — `[0.0, 0.0]` when `background` is off. Shared
/// by [`estimate_window_size`] (adds this to the content size to get the
/// window size) and `overlay_anchor_position` (subtracts it back out of the
/// window's outer-edge placement) so that an anchored overlay's *content*
/// stays at a fixed on-screen distance from the monitor edge whether or not
/// Background is on.
pub fn content_inset(look: &OverlayLook) -> egui::Vec2 {
    if look.background {
        egui::vec2(
            (pad_x(look) + look.flare_px()).round(),
            (FRAME_MARGIN_Y * look.scale.max(0.1)).round(),
        )
    } else {
        egui::Vec2::ZERO
    }
}

/// Space between the screen edge and a floating shape at the top or bottom
/// centre. Every shape there keeps its text the same distance from the
/// edge: a floating shape sits this far in, a shape attached to the edge
/// grows by it. Changing the shape never moves the numbers.
const EDGE_GAP: f32 = 6.0;

/// The extra window height at the screen edge (see [`EDGE_GAP`]).
pub fn edge_space(look: &OverlayLook) -> f32 {
    if look.background && look.centered {
        (EDGE_GAP * look.scale.max(0.1)).round()
    } else {
        0.0
    }
}

/// The background's padding beside the text, inside its rounded ends.
fn pad_x(look: &OverlayLook) -> f32 {
    let sc = look.scale.max(0.1);
    match look.drawn_shape() {
        Shape::Notch | Shape::Classic | Shape::Rounded => {
            (FRAME_MARGIN_X + look.radius * 0.35) * sc
        }
        Shape::Squircle => (FRAME_MARGIN_X + look.radius * 0.5) * sc,
        // The slanted sides need room of their own.
        Shape::Trapezoid => (FRAME_MARGIN_X + CHIP_FONT_SIZE * 0.9) * sc,
        // Half the height goes to the round end.
        Shape::Pill => (FRAME_MARGIN_X + CHIP_FONT_SIZE * 0.6) * sc,
        Shape::Square => FRAME_MARGIN_X * sc,
    }
}

/// The background's shape (`Settings::overlay_shape`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Attached to the screen edge, rounded on the other side, and flaring
    /// into the edge at both ends, like a laptop's notch.
    Notch,
    /// Attached to the screen edge with rounded outer corners and straight
    /// sides, like a phone's notch.
    Classic,
    /// Attached to the screen edge, narrowing away from it.
    Trapezoid,
    /// A floating capsule with fully round ends, like a phone's island.
    Pill,
    /// A floating card with smooth, continuous corners.
    Squircle,
    /// A floating card with round corners.
    Rounded,
    Square,
}

impl Shape {
    /// Every shape, in the order the picker shows them.
    pub const ALL: [Shape; 7] = [
        Shape::Notch,
        Shape::Classic,
        Shape::Trapezoid,
        Shape::Pill,
        Shape::Squircle,
        Shape::Rounded,
        Shape::Square,
    ];

    pub fn from_key(key: &str) -> Self {
        match key {
            "classic" => Self::Classic,
            "trapezoid" => Self::Trapezoid,
            "pill" | "island" => Self::Pill,
            "squircle" => Self::Squircle,
            "rounded" => Self::Rounded,
            "square" => Self::Square,
            _ => Self::Notch,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Notch => "notch",
            Self::Classic => "classic",
            Self::Trapezoid => "trapezoid",
            Self::Pill => "pill",
            Self::Squircle => "squircle",
            Self::Rounded => "rounded",
            Self::Square => "square",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Notch => "Notch",
            Self::Classic => "Classic notch",
            Self::Trapezoid => "Trapezoid",
            Self::Pill => "Island",
            Self::Squircle => "Squircle",
            Self::Rounded => "Rounded",
            Self::Square => "Square",
        }
    }

    /// Shapes that hang from the screen edge (top or bottom centre only).
    pub fn attached(self) -> bool {
        matches!(self, Self::Notch | Self::Classic | Self::Trapezoid)
    }

    /// Whether the Roundness setting changes this shape.
    pub fn has_radius(self) -> bool {
        matches!(
            self,
            Self::Notch | Self::Classic | Self::Squircle | Self::Rounded
        )
    }
}

/// How the overlay's background looks, from the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayLook {
    pub background: bool,
    pub shape: Shape,
    /// Background colour; `opacity` is its alpha.
    pub color: Color32,
    pub opacity: f32,
    pub radius: f32,
    pub flare: f32,
    /// Outline in this colour, if any.
    pub outline: Option<Color32>,
    pub scale: f32,
    /// Placed at the top or bottom centre, where shapes can attach to the
    /// screen edge.
    pub centered: bool,
    /// Placed against the top or bottom edge (any place but "free"): any
    /// shape can hang from it there.
    pub edge: bool,
    /// At the bottom edge instead of the top.
    pub from_bottom: bool,
    /// The text colour.
    pub text: Color32,
    /// Text in the bold cut.
    pub bold: bool,
    /// Values past their warning/critical level turn amber/red.
    pub state_colors: bool,
}

impl OverlayLook {
    pub fn from_settings(s: &tzt_core::settings::Settings, accent: Color32) -> Self {
        let [r, g, b] = s.overlay_color;
        Self {
            background: s.overlay_background,
            shape: Shape::from_key(&s.overlay_shape),
            color: Color32::from_rgb(r, g, b),
            opacity: s.overlay_opacity.clamp(0.05, 1.0) as f32,
            radius: s.overlay_radius.clamp(0.0, 40.0),
            flare: s.overlay_flare.clamp(0.0, 30.0),
            outline: s.overlay_outline.then_some(accent),
            // The overlay keeps its own size: the interface scale, which
            // enlarges every VANTA window, is taken back out of it.
            scale: s.overlay_scale.clamp(0.5, 2.0) as f32
                / tzt_core::settings::interface_scale(s.interface_scale),
            centered: s.overlay_anchor.ends_with("-center"),
            edge: s.overlay_anchor != "free",
            from_bottom: s.overlay_anchor.starts_with("bottom"),
            text: {
                let [r, g, b] = s.overlay_text_color;
                Color32::from_rgb(r, g, b)
            },
            bold: s.overlay_bold,
            state_colors: s.overlay_state_colors,
        }
    }

    /// The shape as drawn: one attached to the screen edge needs an edge;
    /// moved freely it is drawn as a rounded card.
    pub fn drawn_shape(&self) -> Shape {
        if self.shape.attached() && !self.edge {
            Shape::Rounded
        } else {
            self.shape
        }
    }

    /// The flare is only drawn on an attached notch with a background.
    fn flare_px(&self) -> f32 {
        if self.background && self.drawn_shape() == Shape::Notch {
            (self.flare * self.scale.max(0.1)).round()
        } else {
            0.0
        }
    }
}

/// Points along a rounded corner: a quarter turn around `center` from
/// `from` radians, `r` out. `smooth` bends it into a continuous
/// (superellipse) curve instead of a circle's.
fn corner(out: &mut Vec<egui::Pos2>, center: egui::Pos2, r: f32, from: f32, smooth: bool) {
    const STEPS: usize = 10;
    for i in 0..=STEPS {
        let a = from + i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
        let (s, c) = a.sin_cos();
        let (x, y) = if smooth {
            // |x|^n + |y|^n = 1 with n = 4: flatter sides, softer shoulder.
            const E: f32 = 2.0 / 4.0;
            (c.signum() * c.abs().powf(E), s.signum() * s.abs().powf(E))
        } else {
            (c, s)
        };
        out.push(egui::pos2(center.x + r * x, center.y + r * y));
    }
}

/// The outline of a rect with its own radius at each corner (nw, ne, se,
/// sw), clockwise from the top-left, as a convex polygon.
fn rounded_outline(rect: egui::Rect, radii: [f32; 4], smooth: bool) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let [nw, ne, se, sw] = radii;
    let mut pts = Vec::with_capacity(48);
    corner(
        &mut pts,
        egui::pos2(rect.left() + nw, rect.top() + nw),
        nw,
        PI,
        smooth,
    );
    corner(
        &mut pts,
        egui::pos2(rect.right() - ne, rect.top() + ne),
        ne,
        PI + FRAC_PI_2,
        smooth,
    );
    corner(
        &mut pts,
        egui::pos2(rect.right() - se, rect.bottom() - se),
        se,
        0.0,
        smooth,
    );
    corner(
        &mut pts,
        egui::pos2(rect.left() + sw, rect.bottom() - sw),
        sw,
        FRAC_PI_2,
        smooth,
    );
    // No repeated points, the closing one included: a zero-length edge
    // has no direction and breaks the anti-aliased fill.
    pts.dedup_by(|a, b| a.distance(*b) < 0.05);
    while pts.len() > 2 && pts[0].distance(pts[pts.len() - 1]) < 0.05 {
        pts.pop();
    }
    pts
}

/// A trapezoid with its long side on the screen edge, the far corners
/// gently rounded.
fn trapezoid_outline(rect: egui::Rect, from_bottom: bool, r: f32) -> Vec<egui::Pos2> {
    let slant = (rect.height() * 0.55).min(rect.width() / 4.0);
    let (edge_y, far_y) = if from_bottom {
        (rect.bottom(), rect.top())
    } else {
        (rect.top(), rect.bottom())
    };
    let r = r.min(slant);
    // The far corners, each cut by `r` along both of its sides.
    let far_l = egui::pos2(rect.left() + slant, far_y);
    let far_r = egui::pos2(rect.right() - slant, far_y);
    let edge_l = egui::pos2(rect.left(), edge_y);
    let edge_r = egui::pos2(rect.right(), edge_y);
    let mut pts = vec![edge_l];
    for (c, prev, next) in [(far_l, edge_l, far_r), (far_r, far_l, edge_r)] {
        let a = c + (prev - c).normalized() * r;
        let b = c + (next - c).normalized() * r;
        // A quadratic curve through the corner.
        for i in 0..=8 {
            let t = i as f32 / 8.0;
            let p = a.to_vec2() * (1.0 - t) * (1.0 - t)
                + c.to_vec2() * 2.0 * t * (1.0 - t)
                + b.to_vec2() * t * t;
            pts.push(p.to_pos2());
        }
    }
    pts.push(edge_r);
    if from_bottom {
        pts.reverse();
    }
    pts
}

/// Paints the background into `rect` (the shape's own rect, flare
/// included).
fn paint_background(painter: &egui::Painter, rect: egui::Rect, look: &OverlayLook, alert: bool) {
    use egui::epaint::{Mesh, PathShape, PathStroke};
    let fill = theme::premul(look.color, look.opacity);
    let sc = look.scale.max(0.1);
    let flare = look.flare_px();
    let body = egui::Rect::from_min_max(
        egui::pos2(rect.left() + flare, rect.top()),
        egui::pos2(rect.right() - flare, rect.bottom()),
    );
    let half = body.height() / 2.0;
    let r = (look.radius * sc).min(half).min(body.width() / 2.0);
    let shape = look.drawn_shape();
    let outline_pts = match shape {
        Shape::Notch | Shape::Classic if look.from_bottom => {
            rounded_outline(body, [r, r, 0.0, 0.0], false)
        }
        Shape::Notch | Shape::Classic => rounded_outline(body, [0.0, 0.0, r, r], false),
        Shape::Trapezoid => trapezoid_outline(body, look.from_bottom, r.max(3.0 * sc)),
        Shape::Pill => rounded_outline(body, [half; 4], false),
        Shape::Squircle => {
            let r = (look.radius * sc * 1.6).min(half);
            rounded_outline(body, [r; 4], true)
        }
        Shape::Rounded => rounded_outline(body, [r; 4], false),
        Shape::Square => rounded_outline(body, [0.0; 4], false),
    };
    painter.add(egui::Shape::convex_polygon(
        outline_pts.clone(),
        fill,
        Stroke::NONE,
    ));

    // The flare: a concave quarter circle on each side joining the notch to
    // the screen edge, drawn as a triangle fan from the corner it fills.
    if flare >= 1.0 {
        const STEPS: usize = 12;
        let edge_y = if look.from_bottom {
            rect.bottom()
        } else {
            rect.top()
        };
        let dir = if look.from_bottom { -1.0 } else { 1.0 };
        for side in [-1.0_f32, 1.0] {
            // The body's corner against the screen edge, on this side.
            let corner_x = if side < 0.0 {
                body.left()
            } else {
                body.right()
            };
            let center = egui::pos2(corner_x + side * flare, edge_y + dir * flare);
            let mut mesh = Mesh::default();
            mesh.colored_vertex(egui::pos2(corner_x, edge_y), fill);
            let mut arc = Vec::with_capacity(STEPS + 1);
            for i in 0..=STEPS {
                let t = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
                // From the screen edge (away from the body) to the body's side.
                let p = egui::pos2(
                    center.x - side * flare * t.sin(),
                    center.y - dir * flare * t.cos(),
                );
                arc.push(p);
                mesh.colored_vertex(p, fill);
            }
            for i in 1..=STEPS as u32 {
                mesh.add_triangle(0, i, i + 1);
            }
            painter.add(mesh);
            // Anti-aliased curve over the fan's hard edge.
            painter.add(PathShape::line(arc, PathStroke::new(1.0, fill)));
        }
    }

    let outline = if alert {
        Some(crate::tempcolor::color_hot())
    } else {
        look.outline
    };
    if let Some(color) = outline {
        let stroke = Stroke::new(1.0, color.gamma_multiply(0.9));
        if shape.attached() {
            // No line along the screen edge itself.
            let edge_y = if look.from_bottom {
                body.bottom()
            } else {
                body.top()
            };
            let open: Vec<egui::Pos2> = outline_pts
                .into_iter()
                .filter(|p| (p.y - edge_y).abs() > 0.5)
                .collect();
            painter.add(PathShape::line(open, stroke));
        } else {
            painter.add(PathShape::closed_line(outline_pts, stroke));
        }
    }
}

/// Draws a small picture of `shape` into `rect`, for the shape picker: the
/// screen edge along the top and the shape hanging from or floating below it.
pub fn paint_shape_preview(
    painter: &egui::Painter,
    rect: egui::Rect,
    shape: Shape,
    fill: Color32,
    text: Color32,
) {
    let look = OverlayLook {
        background: true,
        shape,
        color: fill,
        opacity: 1.0,
        radius: 12.0,
        flare: 7.0,
        outline: None,
        scale: 0.7,
        centered: true,
        edge: true,
        from_bottom: false,
        text,
        bold: true,
        state_colors: false,
    };
    let inset = content_inset(&look);
    let gap = edge_space(&look);
    let text_w = rect.width() * 0.42;
    let text_h = 8.0;
    let w = text_w + 2.0 * inset.x;
    let h = text_h + 2.0 * inset.y + gap;
    let left = rect.center().x - w / 2.0;
    let shape_rect = if shape.attached() {
        egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(w, h))
    } else {
        egui::Rect::from_min_size(egui::pos2(left, rect.top() + gap), egui::vec2(w, h - gap))
    };
    paint_background(painter, shape_rect, &look, false);
    // Two "values" as rounded bars where the numbers would be.
    let ty = rect.top() + gap + inset.y;
    let tl = rect.center().x - text_w / 2.0;
    for (x, bw) in [(0.0, 0.42), (0.55, 0.45)] {
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(tl + text_w * x, ty + 1.0),
                egui::vec2(text_w * bw, text_h - 2.0),
            ),
            CornerRadius::same(2),
            text.gamma_multiply(0.85),
        );
    }
}

/// The overlay window's size for a metric selection, layout and look:
/// big enough for every value at its widest ([`probe_value`]), so the
/// window never has to resize as values change. The background drawn in it
/// hugs the text actually shown; the rest of the window is clear.
pub fn estimate_window_size(
    ctx: &egui::Context,
    metrics: &[String],
    columns: usize,
    look: &OverlayLook,
) -> egui::Vec2 {
    let sc = look.scale.max(0.1);
    let selected: Vec<&OverlayMetric> = metrics.iter().filter_map(|k| find_metric(k)).collect();
    let content = if selected.is_empty() {
        egui::vec2(60.0 * sc, CHIP_FONT_SIZE * sc * 1.3)
    } else {
        let font_id = chip_font(ctx, CHIP_FONT_SIZE * sc, look.bold);
        let groups = groups(&selected);
        let (widths, line_h) = group_widths(ctx, &groups, &font_id, |m| {
            chip_value(m, Some(probe_value(m)))
        });
        block_size(&widths, columns, line_h, font_id.size)
    };
    (content + 2.0 * content_inset(look) + egui::vec2(0.0, edge_space(look))).ceil()
}

/// Result of drawing one overlay frame: the drawn rect and the drag
/// interaction over it (the caller decides what a drag/drag-stop means —
/// e.g. sending `ViewportCommand::StartDrag` and persisting a new position).
pub struct OverlayResponse {
    pub rect: egui::Rect,
    pub response: egui::Response,
    /// The room under the numbers while the island is open (see `grow`),
    /// for its content.
    pub body: Option<egui::Rect>,
}

/// Draws the overlay into the whole of `ui` (its own window): the text
/// block placed by `anchor` (centred for the centre places, against the
/// side otherwise; against the top, or the bottom for the bottom places),
/// with the background hugging it. When the text gets wider or narrower the
/// background follows smoothly.
pub fn draw_overlay(
    ui: &mut egui::Ui,
    th: &theme::AppTheme,
    latest: &PollStats,
    thresholds: &PanelThresholds,
    metrics: &[String],
    columns: usize,
    anchor: &str,
    look: &OverlayLook,
    grow: egui::Vec2,
) -> OverlayResponse {
    // The island (a notch at the top that opens on hover): the background
    // grows to at least `grow.x` wide and `grow.y` taller, with rounder
    // corners as it opens.
    let opened;
    let look = if grow.y > 0.5 {
        opened = OverlayLook {
            radius: look.radius + (grow.y / 5.0).min(12.0),
            ..*look
        };
        &opened
    } else {
        look
    };
    let sc = look.scale.max(0.1);
    let selected: Vec<&OverlayMetric> = metrics.iter().filter_map(|k| find_metric(k)).collect();
    let area = ui.available_rect_before_wrap();
    let font_id = chip_font(ui.ctx(), CHIP_FONT_SIZE * sc, look.bold);
    let (label_gap, group_gap, row_gap) = gaps(font_id.size);
    let groups = groups(&selected);

    // Lay out every piece of text once, coloured.
    let label_color = look.text.gamma_multiply(0.85);
    enum Piece {
        Text(std::sync::Arc<egui::Galley>),
        /// The frame times to draw, and the line's colour.
        Graph(Vec<f32>, Color32),
    }
    impl Piece {
        fn width(&self, font_size: f32) -> f32 {
            match self {
                Piece::Text(g) => g.size().x,
                Piece::Graph(..) => graph_width(font_size),
            }
        }
    }
    struct Cell {
        pieces: Vec<Piece>,
        width: f32,
    }
    let mut line_h = 0.0_f32;
    let cells: Vec<Cell> = ui.ctx().fonts_mut(|f| {
        groups
            .iter()
            .map(|g| {
                let mut pieces = vec![Piece::Text(f.layout_no_wrap(
                    g.label.to_owned(),
                    font_id.clone(),
                    label_color,
                ))];
                for m in &g.metrics {
                    if is_graph(m) {
                        // Nothing to draw yet: the cell shows its label alone.
                        let times = frame_times();
                        if times.len() >= 2 && (m.extract)(latest).is_some() {
                            let colour = value_color(th, latest, thresholds, m, look);
                            pieces.push(Piece::Graph(times, colour));
                        }
                        continue;
                    }
                    let text = chip_value(m, (m.extract)(latest));
                    if text.is_empty() {
                        continue;
                    }
                    pieces.push(Piece::Text(f.layout_no_wrap(
                        text,
                        font_id.clone(),
                        value_color(th, latest, thresholds, m, look),
                    )));
                }
                let width = pieces.iter().map(|p| p.width(font_id.size)).sum::<f32>()
                    + label_gap * (pieces.len() as f32 - 1.0);
                for p in &pieces {
                    if let Piece::Text(g) = p {
                        line_h = line_h.max(g.size().y);
                    }
                }
                Cell {
                    pieces,
                    width: width.ceil(),
                }
            })
            .collect()
    });
    if cells.is_empty() {
        line_h = (CHIP_FONT_SIZE * sc * 1.3).round();
    }
    let widths: Vec<f32> = cells.iter().map(|c| c.width).collect();
    let block = block_size(&widths, columns, line_h, font_id.size);
    let col_w = grid_column_widths(&widths, columns);

    // The background's width follows the text, but holds the widest it
    // was lately: readings gain and lose a digit all the time (9% to 10%
    // and back), and following each one would redraw the overlay ten
    // times a second for a move nobody can see. The few changes left are
    // eased so the background doesn't jump.
    let inset = content_inset(look);
    let gap = edge_space(look);
    let text_w = block.x + 2.0 * inset.x;
    let held_id = ui.scope_id().with((
        "overlay_bg_held",
        cells.len(),
        columns,
        font_id.size.to_bits(),
    ));
    let now = ui.input(|i| i.time);
    let want_w = text_w.min(area.width());
    let held = ui.ctx().data_mut(|d| {
        let held = d.get_temp_mut_or(held_id, (want_w, now));
        *held = held_width(*held, want_w, now);
        held.0
    });
    let eased_w = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with("overlay_bg_w"), held, 0.12);
    let bg_w = eased_w.max(grow.x).min(area.width());
    let text_h = block.y + 2.0 * inset.y;
    let x = if anchor.contains("right") {
        area.right() - bg_w
    } else if anchor.contains("center") || anchor == "free" {
        area.center().x - bg_w / 2.0
    } else {
        area.left()
    };
    // The text sits `gap` in from the screen edge whatever the shape: an
    // attached shape covers the gap, a floating one leaves it clear.
    let attached = look.drawn_shape().attached() && look.background;
    let (bg_top, bg_h) = if look.from_bottom {
        // At the bottom the island opens upwards, above the numbers.
        let bottom = area.bottom() - if attached { 0.0 } else { gap };
        let h = text_h + if attached { gap } else { 0.0 } + grow.y;
        (bottom - h, h)
    } else {
        let top = area.top() + if attached { 0.0 } else { gap };
        (top, text_h + if attached { gap } else { 0.0 } + grow.y)
    };
    let bg = egui::Rect::from_min_size(
        egui::pos2(x.round(), bg_top.round()),
        egui::vec2(bg_w.round(), bg_h.min(area.height())),
    );
    let text_top = if look.from_bottom {
        area.bottom() - gap - inset.y - block.y
    } else {
        area.top() + gap + inset.y
    };

    if look.background {
        // With warning colours on, a value past its critical level edges
        // the background in red.
        let alert = frame_alerts(look.state_colors, || {
            selected.iter().any(|m| {
                m.color.is_some()
                    && metric_color(th, latest, thresholds, m) == crate::tempcolor::color_hot()
            })
        });
        paint_background(ui.painter(), bg, look, alert);
    }

    // The text, centred in the background.
    let painter = ui.painter();
    let left = (bg.center().x - block.x / 2.0).round();
    let mut top = text_top.round();
    for row in cells.chunks(col_w.len().max(1)) {
        let mut cx = left;
        for (c, cell) in row.iter().enumerate() {
            let mut px = cx;
            for piece in &cell.pieces {
                match piece {
                    Piece::Text(galley) => {
                        let py = top + ((line_h - galley.size().y) / 2.0).round();
                        painter.galley(egui::pos2(px.round(), py), galley.clone(), look.text);
                    }
                    Piece::Graph(times, colour) => {
                        // A little shorter than the text, centred on its line.
                        let h = (line_h * 0.8).round();
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(px.round(), top + ((line_h - h) / 2.0).round()),
                            egui::vec2(graph_width(font_id.size), h),
                        );
                        painter.line_segment(
                            [rect.left_bottom(), rect.right_bottom()],
                            egui::Stroke::new(1.0, colour.gamma_multiply(0.22)),
                        );
                        painter.add(egui::Shape::line(
                            graph_line(times, rect),
                            egui::Stroke::new((1.3 * sc).max(1.0), *colour),
                        ));
                    }
                }
                px += piece.width(font_id.size) + label_gap;
            }
            cx += col_w.get(c).copied().unwrap_or(cell.width) + group_gap;
        }
        top += line_h + row_gap;
    }

    let body = (grow.y > 0.5).then(|| {
        let flare = look.flare_px();
        if look.from_bottom {
            egui::Rect::from_min_max(
                egui::pos2(bg.left() + flare, bg.top()),
                egui::pos2(bg.right() - flare, text_top - inset.y),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(bg.left() + flare, text_top + block.y + inset.y),
                egui::pos2(bg.right() - flare, bg.bottom()),
            )
        }
    });
    let drag_id = ui.scope_id().with("overlay_drag_sense");
    let response = ui.interact(bg, drag_id, egui::Sense::drag());
    ui.allocate_rect(area, egui::Sense::hover());
    OverlayResponse {
        rect: bg,
        response,
        body,
    }
}

/// A battery level's colour: accent while charging, then ok / warn / hot by
/// the thresholds.
fn charge_color(pct: u8, charging: bool, charge_warn: u8, charge_crit: u8) -> egui::Color32 {
    if charging {
        return crate::theme::C_ACCENT;
    }
    if pct >= charge_warn {
        crate::tempcolor::color_ok()
    } else if pct >= charge_crit {
        crate::tempcolor::color_warn()
    } else {
        crate::tempcolor::color_hot()
    }
}

/// How long the background keeps a width its text no longer fills.
const HOLD_WIDTH_SECS: f64 = 12.0;

/// The background's width and when its text last filled it: it grows at
/// once, and narrows only after the text has been narrower for
/// [`HOLD_WIDTH_SECS`].
fn held_width(held: (f32, f64), want: f32, now: f64) -> (f32, f64) {
    let (width, filled_at) = held;
    if want >= width - 0.5 {
        (want.max(width), now)
    } else if now - filled_at >= HOLD_WIDTH_SECS || now < filled_at {
        (want, now)
    } else {
        (width, filled_at)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_background_holds_its_width_while_a_reading_gains_and_loses_a_digit() {
        use super::{held_width, HOLD_WIDTH_SECS};
        // Wider text is followed at once.
        let mut held = held_width((338.0, 0.0), 346.0, 1.0);
        assert_eq!(held, (346.0, 1.0));
        // A digit lost and gained each second: the width never moves.
        for s in 2..40 {
            let want = if s % 2 == 0 { 338.0 } else { 346.0 };
            held = held_width(held, want, f64::from(s));
            assert_eq!(held.0, 346.0, "second {s}");
        }
        // Narrower for good: followed once the hold is over, not before.
        let since = held.1;
        held = held_width(held, 300.0, since + HOLD_WIDTH_SECS - 0.1);
        assert_eq!(held.0, 346.0);
        held = held_width(held, 300.0, since + HOLD_WIDTH_SECS);
        assert_eq!(held, (300.0, since + HOLD_WIDTH_SECS));
        // A clock that went back never leaves it stuck wide.
        assert_eq!(held_width((346.0, 100.0), 300.0, 5.0), (300.0, 5.0));
    }

    use super::*;
    use crate::tempcolor::{color_hot, color_ok, color_warn};

    #[test]
    fn the_red_frame_shows_only_with_warning_colours_on() {
        assert!(frame_alerts(true, || true));
        assert!(!frame_alerts(true, || false));
        assert!(!frame_alerts(false, || true));
    }

    #[test]
    fn every_metric_extractor_runs_against_default_stats() {
        let stats = PollStats::default();
        for m in ALL_OVERLAY_METRICS {
            // Must not panic; a default (mostly zeroed) snapshot is a valid input.
            let _ = (m.extract)(&stats);
        }
    }

    #[test]
    fn the_graph_draws_the_newest_frame_at_the_right_and_a_stutter_high() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 10.0), egui::vec2(59.0, 10.0));
        assert!(graph_line(&[7.0], rect).is_empty());
        let mut times = vec![7.0_f32; 30];
        times[20] = 40.0;
        let line = graph_line(&times, rect);
        assert_eq!(line.len(), 30);
        assert!((line[29].x - rect.right()).abs() < 0.01);
        // One step per reading, so a short history starts part way in.
        assert!((line[0].x - (rect.right() - 29.0)).abs() < 0.01);
        // The stutter is the highest point; steady frames sit low.
        let highest = line.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        assert_eq!(line[20].y, highest);
        assert!(line[0].y > rect.center().y);
        assert!(line.iter().all(|p| rect.expand(0.01).contains(*p)));
        // A steady game: a calm line in the lower half.
        let calm = graph_line(&[7.0; 60], rect);
        assert!((calm[0].x - rect.left()).abs() < 0.01);
        assert!(calm.iter().all(|p| (p.y - rect.center().y).abs() < 0.01));
    }

    #[test]
    fn the_graph_empties_when_the_game_is_gone() {
        for _ in 0..70 {
            note_frame_time(Some(8.0));
        }
        assert_eq!(frame_times().len(), GRAPH_POINTS);
        note_frame_time(None);
        note_frame_time(Some(f32::NAN));
        assert_eq!(frame_times().len(), GRAPH_POINTS);
        note_frame_time(None);
        assert!(frame_times().is_empty());
    }

    #[test]
    fn keys_are_unique() {
        let mut keys: Vec<&str> = ALL_OVERLAY_METRICS.iter().map(|m| m.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(
            keys.len(),
            ALL_OVERLAY_METRICS.len(),
            "duplicate metric key"
        );
    }

    #[test]
    fn cpu_load_extractor_reads_the_raw_percentage() {
        let mut stats = PollStats::default();
        stats.cpu_load = 42;
        let m = find_metric("cpu_load").unwrap();
        assert_eq!((m.extract)(&stats), Some(42.0));
    }

    #[test]
    fn cpu_freq_extractor_converts_mhz_to_ghz_and_hides_zero() {
        let mut stats = PollStats::default();
        assert_eq!(
            cpu_freq_ghz(&stats),
            None,
            "0 MHz means unavailable, not 0 GHz"
        );
        stats.cpu_freq_mhz = 3500.0;
        assert_eq!(cpu_freq_ghz(&stats), Some(3.5));
    }

    #[test]
    fn ram_pct_extractor_divides_used_by_total() {
        let mut stats = PollStats::default();
        assert_eq!(ram_pct(&stats), None, "zero total must not divide by zero");
        stats.ram_used = 50;
        stats.ram_total = 200;
        assert_eq!(ram_pct(&stats), Some(25.0));
    }

    #[test]
    fn gpu_vram_pct_extractor_requires_both_fields() {
        let mut stats = PollStats::default();
        assert_eq!(gpu_vram_pct(&stats), None);
        stats.gpu_vram_used_mb = Some(1024.0);
        assert_eq!(gpu_vram_pct(&stats), None, "total still missing");
        stats.gpu_vram_total_mb = Some(4096.0);
        assert_eq!(gpu_vram_pct(&stats), Some(25.0));
    }

    #[test]
    fn find_metric_returns_none_for_unknown_key() {
        assert!(find_metric("not_a_real_key").is_none());
    }

    #[test]
    fn cpu_load_color_uses_the_dedicated_load_threshold_not_the_temp_one() {
        // cpu_load is a percentage — it must not be colored by `thresholds.cpu`
        // (a °C threshold), only by the separate `thresholds.cpu_load`.
        let mut stats = PollStats::default();
        let mut t = PanelThresholds::default();
        t.cpu = (10, 20); // deliberately tiny, so a bug reusing it would show red
        t.cpu_load = (80, 95);
        stats.cpu_load = 50;
        assert_eq!(cpu_load_color(&stats, &t), color_ok());
        stats.cpu_load = 96;
        assert_eq!(cpu_load_color(&stats, &t), color_hot());
    }

    #[test]
    fn gpu_load_color_uses_the_dedicated_load_threshold_not_the_temp_one() {
        let mut stats = PollStats::default();
        let mut t = PanelThresholds::default();
        t.gpu = (10, 20);
        t.gpu_load = (80, 95);
        stats.gpu_load = Some(50.0);
        assert_eq!(gpu_load_color(&stats, &t), color_ok());
        stats.gpu_load = Some(96.0);
        assert_eq!(gpu_load_color(&stats, &t), color_hot());
    }

    #[test]
    fn ram_pct_color_follows_the_usage_threshold() {
        let mut stats = PollStats::default();
        let mut t = PanelThresholds::default();
        t.ram_load = (80, 95);
        stats.ram_used = 70;
        stats.ram_total = 100; // 70% usage — must not read as critical
        assert_eq!(ram_pct_color(&stats, &t), color_ok());
        stats.ram_used = 96;
        assert_eq!(ram_pct_color(&stats, &t), color_hot());
    }

    #[test]
    fn battery_color_is_inverted_low_charge_is_bad() {
        let mut stats = PollStats::default();
        let t = PanelThresholds::default(); // battery: warn=20, crit=10
        stats.battery_charge_pct = Some(50);
        stats.battery_charging = Some(false);
        assert_eq!(battery_color(&stats, &t), color_ok());
        stats.battery_charge_pct = Some(15);
        assert_eq!(battery_color(&stats, &t), color_warn());
        stats.battery_charge_pct = Some(5);
        assert_eq!(battery_color(&stats, &t), color_hot());
    }

    #[test]
    fn battery_color_charging_overrides_to_accent_regardless_of_level() {
        let mut stats = PollStats::default();
        let t = PanelThresholds::default();
        stats.battery_charge_pct = Some(5); // would be critical if discharging
        stats.battery_charging = Some(true);
        assert_eq!(battery_color(&stats, &t), theme::C_ACCENT);
    }

    #[test]
    fn battery_color_unknown_when_no_reading() {
        let stats = PollStats::default();
        let t = PanelThresholds::default();
        assert_eq!(battery_color(&stats, &t), color_unknown());
    }

    #[test]
    fn estimate_window_size_zero_metrics_is_not_zero_sized() {
        // A user can save an empty metric list — the overlay must still be a
        // recoverable, visible (if empty) window, not a 0x0 one.
        let ctx = egui::Context::default();
        let size = estimate_window_size(&ctx, &[], 0, &look(true));
        assert!(size.x > 0.0 && size.y > 0.0);
    }

    /// `Fonts` aren't loaded on a fresh `Context` until its first pass —
    /// `estimate_window_size` needs real font metrics, so tests that
    /// exercise the non-empty-metrics path must run one empty pass first.
    fn look(background: bool) -> OverlayLook {
        OverlayLook {
            background,
            shape: Shape::Rounded,
            color: Color32::BLACK,
            opacity: 0.85,
            radius: 6.0,
            flare: 0.0,
            outline: None,
            scale: 1.0,
            centered: false,
            edge: false,
            from_bottom: false,
            text: Color32::WHITE,
            bold: true,
            state_colors: true,
        }
    }

    #[test]
    fn a_notch_is_wider_by_its_flare() {
        let ctx = ctx_with_fonts();
        let m = vec!["cpu_load".to_string()];
        let centered = OverlayLook {
            centered: true,
            edge: true,
            ..look(true)
        };
        let rounded = estimate_window_size(&ctx, &m, 0, &centered);
        let notch = estimate_window_size(
            &ctx,
            &m,
            0,
            &OverlayLook {
                shape: Shape::Notch,
                flare: 10.0,
                ..centered
            },
        );
        assert!(notch.x >= rounded.x + 20.0, "{notch:?} vs {rounded:?}");
        assert_eq!(notch.y, rounded.y);
    }

    #[test]
    fn every_shape_keeps_the_same_height_at_the_top_centre() {
        // Changing the shape must never move the numbers up or down.
        let ctx = ctx_with_fonts();
        let m = vec!["fps".to_string(), "cpu_load".to_string()];
        let heights: Vec<f32> = Shape::ALL
            .iter()
            .map(|&shape| {
                estimate_window_size(
                    &ctx,
                    &m,
                    0,
                    &OverlayLook {
                        shape,
                        centered: true,
                        ..look(true)
                    },
                )
                .y
            })
            .collect();
        assert!(heights.windows(2).all(|w| w[0] == w[1]), "{heights:?}");
    }

    #[test]
    fn shape_keys_round_trip() {
        for shape in Shape::ALL {
            assert_eq!(Shape::from_key(shape.key()), shape);
        }
        assert_eq!(Shape::from_key("island"), Shape::Pill);
        assert_eq!(Shape::from_key("nonsense"), Shape::Notch);
    }

    #[test]
    fn an_attached_shape_in_a_corner_is_a_card() {
        let l = OverlayLook {
            shape: Shape::Trapezoid,
            ..look(true)
        };
        assert_eq!(l.drawn_shape(), Shape::Rounded);
        assert_eq!(edge_space(&l), 0.0);
        // In a corner it stays what was picked.
        let corner = OverlayLook { edge: true, ..l };
        assert_eq!(corner.drawn_shape(), Shape::Trapezoid);
    }

    #[test]
    fn outlines_are_closed_and_inside_their_rect() {
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(120.0, 24.0));
        for smooth in [false, true] {
            let pts = rounded_outline(r, [8.0; 4], smooth);
            assert!(pts.len() > 8);
            // A capsule's two halves meet without a repeated point.
            let pill = rounded_outline(r, [12.0; 4], smooth);
            assert!(pill.windows(2).all(|w| w[0].distance(w[1]) >= 0.05));
            assert!(pill[0].distance(pill[pill.len() - 1]) >= 0.05);
            assert!(pts.iter().all(|p| r.expand(0.01).contains(*p)), "{pts:?}");
        }
        for from_bottom in [false, true] {
            let pts = trapezoid_outline(r, from_bottom, 4.0);
            assert!(pts.iter().all(|p| r.expand(0.01).contains(*p)));
        }
    }

    #[test]
    fn frame_rates_show_as_whole_numbers() {
        let fps = find_metric("fps").unwrap();
        assert_eq!(chip_value(fps, Some(143.6)), "144");
        assert_eq!(chip_value(fps, None), "");
        let temp = find_metric("cpu_temp").unwrap();
        assert_eq!(chip_value(temp, Some(61.4)), "61°C");
        assert_eq!(chip_value(temp, None), "");
        let ram = find_metric("ram_used").unwrap();
        assert_eq!(chip_value(ram, Some(7.06)), "7.1 GB");
    }

    fn ctx_with_fonts() -> egui::Context {
        let ctx = egui::Context::default();
        // egui 0.37 asserts (debug) that a pass's texture deltas are handled;
        // the font atlas upload is of no interest here.
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        ctx
    }

    #[test]
    fn estimate_window_size_one_row_widens_with_more_metrics() {
        let ctx = ctx_with_fonts();
        let one = estimate_window_size(&ctx, &["cpu_load".to_string()], 0, &look(true));
        let four = estimate_window_size(
            &ctx,
            &[
                "cpu_load".to_string(),
                "cpu_temp".to_string(),
                "gpu_load".to_string(),
                "gpu_temp".to_string(),
            ],
            0,
            &look(true),
        );
        assert_eq!(one.y, four.y, "one-row layout keeps a single row height");
        assert!(four.x > one.x, "more metrics must widen a one-row strip");
    }

    #[test]
    fn estimate_window_size_background_adds_margin() {
        let ctx = ctx_with_fonts();
        let metrics = vec!["cpu_load".to_string()];
        let with_bg = estimate_window_size(&ctx, &metrics, 0, &look(true));
        let without_bg = estimate_window_size(&ctx, &metrics, 0, &look(false));
        assert!(with_bg.x > without_bg.x);
        assert!(with_bg.y > without_bg.y);
    }

    #[test]
    fn grid_column_widths_take_the_widest_cell_per_column() {
        // Row-major: [a b] / [c d] / [e]
        let w = [10.0, 30.0, 25.0, 5.0, 12.0];
        assert_eq!(grid_column_widths(&w, 2), vec![25.0, 30.0]);
        assert_eq!(grid_column_widths(&w, 1), vec![30.0]);
        assert_eq!(grid_column_widths(&w, 0), w.to_vec(), "0 = one row");
        assert_eq!(
            grid_column_widths(&w[..2], 4),
            vec![10.0, 30.0],
            "never more columns than metrics"
        );
    }

    #[test]
    fn estimate_window_size_grid_column_count_trades_width_for_height() {
        let ctx = ctx_with_fonts();
        let metrics: Vec<String> = ["cpu_load", "gpu_load", "ram_pct", "fps"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let two = estimate_window_size(&ctx, &metrics, 2, &look(true));
        let four = estimate_window_size(&ctx, &metrics, 4, &look(true));
        assert!(four.x > two.x);
        assert!(four.y < two.y);
    }
}
