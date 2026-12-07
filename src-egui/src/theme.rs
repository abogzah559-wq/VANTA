use egui::{pos2, Color32, CornerRadius, Frame, Margin, Rect, Sense, Stroke, Ui, Vec2};

/// Per-frame colour theme — derived from the accent colour via HSL.
/// Passed to every panel `draw()` so text label colours reflect the active theme.
#[derive(Clone, Copy, PartialEq)]
pub struct AppTheme {
    pub accent: Color32,
    pub stat_label: Color32,
    pub text_muted: Color32,
    pub mb_accent: Color32,
}

/// All valid theme keys, in display order.
pub const THEME_KEYS: &[&str] = &[
    "dark-cyan",
    "amber",
    "green",
    "purple",
    "slate",
    "red",
    "blue",
];

impl AppTheme {
    pub fn from_key(key: &str) -> Self {
        let accent = match key {
            "amber" => Color32::from_rgb(0xff, 0xb3, 0x00),
            "green" => Color32::from_rgb(0x39, 0xff, 0x88),
            "purple" => Color32::from_rgb(0xbf, 0x7f, 0xff),
            "slate" => Color32::from_rgb(0x90, 0xaa, 0xc4),
            "red" => Color32::from_rgb(0xff, 0x3a, 0x1f),
            "blue" => Color32::from_rgb(0x40, 0x8c, 0xff),
            _ => Color32::from_rgb(0x00, 0xc8, 0xff), // dark-cyan
        };
        Self::from_accent(accent)
    }

    fn from_accent(accent: Color32) -> Self {
        let h = rgb_to_hue(accent.r(), accent.g(), accent.b());
        Self {
            accent,
            stat_label: hsl_to_rgb(h, 32.0, 64.0),
            text_muted: hsl_to_rgb(h, 20.0, 55.0),
            mb_accent: hsl_to_rgb(h, 40.0, 52.0),
        }
    }
}

impl Default for AppTheme {
    fn default() -> Self {
        Self::from_key("dark-cyan")
    }
}

/// Extract hue (0–360) from an RGB color.
fn rgb_to_hue(r: u8, g: u8, b: u8) -> f32 {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if d < 1e-6 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h * 60.0
}

/// Convert HSL (h: 0–360, s: 0–100, l: 0–100) to Color32.
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Color32 {
    let hn = h / 360.0;
    let sn = s / 100.0;
    let ln = l / 100.0;
    if sn < 1e-6 {
        let v = (ln * 255.0) as u8;
        return Color32::from_rgb(v, v, v);
    }
    let q = if ln < 0.5 {
        ln * (1.0 + sn)
    } else {
        ln + sn - ln * sn
    };
    let p = 2.0 * ln - q;
    let r = hue2rgb(p, q, hn + 1.0 / 3.0);
    let g = hue2rgb(p, q, hn);
    let b = hue2rgb(p, q, hn - 1.0 / 3.0);
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

fn hue2rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

// ── Panel accent colours (from panel-base.css) ────────────────────────────────
pub const C_ACCENT: Color32 = Color32::from_rgb(0x00, 0xc8, 0xff); // CPU, Header
pub const C_AMD: Color32 = Color32::from_rgb(0xff, 0x3a, 0x1f); // GPU
pub const C_RAM: Color32 = Color32::from_rgb(0xff, 0xb3, 0x00); // RAM
pub const C_GRN: Color32 = Color32::from_rgb(0x39, 0xff, 0x88); // Net, Clock, Battery
pub const C_PUR: Color32 = Color32::from_rgb(0xbf, 0x7f, 0xff); // Disk
pub const C_PROC: Color32 = Color32::from_rgb(0xff, 0x9f, 0x2f); // Process
pub const C_NET_DOWN: Color32 = Color32::from_rgb(0x3a, 0xa5, 0xff); // Network DOWN

// ── Text colours ─────────────────────────────────────────────────────────────
pub const C_TEXT: Color32 = Color32::from_rgb(0xb8, 0xcc, 0xe8);
/// A compact panel's plain values (FREQ, POWER, FREE): white like the
/// Network panel's, for contrast over a bright desktop behind see-through
/// panels (#596 feedback).
pub const C_VALUE: Color32 = Color32::WHITE;
pub const C_DIM: Color32 = Color32::from_rgb(0x2e, 0x3d, 0x5a);
/// Colour for sensors/fields not supported by the current hardware.
/// Use via `avail_color` rather than directly.
pub const C_UNAVAILABLE: Color32 = Color32::from_gray(80);

/// Returns `active` when `val` is `Some`, `C_UNAVAILABLE` when `None`.
///
/// Call this for every stat label and value that maps to an `Option` field so
/// that unsupported sensors dim consistently across all panels.
pub fn avail_color<T>(val: &Option<T>, active: Color32) -> Color32 {
    if val.is_some() {
        active
    } else {
        C_UNAVAILABLE
    }
}

// ── Panel card colours ────────────────────────────────────────────────────────
pub const PANEL_FILL: Color32 = Color32::from_rgb(11, 13, 18);
pub const PANEL_BORDER: Color32 = Color32::from_rgb(22, 28, 42);

/// Panel section title size (e.g. "CPU LOAD", "GPU LOAD").
/// Must stay above Body (14 px) so titles read as headings.
pub const FONT_PANEL_TITLE: f32 = 17.0;

/// Colour for panel section titles — near-white for clear visual weight.
pub const C_PANEL_TITLE: Color32 = Color32::from_rgb(0xe4, 0xee, 0xfa);

/// Height of the drag handle strip at the top of the main window (logical px).
pub const DRAG_HANDLE_H: f32 = 14.0;

/// Minimum content height for header/clock panels (equalises their visual size).
pub const PANEL_HEADER_H: f32 = 105.0;
/// Minimum content height for all data panels (CPU, GPU, RAM, Net, Disk, etc.).
pub const PANEL_DATA_H: f32 = 200.0;

/// Shared ring gauge diameter used by CPU and GPU panels (keeps them visually consistent).
pub const RING_SIZE: f32 = 64.0;

/// Draw a filled upward-pointing triangle (↑ substitute — Ubuntu font subset lacks U+2191).
pub fn arrow_up(ui: &mut Ui, size: f32, color: Color32) {
    let (resp, painter) = ui.allocate_painter(Vec2::new(size * 0.7, size), Sense::hover());
    let r = resp.rect;
    let cx = r.center().x;
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(cx, r.top()),
            pos2(r.right(), r.bottom()),
            pos2(r.left(), r.bottom()),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Draw a filled downward-pointing triangle (↓ substitute — Ubuntu font subset lacks U+2193).
pub fn arrow_down(ui: &mut Ui, size: f32, color: Color32) {
    let (resp, painter) = ui.allocate_painter(Vec2::new(size * 0.7, size), Sense::hover());
    let r = resp.rect;
    let cx = r.center().x;
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(r.left(), r.top()),
            pos2(r.right(), r.top()),
            pos2(cx, r.bottom()),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Draw a thin progress bar with dark background and manual content scale.
pub fn thin_bar_scaled(ui: &mut Ui, frac: f32, width: f32, color: Color32, sc: f32) {
    let h = 4.0 * sc;
    let (resp, painter) = ui.allocate_painter(Vec2::new(width, h), Sense::hover());
    let r = resp.rect;
    painter.rect_filled(r, 0.0, Color32::from_gray(42));
    let fw = frac.clamp(0.0, 1.0) * r.width();
    if fw > 0.5 {
        painter.rect_filled(
            Rect::from_min_size(r.min, Vec2::new(fw, r.height())),
            0.0,
            color,
        );
    }
}

/// Right-aligned label in a fixed-width slot.
/// Eliminates the repetitive `allocate_ui_with_layout` pattern for metric labels.
pub fn fixed_label_r(ui: &mut Ui, text: impl Into<egui::WidgetText>, width: f32, height: f32) {
    ui.allocate_ui_with_layout(
        Vec2::new(width, height),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.label(text);
        },
    );
}

/// Compute how many pixels are available for a bar after subtracting fixed-width
/// columns and the actual (non-scaled) egui item_spacing between them.
///
/// `fixed_w_sum` = sum of all non-bar column widths already multiplied by `sc`.
/// `gaps`        = number of item_spacing gaps between columns.
pub fn bar_avail(ui: &Ui, fixed_w_sum: f32, gaps: u32) -> f32 {
    let sp = ui.spacing().item_spacing.x;
    let avail = {
        let w = ui.available_width();
        if w.is_finite() && w > 0.0 {
            w
        } else {
            ui.ctx().content_rect().width().max(1.0)
        }
    };
    (avail - fixed_w_sum - sp * gaps as f32).max(4.0)
}

/// Premultiply `color` (assumed fully opaque) by `opacity`.
pub fn premul(color: Color32, opacity: f32) -> Color32 {
    let a = opacity.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied(
        (color.r() as f32 * a) as u8,
        (color.g() as f32 * a) as u8,
        (color.b() as f32 * a) as u8,
        (255.0 * a) as u8,
    )
}

/// Wrap `add_contents` in a styled panel card.
/// `opacity` (0.0–1.0) is baked into all fills, borders, and decorations so
/// the panel blends correctly over the transparent window background.
/// Returns the outer bounding rect of the card (useful for overlay painting).
/// Where the landscape grid asks the next `panel_frame` to stretch to this
/// outer height, so a row of compact panels ends in line (#596). Set before a
/// panel is drawn and removed after; absent everywhere else.
pub fn panel_stretch_id() -> egui::Id {
    egui::Id::unique("panel_frame_stretch")
}

/// Where the landscape grid tells the next `panel_frame` the outer height
/// its cell has: a row of full panels is a fixed height and clips what
/// doesn't fit, so a panel that chooses its own height (Now Playing with the
/// spectrum around the cover, #732) fits itself to it (`panel_room`). Set
/// before a panel is drawn and removed after; absent everywhere else, where
/// the window or card grows with the panel.
pub fn panel_budget_id() -> egui::Id {
    egui::Id::unique("panel_frame_budget")
}

/// The height left below `ui`'s cursor inside a panel the landscape grid
/// gave a budget (`panel_budget_id`): the budget less the frame's top and
/// bottom margin (8 px × scale rounded, like the frame, and its stroke) and
/// what the panel has drawn so far. `None` outside the grid. `ui` is the
/// frame's own content ui.
pub fn panel_room(ui: &Ui, sc: f32) -> Option<f32> {
    let budget = ui.ctx().data(|d| d.get_temp::<f32>(panel_budget_id()))?;
    let margin = 2.0 * ((8.0 * sc).round() + PANEL_STROKE_W);
    Some(budget - margin - (ui.cursor().top() - ui.max_rect().top()))
}

/// Where `panel_frame` leaves the outer height the panel just drawn has on
/// its own, before a stretch.
pub fn panel_natural_id() -> egui::Id {
    egui::Id::unique("panel_frame_natural")
}

/// The width `panel_frame` leaves inside a panel `outer_w` wide: per side its
/// margin, 12 px × scale rounded to whole pixels like the frame does (at 40 %
/// that is 5, not 4.8), and its 0.5 px stroke — the unrounded 24 × scale
/// overflowed the card.
pub fn panel_inner_w(outer_w: f32, sc: f32) -> f32 {
    outer_w - 2.0 * ((12.0 * sc).round() + PANEL_STROKE_W)
}

/// The panel frame's border width.
const PANEL_STROKE_W: f32 = 0.5;

pub fn panel_frame(
    ui: &mut Ui,
    opacity: f32,
    th: &AppTheme,
    sc: f32,
    add_contents: impl FnOnce(&mut Ui),
) -> egui::Rect {
    let frame = Frame {
        inner_margin: Margin::symmetric((12.0 * sc).round() as i8, (8.0 * sc).round() as i8),
        outer_margin: Margin::ZERO,
        corner_radius: CornerRadius::ZERO,
        fill: premul(PANEL_FILL, opacity),
        stroke: Stroke::new(PANEL_STROKE_W, premul(PANEL_BORDER, opacity)),
        ..Default::default()
    };

    let margin = frame.total_margin().sum().y;
    let stretch = ui.ctx().data(|d| d.get_temp::<f32>(panel_stretch_id()));
    let fr = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        // A panel's text is read, not copied: egui's selectable labels let a
        // click-drag over a title select it (a blue box behind the letters,
        // seen in a floating screenshot).
        ui.style_mut().interaction.selectable_labels = false;
        add_contents(ui);
        // The panel's own height, before any stretch: the landscape grid
        // sizes a row of compact panels to its tallest one (#596).
        let natural = ui.min_rect().height() + margin;
        ui.ctx()
            .data_mut(|d| d.insert_temp(panel_natural_id(), natural));
        // From the frame's top: `set_min_height` counts from the cursor,
        // which is below the content by now.
        if let Some(h) = stretch {
            ui.expand_to_include_y(ui.max_rect().top() + h - margin);
        }
    });
    let rect = fr.response.rect;
    let painter = ui.painter();

    draw_accent_line(painter, rect, th.accent, opacity);
    draw_corner_brackets(painter, rect, th.accent, opacity);
    rect
}

/// Horizontal gradient line at the top edge: transparent → accent → transparent.
fn draw_accent_line(painter: &egui::Painter, rect: egui::Rect, accent: Color32, opacity: f32) {
    let peak_a = (180.0 * opacity) as u8;
    let peak = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), peak_a);
    let cx = rect.center().x;
    let y0 = rect.top();
    let y1 = rect.top() + 1.5;

    let mut mesh = egui::Mesh::default();

    // Left half: transparent → peak
    let v = mesh.vertices.len() as u32;
    mesh.colored_vertex(egui::Pos2::new(rect.left(), y0), Color32::TRANSPARENT);
    mesh.colored_vertex(egui::Pos2::new(rect.left(), y1), Color32::TRANSPARENT);
    mesh.colored_vertex(egui::Pos2::new(cx, y0), peak);
    mesh.colored_vertex(egui::Pos2::new(cx, y1), peak);
    mesh.add_triangle(v, v + 1, v + 2);
    mesh.add_triangle(v + 1, v + 3, v + 2);

    // Right half: peak → transparent
    let v = mesh.vertices.len() as u32;
    mesh.colored_vertex(egui::Pos2::new(cx, y0), peak);
    mesh.colored_vertex(egui::Pos2::new(cx, y1), peak);
    mesh.colored_vertex(egui::Pos2::new(rect.right(), y0), Color32::TRANSPARENT);
    mesh.colored_vertex(egui::Pos2::new(rect.right(), y1), Color32::TRANSPARENT);
    mesh.add_triangle(v, v + 1, v + 2);
    mesh.add_triangle(v + 1, v + 3, v + 2);

    painter.add(egui::Shape::mesh(mesh));
}

// ── Dialog colour theme ───────────────────────────────────────────────────────

/// 3zT's own colour: a calm violet, used for what is on or chosen.
pub const BRAND_DARK: Color32 = Color32::from_rgb(124, 108, 255);
pub const BRAND_LIGHT: Color32 = Color32::from_rgb(92, 74, 236);

/// Colour palette for dialog windows (Settings, About, Status, Updater).
/// Two factory functions cover the two cases: `dark()` for the existing
/// dark palette and `light()` for OS light-mode.  Pass `&DialogColors` to
/// every dialog `show()` function instead of using module-level `const`s.
#[derive(Clone, Copy)]
pub struct DialogColors {
    pub is_dark: bool,
    // Surfaces
    pub bg: Color32,          // dialog background
    pub card: Color32,        // content card fill
    pub card_border: Color32, // content card border
    pub inner: Color32,       // inner-row bg (settings toggle rows)
    pub inset: Color32,       // deepest inset bg (log/scroll areas)
    // Text
    pub text: Color32,      // primary text
    pub muted: Color32,     // secondary/hint text
    pub label: Color32,     // small section label
    pub title: Color32,     // dialog heading
    pub link: Color32,      // hyperlink colour
    pub item: Color32,      // changelog list item text
    pub item_hash: Color32, // commit hash text
    // Interactive
    pub toggle_on: Color32,
    pub toggle_off: Color32,
    pub tab_active: Color32,
    pub tab_active_text: Color32,
    pub btn_sec_fill: Color32,
    pub btn_sec_hover: Color32,
    pub btn_sec_border: Color32,
    pub btn_sec_text: Color32,
}

impl DialogColors {
    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg: Color32::from_rgb(20, 20, 24),
            card: Color32::from_rgb(29, 29, 34),
            card_border: Color32::from_rgb(44, 44, 52),
            inner: Color32::from_rgb(35, 35, 41),
            inset: Color32::from_rgb(15, 15, 18),
            text: Color32::from_rgb(214, 214, 222),
            muted: Color32::from_rgb(138, 138, 150),
            label: Color32::from_rgb(158, 158, 170),
            title: Color32::from_rgb(244, 244, 248),
            link: BRAND_DARK,
            item: Color32::from_rgb(176, 176, 186),
            item_hash: Color32::from_rgb(150, 140, 255),
            toggle_on: BRAND_DARK,
            toggle_off: Color32::from_rgb(58, 58, 68),
            tab_active: BRAND_DARK,
            tab_active_text: Color32::WHITE,
            btn_sec_fill: Color32::from_rgb(42, 42, 50),
            btn_sec_hover: Color32::from_rgb(54, 54, 63),
            btn_sec_border: Color32::from_rgb(64, 64, 75),
            btn_sec_text: Color32::from_rgb(232, 232, 240),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg: Color32::from_rgb(244, 244, 247),
            card: Color32::WHITE,
            card_border: Color32::from_rgb(224, 224, 232),
            inner: Color32::from_rgb(238, 238, 243),
            inset: Color32::from_rgb(232, 232, 238),
            text: Color32::from_rgb(40, 40, 50),
            muted: Color32::from_rgb(110, 110, 124),
            label: Color32::from_rgb(90, 90, 104),
            title: Color32::from_rgb(16, 16, 24),
            link: BRAND_LIGHT,
            item: Color32::from_rgb(60, 60, 72),
            item_hash: BRAND_LIGHT,
            toggle_on: BRAND_LIGHT,
            toggle_off: Color32::from_rgb(200, 200, 210),
            tab_active: BRAND_LIGHT,
            tab_active_text: Color32::WHITE,
            btn_sec_fill: Color32::from_rgb(236, 236, 242),
            btn_sec_hover: Color32::from_rgb(226, 226, 234),
            btn_sec_border: Color32::from_rgb(208, 208, 218),
            btn_sec_text: Color32::from_rgb(30, 30, 40),
        }
    }

    /// Apply egui native widget visuals matching this palette to `ctx`.
    /// Done once for each mode (setting them every frame repaints every
    /// frame, which makes dragging the window jerky). egui starts out dark
    /// with its own colours, so "already dark" is not "already ours": what
    /// was applied is remembered in the context itself.
    pub fn apply_to_ctx(&self, ctx: &egui::Context) {
        let applied = egui::Id::unique("dialog-visuals-applied");
        if ctx.data(|d| d.get_temp::<bool>(applied)) == Some(self.is_dark) {
            return;
        }
        ctx.data_mut(|d| d.insert_temp(applied, self.is_dark));
        let mut vis = if self.is_dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        // Keep popups/combo-box drops solid and matching the dialog surface.
        vis.window_fill = self.bg;
        vis.panel_fill = self.bg;
        vis.extreme_bg_color = self.inset;
        vis.window_stroke = Stroke::new(1.0, self.card_border);
        vis.window_corner_radius = CornerRadius::same(12);
        vis.menu_corner_radius = CornerRadius::same(10);
        // One accent: a slider's filled part and selected text are the
        // colour of a switch that is on.
        vis.selection.bg_fill = self.toggle_on.gamma_multiply(0.85);
        vis.selection.stroke = Stroke::new(1.0, self.toggle_on);
        vis.hyperlink_color = self.link;
        for w in [
            &mut vis.widgets.inactive,
            &mut vis.widgets.hovered,
            &mut vis.widgets.active,
            &mut vis.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        // Drop-downs sit on the same inset plate as a text field, with
        // its edge; a slider's rail is the switch's off colour.
        let edge = Stroke::new(1.0_f32, self.btn_sec_border);
        vis.widgets.inactive.weak_bg_fill = self.inset;
        vis.widgets.inactive.bg_fill = self.toggle_off;
        vis.widgets.inactive.bg_stroke = edge;
        vis.widgets.hovered.weak_bg_fill = self.inner;
        vis.widgets.hovered.bg_fill = self.btn_sec_hover;
        vis.widgets.hovered.bg_stroke = edge;
        vis.widgets.active.weak_bg_fill = self.inner;
        vis.widgets.active.bg_stroke = Stroke::new(1.0_f32, self.toggle_on);
        vis.widgets.open.weak_bg_fill = self.inner;
        vis.widgets.open.bg_stroke = Stroke::new(1.0_f32, self.toggle_on);
        vis.widgets.inactive.fg_stroke.color = self.text;
        vis.widgets.hovered.fg_stroke.color = self.title;
        ctx.set_visuals(vis);
    }
}

/// Apply the dashboard's larger text sizes (tuned for a portrait monitor) to
/// `ctx`. Shared by the main `vanta` app and the `vanta-wallpaper` host so
/// both render panels identically.
pub fn apply_dashboard_fonts(ctx: &egui::Context) {
    use egui::{FontFamily, FontId, TextStyle};
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(12.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Heading,
            FontId::new(18.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(13.0, FontFamily::Monospace),
        ),
    ]
    .into();
    ctx.set_global_style(style);
}

// ── Dialog button components ──────────────────────────────────────────────────
//
// All secondary windows (Settings, About, Status, Updater) must use these helpers
// instead of raw `ui.button()`. They apply Windows 11-style hover/active state by
// temporarily overriding `ui.visuals_mut().widgets.*` inside a `ui.scope()`, which
// keeps the override local and does not leak to surrounding UI.
//
// Usage:
//   if theme::dialog_btn_primary(ui, "OK").clicked() { ... }
//   if theme::dialog_btn_secondary(ui, "Cancel").clicked() { ... }
//   theme::dialog_btn_secondary_disabled(ui, "Update Now"); // grayed out, unclickable
//
// Button layout convention: use `ui.with_layout(right_to_left, ...)` so the primary
// action sits on the far right and secondary actions are to its left.  Add
// `ui.separator()` immediately before the button row.

const DBTN_PRIMARY: Color32 = Color32::from_rgb(112, 94, 250);
const DBTN_PRIMARY_HOV: Color32 = Color32::from_rgb(128, 112, 255);
const DBTN_PRIMARY_ACT: Color32 = Color32::from_rgb(96, 78, 232);
const DBTN_PRIMARY_BORDER: Color32 = Color32::from_rgb(96, 78, 232);
const DBTN_SEC_ACT_DARKEN: u8 = 10; // how much to darken fill for active state
                                    // As tall as every other control in a dialog row (ui_kit::CONTROL_H).
const DBTN_MIN_SIZE: Vec2 = Vec2::new(90.0, 28.0);
const DBTN_RADIUS: u8 = 8;

/// What a button is for; it decides the button's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one thing the screen is for.
    Primary,
    /// Everything else.
    Secondary,
    /// A quiet action beside others: words only until the pointer is on it.
    Text,
    /// Deletes or resets something.
    Danger,
}

const DBTN_DANGER: Color32 = Color32::from_rgb(214, 62, 62);
const DBTN_DANGER_HOV: Color32 = Color32::from_rgb(230, 80, 78);
const DBTN_DANGER_ACT: Color32 = Color32::from_rgb(190, 50, 52);

/// A button's fill at rest, under the pointer and pressed, its border and
/// its text.
fn button_colours(kind: ButtonKind, dc: &DialogColors) -> ([Color32; 3], Color32, Color32) {
    match kind {
        ButtonKind::Primary => (
            [DBTN_PRIMARY, DBTN_PRIMARY_HOV, DBTN_PRIMARY_ACT],
            DBTN_PRIMARY_BORDER,
            Color32::WHITE,
        ),
        ButtonKind::Danger => (
            [DBTN_DANGER, DBTN_DANGER_HOV, DBTN_DANGER_ACT],
            DBTN_DANGER_ACT,
            Color32::WHITE,
        ),
        ButtonKind::Secondary => {
            let fill = dc.btn_sec_fill;
            let pressed = Color32::from_rgb(
                fill.r().saturating_sub(DBTN_SEC_ACT_DARKEN),
                fill.g().saturating_sub(DBTN_SEC_ACT_DARKEN),
                fill.b().saturating_sub(DBTN_SEC_ACT_DARKEN),
            );
            (
                [fill, dc.btn_sec_hover, pressed],
                dc.btn_sec_border,
                dc.btn_sec_text,
            )
        }
        ButtonKind::Text => (
            [Color32::TRANSPARENT, dc.btn_sec_fill, dc.btn_sec_hover],
            Color32::TRANSPARENT,
            dc.link,
        ),
    }
}

/// The app's button, drawn here so every one looks and moves alike: the
/// fill eases under the pointer and when pressed, the keyboard's focus
/// shows as a ring, and a button that can't be used is faded and takes no
/// click.
pub fn button(
    ui: &mut Ui,
    dc: &DialogColors,
    label: &str,
    kind: ButtonKind,
    enabled: bool,
) -> egui::Response {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let ([rest, hover, pressed], border, text) = button_colours(kind, dc);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, text);
    // A group of buttons that should share one width raises the layout's
    // interact width; a text button never grows.
    let min_w = if kind == ButtonKind::Text {
        0.0
    } else {
        DBTN_MIN_SIZE.x.max(ui.spacing().interact_size.x)
    };
    let size = Vec2::new(
        (galley.size().x + tokens::SPACE_L * 2.0).max(min_w),
        DBTN_MIN_SIZE.y,
    );
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, label)
    });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let over = ui.ctx().animate_bool_with_time(
        resp.id.with("over"),
        enabled && resp.hovered(),
        tokens::MOTION_FAST,
    );
    let down = ui.ctx().animate_bool_with_time(
        resp.id.with("down"),
        enabled && resp.is_pointer_button_down_on(),
        tokens::MOTION_FAST * 0.5,
    );
    let fade = if enabled { 1.0 } else { 0.45 };
    let fill = rest
        .lerp_to_gamma(hover, over)
        .lerp_to_gamma(pressed, down)
        .gamma_multiply(fade);
    let p = ui.painter();
    let radius = CornerRadius::same(DBTN_RADIUS);
    p.rect_filled(rect, radius, fill);
    if border != Color32::TRANSPARENT {
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0_f32, border.gamma_multiply(fade)),
            egui::StrokeKind::Inside,
        );
    }
    if resp.has_focus() {
        p.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(DBTN_RADIUS + 2),
            Stroke::new(1.5_f32, dc.toggle_on),
            egui::StrokeKind::Outside,
        );
    }
    p.galley_with_override_text_color(
        rect.center() - galley.size() / 2.0,
        galley,
        text.gamma_multiply(fade),
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The palette for the mode `ui` is drawn in, for the buttons that are not
/// handed one.
fn colours_of(ui: &Ui) -> DialogColors {
    if ui.visuals().dark_mode {
        DialogColors::dark()
    } else {
        DialogColors::light()
    }
}

/// The main button: 3zT violet with white text.
pub fn dialog_btn_primary(ui: &mut Ui, label: &str) -> egui::Response {
    let dc = colours_of(ui);
    button(ui, &dc, label, ButtonKind::Primary, true)
}

/// The ordinary button; its colours follow `dc` (dark or light mode).
pub fn dialog_btn_secondary(ui: &mut Ui, label: &str, dc: &DialogColors) -> egui::Response {
    button(ui, dc, label, ButtonKind::Secondary, true)
}

/// The ordinary button where it can't be used now: faded, takes no click.
pub fn dialog_btn_secondary_disabled(ui: &mut Ui, label: &str, dc: &DialogColors) {
    button(ui, dc, label, ButtonKind::Secondary, false);
}

/// A button for deleting or resetting.
pub fn dialog_btn_danger(ui: &mut Ui, label: &str, dc: &DialogColors) -> egui::Response {
    button(ui, dc, label, ButtonKind::Danger, true)
}

/// A quiet button: words in the accent colour, a plate only under the
/// pointer.
pub fn dialog_btn_text(ui: &mut Ui, label: &str, dc: &DialogColors) -> egui::Response {
    button(ui, dc, label, ButtonKind::Text, true)
}

/// The measures every screen is built from, in one place: spacing on a
/// grid of four, the corner radii, the type sizes and how long things take
/// to move.
pub mod tokens {
    /// Spacing.
    pub const SPACE_XS: f32 = 4.0;
    pub const SPACE_S: f32 = 8.0;
    pub const SPACE_M: f32 = 12.0;
    pub const SPACE_L: f32 = 16.0;
    pub const SPACE_XL: f32 = 24.0;
    pub const SPACE_XXL: f32 = 32.0;
    pub const SPACING: [f32; 6] = [SPACE_XS, SPACE_S, SPACE_M, SPACE_L, SPACE_XL, SPACE_XXL];

    /// Corners: a control, a card, a window.
    pub const RADIUS_CONTROL: u8 = 8;
    pub const RADIUS_CARD: u8 = 12;
    pub const RADIUS_WINDOW: u8 = 12;

    /// Type sizes, smallest to largest: a caption under something, a
    /// label, body text, a card's title, a page's title.
    pub const TYPE_CAPTION: f32 = 11.5;
    pub const TYPE_LABEL: f32 = 12.5;
    pub const TYPE_BODY: f32 = 13.5;
    pub const TYPE_TITLE: f32 = 17.0;
    pub const TYPE_PAGE: f32 = 24.0;
    pub const TYPE_SCALE: [f32; 5] = [TYPE_CAPTION, TYPE_LABEL, TYPE_BODY, TYPE_TITLE, TYPE_PAGE];

    /// Motion, in seconds: a hover, a switch or a choice, a panel opening.
    pub const MOTION_FAST: f32 = 0.15;
    pub const MOTION: f32 = 0.18;
    pub const MOTION_SLOW: f32 = 0.22;

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn spacing_is_on_the_grid_and_the_scales_rise() {
            assert!(SPACING.iter().all(|s| s % 4.0 == 0.0));
            assert!(SPACING.windows(2).all(|w| w[0] < w[1]));
            assert!(TYPE_SCALE.windows(2).all(|w| w[0] < w[1]));
            // Every movement is inside the range the eye reads as smooth.
            for m in [MOTION_FAST, MOTION, MOTION_SLOW] {
                assert!((0.15..=0.22).contains(&m));
            }
        }
    }
}
/// Small L-shaped brackets at TL and BR corners of the panel.
fn draw_corner_brackets(painter: &egui::Painter, rect: egui::Rect, accent: Color32, opacity: f32) {
    let bracket_a = (128.0 * opacity) as u8;
    let c = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), bracket_a);
    let stroke = Stroke::new(1.0_f32, c);
    let size = 8.0;
    let inset = 5.0;

    let tl = rect.left_top() + egui::Vec2::new(inset, inset);
    painter.line_segment([tl, tl + egui::Vec2::new(size, 0.0)], stroke);
    painter.line_segment([tl, tl + egui::Vec2::new(0.0, size)], stroke);

    let br = rect.right_bottom() - egui::Vec2::new(inset, inset);
    painter.line_segment([br, br - egui::Vec2::new(size, 0.0)], stroke);
    painter.line_segment([br, br - egui::Vec2::new(0.0, size)], stroke);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: u8, b: u8, tol: u8) -> bool {
        a.abs_diff(b) <= tol
    }

    fn color_approx_eq(a: Color32, b: Color32, tol: u8) -> bool {
        approx_eq(a.r(), b.r(), tol) && approx_eq(a.g(), b.g(), tol) && approx_eq(a.b(), b.b(), tol)
    }

    #[test]
    fn panel_text_cannot_be_selected() {
        let ctx = egui::Context::default();
        let mut senses_drag = None;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel_frame(ui, 1.0, &AppTheme::default(), 1.0, |ui| {
                senses_drag = Some(ui.label("RAM USAGE").sense.senses_drag());
            });
        });
        out.textures_delta.clear();
        assert_eq!(senses_drag, Some(false));
    }

    #[test]
    fn premul_full_opacity_is_unchanged() {
        let c = premul(Color32::from_rgb(200, 100, 50), 1.0);
        assert_eq!(c, Color32::from_rgba_premultiplied(200, 100, 50, 255));
    }

    #[test]
    fn premul_zero_opacity_is_fully_transparent() {
        let c = premul(Color32::from_rgb(200, 100, 50), 0.0);
        assert_eq!(c, Color32::from_rgba_premultiplied(0, 0, 0, 0));
    }

    #[test]
    fn premul_half_opacity_scales_channels_and_alpha_together() {
        let c = premul(Color32::from_rgb(200, 100, 50), 0.5);
        assert_eq!(c, Color32::from_rgba_premultiplied(100, 50, 25, 127));
    }

    #[test]
    fn premul_clamps_out_of_range_opacity() {
        let over = premul(Color32::from_rgb(200, 100, 50), 2.0);
        let under = premul(Color32::from_rgb(200, 100, 50), -1.0);
        assert_eq!(over, premul(Color32::from_rgb(200, 100, 50), 1.0));
        assert_eq!(under, premul(Color32::from_rgb(200, 100, 50), 0.0));
    }

    #[test]
    fn hue_of_red() {
        assert!((rgb_to_hue(255, 0, 0) - 0.0).abs() < 1.0);
    }

    #[test]
    fn hue_of_green() {
        assert!((rgb_to_hue(0, 255, 0) - 120.0).abs() < 1.0);
    }

    #[test]
    fn hue_of_blue() {
        assert!((rgb_to_hue(0, 0, 255) - 240.0).abs() < 1.0);
    }

    #[test]
    fn hue_of_achromatic_is_zero() {
        assert_eq!(rgb_to_hue(128, 128, 128), 0.0);
    }

    #[test]
    fn hsl_red() {
        let c = hsl_to_rgb(0.0, 100.0, 50.0);
        assert!(color_approx_eq(c, Color32::from_rgb(255, 0, 0), 2));
    }

    #[test]
    fn hsl_achromatic_is_gray() {
        let c = hsl_to_rgb(0.0, 0.0, 50.0);
        assert_eq!(c.r(), c.g());
        assert_eq!(c.g(), c.b());
    }

    #[test]
    fn round_trip_dark_cyan() {
        let accent = Color32::from_rgb(0x00, 0xc8, 0xff);
        let h = rgb_to_hue(accent.r(), accent.g(), accent.b());
        // Hue should be in the cyan range (175–200°)
        assert!(h > 170.0 && h < 210.0, "hue={h}");
        // Round-trip: HSL with S=100, L=50 should recover a similar blue-cyan
        let back = hsl_to_rgb(h, 100.0, 50.0);
        assert!(color_approx_eq(back, accent, 20));
    }

    #[test]
    fn theme_keys_contains_all_presets() {
        assert_eq!(THEME_KEYS.len(), 7);
        assert!(THEME_KEYS.contains(&"dark-cyan"));
        assert!(THEME_KEYS.contains(&"amber"));
        assert!(THEME_KEYS.contains(&"purple"));
    }

    #[test]
    fn from_key_unknown_falls_back_to_dark_cyan() {
        let a = AppTheme::from_key("nonexistent");
        let b = AppTheme::from_key("dark-cyan");
        assert_eq!(a.accent, b.accent);
    }

    #[test]
    fn derived_colors_differ_from_accent() {
        let th = AppTheme::from_key("amber");
        // stat_label and text_muted must be desaturated vs accent
        assert_ne!(th.stat_label, th.accent);
        assert_ne!(th.text_muted, th.accent);
    }
}
