//! Compact click-through overlay mode (issue #183): a metric registry plus a
//! small renderer for a corner-anchored or free-dragged strip of chosen
//! metrics, meant to sit over a game without stealing input.

use crate::dashboard::PanelThresholds;
use crate::panels::battery::charge_color;
use crate::tempcolor::{color_unknown, temp_color};
use crate::theme;
use crate::PollStats;
use eframe::egui;
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke};

const GIB: f64 = 1_073_741_824.0;

/// Chip label/value font size at `scale == 1.0`.
const CHIP_FONT_SIZE: f32 = 13.0;
/// `draw_overlay`'s background frame margin at `scale == 1.0` — kept as
/// constants (not literals) so the frame's actual margin and
/// `estimate_window_size`'s prediction of it can never drift apart.
const FRAME_MARGIN_X: f32 = 10.0;
const FRAME_MARGIN_Y: f32 = 3.0;
/// Space between a label and its value, at scale 1.
const LABEL_GAP: f32 = 5.0;

/// Horizontal space a grid column divider takes (line centred in it), at scale 1.
const GRID_DIVIDER_W: f32 = 13.0;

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

fn gpu_hotspot_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(s.gpu_hotspot, t.gpu_hotspot.0, t.gpu_hotspot.1)
}

fn gpu_mem_temp_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    temp_color(s.gpu_mem_temp, t.gpu_mem.0, t.gpu_mem.1)
}

fn ram_pct_color(s: &PollStats, t: &PanelThresholds) -> Color32 {
    // `t.ram` is RAM *temperature* (°C) — a usage percentage needs its own
    // threshold, same reasoning as cpu_load/gpu_load above. Reusing `t.ram`
    // here previously meant normal RAM usage (e.g. 70%) coincidentally read
    // as "critical" against a 70°C-designed cutoff.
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
        key: "gpu_hotspot",
        label: "HOTSPOT",
        unit: "°C",
        extract: |s| s.gpu_hotspot,
        color: Some(gpu_hotspot_color),
    },
    OverlayMetric {
        key: "gpu_mem_temp",
        label: "VRAM",
        unit: "°C",
        extract: |s| s.gpu_mem_temp,
        color: Some(gpu_mem_temp_color),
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

fn find_metric(key: &str) -> Option<&'static OverlayMetric> {
    ALL_OVERLAY_METRICS.iter().find(|m| m.key == key)
}

/// A chip's label and value text — `draw_chip_row` draws them and
/// `probe_widths` measures them (with a fixed probe value), so the two can
/// never disagree about what text is being sized.
fn chip_label(m: &OverlayMetric) -> String {
    m.label.to_string()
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
        // The unit tells two metrics with the same label apart (CPU % and
        // CPU °C) even before they have a value.
        None => format!("--{}", m.unit),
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

/// Text width of each metric's cell at its [`probe_value`], plus the
/// tallest line height — the stable, value-independent sizes both the window
/// estimate and the drawn column widths are derived from.
fn probe_widths(
    ctx: &egui::Context,
    selected: &[&OverlayMetric],
    font_id: &egui::FontId,
) -> (Vec<f32>, f32) {
    let mut line_h = 0.0_f32;
    let gap = LABEL_GAP * font_id.size / CHIP_FONT_SIZE;
    let widths = ctx.fonts_mut(|f| {
        selected
            .iter()
            .map(|m| {
                let label = f.layout_no_wrap(chip_label(m), font_id.clone(), Color32::WHITE);
                let value = f.layout_no_wrap(
                    chip_value(m, Some(probe_value(m))),
                    font_id.clone(),
                    Color32::WHITE,
                );
                line_h = line_h.max(label.size().y).max(value.size().y);
                (label.size().x + gap + value.size().x).ceil()
            })
            .collect()
    });
    (widths, line_h)
}

/// Fixed width of each column: the widest probe width among the metrics that
/// land in it (row-major fill, `cols` per row; `0` = all on one row).
fn grid_column_widths(widths: &[f32], cols: usize) -> Vec<f32> {
    let cols = if cols == 0 { widths.len() } else { cols };
    let cols = cols.clamp(1, widths.len().max(1));
    let mut col_w = vec![0.0_f32; cols];
    for (i, w) in widths.iter().enumerate() {
        col_w[i % cols] = col_w[i % cols].max(*w);
    }
    col_w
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

/// One cell: the label, then its value right after it, inside a cell of a
/// fixed `width` so the columns stay put as values change.
fn draw_chip_row(
    ui: &mut egui::Ui,
    th: &theme::AppTheme,
    latest: &PollStats,
    thresholds: &PanelThresholds,
    m: &OverlayMetric,
    font_id: &egui::FontId,
    look: &OverlayLook,
    width: f32,
    row_h: f32,
) {
    let value = value_color(th, latest, thresholds, m, look);
    // The label a touch quieter than the numbers, in the same colour.
    let label = look.text.gamma_multiply(0.8);
    let text = |s: String, c: Color32| RichText::new(s).font(font_id.clone()).color(c);
    ui.allocate_ui_with_layout(
        egui::vec2(width, row_h),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = LABEL_GAP * font_id.size / CHIP_FONT_SIZE;
            ui.label(text(chip_label(m), label));
            ui.label(text(chip_value(m, (m.extract)(latest)), value));
        },
    );
}

/// The background card's own inner padding around content, in window-local
/// px at the given `scale` — `[0.0, 0.0]` when `background` is off. Shared
/// by [`estimate_window_size`] (adds this to the content size to get the
/// window size) and `overlay_anchor_position` (subtracts it back out of the
/// window's outer-edge placement) so that an anchored overlay's *content* —
/// not the window's outer edge — stays at a fixed on-screen distance from
/// the monitor edge regardless of whether Background is enabled. Without
/// this shared source of truth, toggling Background visibly shifted the
/// text inward by the card's padding instead of just adding a card behind
/// it in place.
pub fn content_inset(look: &OverlayLook) -> egui::Vec2 {
    if look.background {
        let sc = look.scale.max(0.1);
        let x = match look.shape {
            // Room for the rounded ends and the flare into the screen edge.
            Shape::Notch => FRAME_MARGIN_X * 1.4 * sc + look.radius * sc * 0.5 + look.flare * sc,
            Shape::Pill => FRAME_MARGIN_X * 1.6 * sc,
            Shape::Rounded | Shape::Square => FRAME_MARGIN_X * sc,
        };
        egui::vec2(x.round(), (FRAME_MARGIN_Y * sc).round())
    } else {
        egui::Vec2::ZERO
    }
}

/// The background's shape (`Settings::overlay_shape`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Flat against the screen edge, rounded on the other side, and flaring
    /// into the edge at both ends — like a phone's notch.
    Notch,
    /// Fully rounded ends.
    Pill,
    Rounded,
    Square,
}

impl Shape {
    pub fn from_key(key: &str) -> Self {
        match key {
            "pill" => Self::Pill,
            "rounded" => Self::Rounded,
            "square" => Self::Square,
            _ => Self::Notch,
        }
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
    /// The notch hangs from the bottom edge instead of the top.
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
            scale: s.overlay_scale.clamp(0.5, 2.0) as f32,
            from_bottom: s.overlay_anchor.starts_with("bottom"),
            text: {
                let [r, g, b] = s.overlay_text_color;
                Color32::from_rgb(r, g, b)
            },
            bold: s.overlay_bold,
            state_colors: s.overlay_state_colors,
        }
    }

    /// The flare is only drawn on a notch with a background.
    fn flare_px(&self) -> f32 {
        if self.background && self.shape == Shape::Notch {
            (self.flare * self.scale.max(0.1)).round()
        } else {
            0.0
        }
    }
}

/// Paints the background into `rect` (the whole overlay window).
fn paint_background(painter: &egui::Painter, rect: egui::Rect, look: &OverlayLook, alert: bool) {
    use egui::epaint::{Mesh, PathShape, PathStroke};
    let fill = theme::premul(look.color, look.opacity);
    let sc = look.scale.max(0.1);
    let flare = look.flare_px();
    let body = egui::Rect::from_min_max(
        egui::pos2(rect.left() + flare, rect.top()),
        egui::pos2(rect.right() - flare, rect.bottom()),
    );
    let r = (look.radius * sc)
        .min(body.height() / 2.0)
        .min(body.width() / 2.0);
    let radius = match look.shape {
        Shape::Notch if look.from_bottom => CornerRadius {
            nw: r as u8,
            ne: r as u8,
            sw: 0,
            se: 0,
        },
        Shape::Notch => CornerRadius {
            nw: 0,
            ne: 0,
            sw: r as u8,
            se: r as u8,
        },
        Shape::Pill => CornerRadius::same((body.height() / 2.0).round() as u8),
        Shape::Rounded => CornerRadius::same(r as u8),
        Shape::Square => CornerRadius::ZERO,
    };
    painter.rect_filled(body, radius, fill);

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
        painter.rect_stroke(
            body.shrink(0.5),
            radius,
            Stroke::new(1.0, color.gamma_multiply(0.9)),
            egui::StrokeKind::Inside,
        );
    }
}

/// Pre-measures the overlay's window size for a metric selection, layout,
/// and scale — using [`probe_value`] instead of live values, so the
/// result is completely stable across value changes, but still tightly
/// fits each metric's actual label/unit text (unlike a flat per-chip width
/// estimate, which either wastes space for short labels like `"CPU: 24.0%"`
/// or clips long ones like `"GPU CLK: 2850.0 MHz"`). Call this whenever the
/// metric list, layout, scale, or background setting changes; it needs a
/// live [`egui::Context`] to measure real font metrics, so it can't be used
/// for the very first frame's `ViewportBuilder` (see `geometry::overlay_window_size`
/// for that startup-only rough estimate, self-corrected by this function on
/// the first active frame).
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
        let gap_y = ctx.global_style().spacing.item_spacing.y;
        let (widths, line_h) = probe_widths(ctx, &selected, &font_id);
        let col_w = grid_column_widths(&widths, columns);
        let rows = widths.len().div_ceil(col_w.len()) as f32;
        let w =
            col_w.iter().sum::<f32>() + (GRID_DIVIDER_W * sc).round() * (col_w.len() as f32 - 1.0);
        let h = line_h * rows + gap_y * (rows - 1.0);
        egui::vec2(w, h)
    };
    let inset = content_inset(look);
    content + 2.0 * inset
}

/// Result of drawing one overlay frame: the drawn rect and the drag
/// interaction over it (the caller decides what a drag/drag-stop means —
/// e.g. sending `ViewportCommand::StartDrag` and persisting a new position).
pub struct OverlayResponse {
    pub rect: egui::Rect,
    pub response: egui::Response,
}

/// Draw the compact overlay strip for the given metric keys (unknown keys are
/// silently skipped, e.g. a stale key left over from a registry change).
///
/// The background frame always fills the *entire* space given by `ui`
/// (the whole overlay window — `estimate_window_size` sizes that window from
/// a fixed probe value, never live values, so it never jitters), with the
/// chip content aligned to the corner matching `anchor`.
/// This is what keeps the visible box's size and on-screen corner fixed
/// regardless of how wide any individual value happens to render this tick —
/// without it, a content-hugging frame drawn top-left inside a stably-sized
/// but larger-than-content window would appear to float/resize independently
/// of the window's actual (fixed) position.
pub fn draw_overlay(
    ui: &mut egui::Ui,
    th: &theme::AppTheme,
    latest: &PollStats,
    thresholds: &PanelThresholds,
    metrics: &[String],
    columns: usize,
    anchor: &str,
    look: &OverlayLook,
) -> OverlayResponse {
    let sc = look.scale.max(0.1);
    let background = look.background;
    let selected: Vec<&OverlayMetric> = metrics.iter().filter_map(|k| find_metric(k)).collect();
    let avail = ui.available_size();

    let inset = content_inset(look);
    let (margin_x, margin_y) = (inset.x, inset.y);
    if background {
        // A value past its critical level edges the background in red.
        let alert = selected.iter().any(|m| {
            m.color.is_some()
                && metric_color(th, latest, thresholds, m) == crate::tempcolor::color_hot()
        });
        paint_background(ui.painter(), ui.available_rect_before_wrap(), look, alert);
    }
    let frame = if background {
        Frame {
            inner_margin: Margin::symmetric(margin_x.min(120.0) as i8, margin_y.min(120.0) as i8),
            outer_margin: Margin::ZERO,
            ..Default::default()
        }
    } else {
        Frame::NONE
    };
    // Content area inside the frame's own margin (zero when there's no
    // visible frame, since `Frame::NONE` has no margin).
    let content_size = if background {
        egui::vec2(
            (avail.x - 2.0 * margin_x).max(0.0),
            (avail.y - 2.0 * margin_y).max(0.0),
        )
    } else {
        avail
    };

    let h_align = if anchor.contains("right") {
        egui::Align::Max
    } else if anchor.contains("center") {
        egui::Align::Center
    } else {
        egui::Align::Min
    };
    let content_layout = if anchor.starts_with("bottom") {
        egui::Layout::bottom_up(h_align)
    } else {
        egui::Layout::top_down(h_align)
    };

    // `allocate_ui_with_layout` *pre-reserves* an exact-size rect before the
    // layout aligns anything inside it — the same pattern `theme::fixed_label_r`
    // uses to right-align a dynamically-sized label in a fixed column. Handing
    // the layout a loose/growing bound instead (e.g. `ui.with_layout` directly
    // on `ui`) does not reliably cross-align a child whose own size is only
    // known after its contents are added — confirmed empirically: content
    // rendered that way overflowed past the intended screen edge instead of
    // sitting flush against it. Pre-allocating here is also what makes the
    // frame's painted background expand to fill the whole (stably-sized, see
    // `geometry::overlay_window_size`) window instead of hugging content —
    // that's what keeps the visible box's size and corner fixed regardless of
    // how wide any individual value renders this tick.
    let inner = frame.show(ui, |ui| {
        ui.allocate_ui_with_layout(content_size, content_layout, |ui| {
            // Each column gets a fixed width from the probe value (the same
            // widths the window was sized from), so values right-align against
            // a straight edge that doesn't move as they change. A thin divider
            // line separates columns.
            let font_id = chip_font(ui.ctx(), CHIP_FONT_SIZE * sc, look.bold);
            let (widths, line_h) = probe_widths(ui.ctx(), &selected, &font_id);
            let col_w = grid_column_widths(&widths, columns);
            let div_w = (GRID_DIVIDER_W * sc).round();
            let grid = ui.vertical(|ui| {
                // `ui.horizontal` makes every row at least `interact_size.y`
                // tall, which is taller than one text line — the window is
                // sized from `line_h` per row, so the last row got clipped.
                ui.spacing_mut().interact_size.y = line_h;
                for row in selected.chunks(col_w.len()) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (c, m) in row.iter().enumerate() {
                            if c > 0 {
                                ui.allocate_exact_size(
                                    egui::vec2(div_w, line_h),
                                    egui::Sense::hover(),
                                );
                            }
                            draw_chip_row(
                                ui, th, latest, thresholds, m, &font_id, look, col_w[c], line_h,
                            );
                        }
                    });
                }
            });
            let r = grid.response.rect;
            let stroke = Stroke::new(1.0_f32, look.text.gamma_multiply(0.3));
            let mut x = r.left();
            for w in &col_w[..col_w.len() - 1] {
                x += w + div_w;
                let line_x = (x - div_w / 2.0).round() + 0.5;
                ui.painter().vline(line_x, r.y_range(), stroke);
            }
        });
    });

    let rect = inner.response.rect;
    let drag_id = ui.scope_id().with("overlay_drag_sense");
    let response = ui.interact(rect, drag_id, egui::Sense::drag());
    OverlayResponse { rect, response }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempcolor::{color_hot, color_ok, color_warn};

    #[test]
    fn every_metric_extractor_runs_against_default_stats() {
        let stats = PollStats::default();
        for m in ALL_OVERLAY_METRICS {
            // Must not panic; a default (mostly zeroed) snapshot is a valid input.
            let _ = (m.extract)(&stats);
        }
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
    fn ram_pct_color_uses_the_dedicated_usage_threshold_not_the_temp_one() {
        // ram_pct is usage % — must not be colored by `thresholds.ram` (RAM
        // temperature, °C), only by the separate `thresholds.ram_load`.
        let mut stats = PollStats::default();
        let mut t = PanelThresholds::default();
        t.ram = (10, 20);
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
        let rounded = estimate_window_size(&ctx, &m, 0, &look(true));
        let notch = estimate_window_size(
            &ctx,
            &m,
            0,
            &OverlayLook {
                shape: Shape::Notch,
                flare: 10.0,
                ..look(true)
            },
        );
        assert!(notch.x >= rounded.x + 20.0, "{notch:?} vs {rounded:?}");
        assert_eq!(notch.y, rounded.y);
    }

    #[test]
    fn frame_rates_show_as_whole_numbers() {
        let fps = find_metric("fps").unwrap();
        assert_eq!(chip_value(fps, Some(143.6)), "144");
        assert_eq!(chip_value(fps, None), "--");
        let temp = find_metric("cpu_temp").unwrap();
        assert_eq!(chip_value(temp, Some(61.4)), "61°C");
        assert_eq!(chip_value(temp, None), "--°C");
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
        let metrics: Vec<String> = ["cpu_load", "cpu_temp", "gpu_load", "gpu_temp"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let two = estimate_window_size(&ctx, &metrics, 2, &look(true));
        let four = estimate_window_size(&ctx, &metrics, 4, &look(true));
        assert!(four.x > two.x);
        assert!(four.y < two.y);
    }
}
