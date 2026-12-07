//! The design system every dialog is built from: one set of surfaces,
//! type sizes and controls, so Settings, the Control Center and the rest
//! look and behave the same. Modelled on Apple's grouped lists: a page has a
//! title, then groups — a small heading, a rounded card of rows separated by
//! hairlines, an optional footnote — and each row is a title (with an
//! optional subtitle) on the left and its control on the right.
//!
//! Navigation is a sidebar of [`nav_item`]s with coloured [`Icon`]s;
//! choices of two to five short options are a [`segmented`] control, longer
//! lists a [`dropdown`], on/off a [`toggle`]. Colours come from
//! [`DialogColors`], so everything follows Windows' light/dark mode.

use crate::theme::{self, DialogColors};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use std::ops::RangeInclusive;
use tzt_core::control::{Problem, ProblemAction, ProblemActionKind, Severity};

/// Row height without and with a subtitle.
pub const ROW_H: f32 = 46.0;
const ROW_H_SUB: f32 = 58.0;
/// Width of dropdowns and other right-hand controls, so they line up.
pub const CONTROL_W: f32 = 210.0;
/// Height of every control in a row — buttons, dropdowns, text fields,
/// segmented controls — so they line up.
pub const CONTROL_H: f32 = 28.0;
pub const SIDEBAR_W: f32 = 224.0;
/// [`slider_pct`]'s track and its value label, side by side.
const SLIDER_W: f32 = 150.0;
const PCT_LABEL_W: f32 = 40.0;
/// The whole width [`slider_pct`] takes in a row (its 6 px row spacing
/// included) — a control under it, like a [`meter`], lines up with it.
pub const SLIDER_PCT_W: f32 = SLIDER_W + PCT_LABEL_W + 6.0;
const CARD_RADIUS: u8 = 12;

// Semantic alert colours — independent of light/dark mode.
pub const C_WARN: Color32 = Color32::from_rgb(255, 180, 30);
pub const C_CRIT: Color32 = Color32::from_rgb(220, 60, 60);

// ── Surfaces ──────────────────────────────────────────────────────────────

/// The background of a dialog's panels; each call site sets its margin.
/// True while the UI is laid out right to left (Arabic).
pub fn rtl() -> bool {
    crate::i18n::is_arabic()
}

/// A sidebar on the reading side: left in English, right in Arabic.
pub fn side_panel(id: impl egui::AsIdSalt) -> egui::Panel {
    if rtl() {
        egui::Panel::right(id)
    } else {
        egui::Panel::left(id)
    }
}

/// Lines of text aligned to the reading side.
pub fn text_layout() -> Layout {
    if rtl() {
        Layout::top_down(Align::Max)
    } else {
        Layout::top_down(Align::Min)
    }
}

/// A row that starts on the reading side.
pub fn row_layout() -> Layout {
    if rtl() {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    }
}

/// A row of widgets starting on the reading side, as tall as its content —
/// what `ui.horizontal` is in a left-to-right UI. (`with_layout` would give
/// the row all the height left and centre its content in it.)
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, row_layout(), add).inner
}

/// The opposite side of a row: for controls after the text.
pub fn end_layout() -> Layout {
    if rtl() {
        Layout::left_to_right(Align::Center)
    } else {
        Layout::right_to_left(Align::Center)
    }
}

/// `text` laid out to `wrap`, aligned to the reading side. In Arabic the
/// galley is right-aligned: paint it at the right edge of its space.
fn layout_text(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    wrap: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, wrap);
    if rtl() {
        job.halign = Align::RIGHT;
    }
    ui.painter().layout_job(job)
}

pub fn dialog_frame(dc: &DialogColors) -> egui::Frame {
    egui::Frame::new()
        .fill(dc.bg)
        .inner_margin(egui::Margin::same(0))
}

/// A rounded card: what a group's rows sit on.
pub fn card_frame(dc: &DialogColors) -> egui::Frame {
    egui::Frame::new()
        .fill(dc.card)
        .stroke(Stroke::new(1.0_f32, dc.card_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(14, 4))
}

/// The dialog's title bar inside the window: big title left, `right`
/// (status, a button) on the right.
pub fn hero(ui: &mut Ui, dc: &DialogColors, id: &str, title: &str, right: impl FnOnce(&mut Ui)) {
    egui::Panel::top(format!("{id}_hero"))
        .frame(dialog_frame(dc).inner_margin(egui::Margin {
            left: 20,
            right: 20,
            top: 14,
            bottom: 12,
        }))
        .show_separator_line(true)
        .show(ui, |ui| {
            row(ui, |ui| {
                ui.label(RichText::new(title).size(20.0).strong().color(dc.title));
                ui.with_layout(end_layout(), right);
            });
        });
}

/// The window's own title bar, for a window without Windows' frame: the
/// app's mark and name, what `middle` adds, and the minimise, maximise and
/// close buttons. Dragging it moves the window; a double click maximises.
pub fn title_bar(ui: &mut Ui, dc: &DialogColors, id: &str, middle: impl FnOnce(&mut Ui)) {
    const H: f32 = 46.0;
    egui::Panel::top(format!("{id}_title_bar"))
        .exact_size(H)
        .frame(
            egui::Frame::NONE
                .fill(dc.bg)
                .inner_margin(egui::Margin::ZERO),
        )
        .show_separator_line(false)
        .show(ui, |ui| {
            let bar = ui.max_rect();
            let ctx = ui.ctx().clone();
            let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            // The caption buttons, always at the right, as in every Windows app.
            let bw = 46.0;
            let close_r = Rect::from_min_max(pos2(bar.right() - bw, bar.top()), bar.max);
            let max_r = close_r.translate(vec2(-bw, 0.0));
            let min_r = max_r.translate(vec2(-bw, 0.0));
            // Dragging anywhere else moves the window.
            let drag_area = Rect::from_min_max(bar.min, pos2(min_r.left(), bar.bottom()));
            let drag = ui.interact(
                drag_area,
                ui.scope_id().with("drag"),
                Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            let p = ui.painter();
            // The mark: VANTA's icon.
            let mark =
                Rect::from_center_size(pos2(bar.left() + 30.0, bar.center().y), vec2(24.0, 24.0));
            let icon = crate::brand::app_icon(ui.ctx());
            p.image(
                icon.id(),
                mark,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            p.text(
                pos2(mark.right() + 10.0, bar.center().y),
                egui::Align2::LEFT_CENTER,
                "VANTA",
                crate::fonts::heading(15.0),
                dc.title,
            );
            // What the page adds (the service's state), in the middle.
            let mid = Rect::from_min_max(
                pos2(mark.right() + 110.0, bar.top()),
                pos2(min_r.left() - 12.0, bar.bottom()),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(mid)
                    .layout(Layout::right_to_left(Align::Center)),
            );
            middle(&mut child);

            let caption = |ui: &mut Ui, r: Rect, key: &str, danger: bool| -> bool {
                let resp = ui.interact(r, ui.scope_id().with(key), Sense::click());
                let hover = ui.ctx().animate_bool(resp.id, resp.hovered());
                if hover > 0.0 {
                    let fill = if danger {
                        Color32::from_rgb(232, 17, 35).gamma_multiply(hover)
                    } else {
                        dc.inner.gamma_multiply(hover)
                    };
                    ui.painter().rect_filled(r, 0.0, fill);
                }
                resp.clicked()
            };
            let glyph = dc.text;
            let st = egui::Stroke::new(1.0, glyph);
            if caption(ui, min_r, "min", false) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            let c = min_r.center();
            ui.painter()
                .line_segment([pos2(c.x - 5.0, c.y), pos2(c.x + 5.0, c.y)], st);
            if caption(ui, max_r, "max", false) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            let c = max_r.center();
            if maximized {
                let back = Rect::from_center_size(c + vec2(2.0, -2.0), vec2(8.0, 8.0));
                ui.painter()
                    .rect_stroke(back, 1.0, st, egui::StrokeKind::Middle);
                let front = Rect::from_center_size(c + vec2(-1.0, 1.0), vec2(8.0, 8.0));
                ui.painter().rect_filled(front, 1.0, dc.bg);
                ui.painter()
                    .rect_stroke(front, 1.0, st, egui::StrokeKind::Middle);
            } else {
                ui.painter().rect_stroke(
                    Rect::from_center_size(c, vec2(10.0, 10.0)),
                    1.0,
                    st,
                    egui::StrokeKind::Middle,
                );
            }
            let close_hover = ui
                .ctx()
                .read_response(ui.scope_id().with("close"))
                .is_some_and(|r| r.hovered());
            if caption(ui, close_r, "close", true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            let c = close_r.center();
            let st = egui::Stroke::new(1.1, if close_hover { Color32::WHITE } else { glyph });
            ui.painter()
                .line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
            ui.painter()
                .line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], st);
        });
}

/// Lets a window without Windows' frame be resized from its edges and
/// corners, and draws its hairline border.
pub fn resize_edges(ui: &Ui, dc: &DialogColors) {
    use egui::{CursorIcon, ResizeDirection as D};
    let ctx = ui.ctx();
    let rect = ctx.content_rect();
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ui.painter()
        .clone()
        .with_layer_id(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("frame_edge"),
        ))
        .rect_stroke(
            rect,
            0.0,
            egui::Stroke::new(1.0, dc.card_border),
            egui::StrokeKind::Inside,
        );
    if maximized {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let e = 6.0;
    let l = pos.x - rect.left() < e;
    let r = rect.right() - pos.x < e;
    let t = pos.y - rect.top() < e;
    let b = rect.bottom() - pos.y < e;
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((D::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cursor)) = dir {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

/// Motion, the same everywhere: how long things take and how they ease, so
/// the app moves as one piece.
pub mod motion {
    use eframe::egui;

    /// A pointer passing over something, a mark appearing.
    pub const QUICK: f32 = 0.15;
    /// Something opening, sliding or changing place.
    pub const SMOOTH: f32 = 0.20;
    /// How far new content rises into place, in points.
    pub const RISE: f32 = 10.0;

    /// Fast away, soft landing: 0..1 in, 0..1 out.
    pub fn ease(t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    /// How far in (0..1, eased) the thing shown under `id` is since `key`
    /// last changed: 0 on the frame it changes, 1 once it has settled. The
    /// first thing ever shown under `id` is simply there.
    pub fn entered(ctx: &egui::Context, id: egui::Id, key: u64) -> f32 {
        let now = ctx.input(|i| i.time);
        let kept: Option<(u64, f64)> = ctx.data(|d| d.get_temp(id));
        let since = match kept {
            Some((k, since)) if k == key => since,
            // Nothing before it: no entrance.
            None => {
                ctx.data_mut(|d| d.insert_temp(id, (key, f64::NEG_INFINITY)));
                return 1.0;
            }
            Some(_) => {
                ctx.data_mut(|d| d.insert_temp(id, (key, now)));
                now
            }
        };
        let t = ((now - since) as f32 / SMOOTH).clamp(0.0, 1.0);
        if t < 1.0 {
            ctx.request_repaint();
        }
        ease(t)
    }

    /// The rest of `ui` fades in and rises into place whenever `key`
    /// changes (a new page, another tab).
    pub fn enter(ui: &mut egui::Ui, id: egui::Id, key: u64) {
        let t = entered(ui.ctx(), id, key);
        if t < 1.0 {
            ui.set_opacity(t);
            ui.add_space((1.0 - t) * RISE);
        }
    }

    /// 0..1 as the pointer comes over something and leaves it.
    pub fn hover(ctx: &egui::Context, id: egui::Id, over: bool) -> f32 {
        ctx.animate_bool_with_time(id, over, QUICK)
    }

    #[cfg(test)]
    mod tests {
        use super::{ease, entered};
        use eframe::egui;

        #[test]
        fn easing_starts_fast_and_lands_softly() {
            assert_eq!(ease(0.0), 0.0);
            assert_eq!(ease(1.0), 1.0);
            // Past half way at a third of the time, nearly there at two.
            assert!(ease(0.33) > 0.65);
            assert!(ease(0.66) > 0.95);
            assert_eq!(ease(2.0), 1.0);
            assert_eq!(ease(-1.0), 0.0);
        }

        #[test]
        fn new_content_comes_in_over_a_fifth_of_a_second() {
            let ctx = egui::Context::default();
            let id = egui::Id::unique("test-entered");
            let at = |time: f64, key: u64| {
                let mut got = 0.0;
                let input = egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| got = entered(ui.ctx(), id, key));
                // Nothing draws these frames.
                out.textures_delta.clear();
                got
            };
            // The first thing shown is simply there.
            assert_eq!(at(1.0, 7), 1.0);
            assert_eq!(at(1.5, 7), 1.0);
            // Another one starts from nothing and settles.
            assert_eq!(at(2.0, 8), 0.0);
            let half = at(2.1, 8);
            assert!(half > 0.5 && half < 1.0, "{half}");
            assert_eq!(at(2.3, 8), 1.0);
            // Going back comes in again.
            assert_eq!(at(3.0, 7), 0.0);
        }
    }
}

/// A page's title and what it is about, above its groups.
pub fn page_header(ui: &mut Ui, dc: &DialogColors, title: &str, subtitle: &str) {
    // A second part of a page drawn under the first keeps the first's title.
    if ui
        .ctx()
        .data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(SKIP_HEADER)))
        .unwrap_or(false)
    {
        return;
    }
    ui.with_layout(text_layout(), |ui| {
        ui.label(
            RichText::new(title)
                .font(crate::fonts::heading(28.0))
                .color(dc.title),
        );
        if !subtitle.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(subtitle).size(13.5).color(dc.muted)).wrap());
        }
    });
    ui.add_space(22.0);
}

const SKIP_HEADER: &str = "ui_kit_skip_page_header";

/// The next [`page_header`] draws nothing: for a page made of two parts,
/// each written to stand alone.
pub fn skip_next_page_header(ui: &Ui) {
    ui.ctx()
        .data_mut(|d| d.insert_temp(egui::Id::unique(SKIP_HEADER), true));
}

/// A section's heading over content that isn't a group of rows.
pub fn section_header(ui: &mut Ui, dc: &DialogColors, text: &str) {
    row(ui, |ui| {
        ui.add_space(4.0);
        ui.label(
            RichText::new(crate::i18n::tr(text))
                .font(crate::fonts::medium(13.5))
                .color(dc.muted),
        );
    });
    ui.add_space(8.0);
}

/// A note that needs reading: a soft tinted box with a bar in `color`.
pub fn callout(ui: &mut Ui, dc: &DialogColors, color: Color32, text: &str) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.28)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(text_layout(), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(crate::i18n::tr(text))
                            .size(12.5)
                            .color(dc.text),
                    )
                    .wrap(),
                );
            });
        });
    ui.add_space(8.0);
}

/// The clashes the conflict check found, one note each (nothing when
/// there are none).
pub fn conflict_notes(ui: &mut Ui, dc: &DialogColors) {
    for c in crate::conflicts::current() {
        let text = crate::i18n::trf(
            "{} is running. {}",
            &[&c.program, &crate::i18n::tr(c.detail)],
        );
        callout(ui, dc, C_WARN, &text);
    }
}

/// A small muted line of explanation (a group's footnote, a hint).
pub fn footnote(ui: &mut Ui, dc: &DialogColors, text: &str) {
    ui.with_layout(text_layout(), |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(dc.muted)).wrap());
    });
}

/// A group: optional heading, a card of rows, optional footnote.
pub fn group(
    ui: &mut Ui,
    dc: &DialogColors,
    header: Option<&str>,
    footer: Option<&str>,
    add: impl FnOnce(&mut Group<'_>),
) {
    if let Some(header) = header {
        ui.add_space(2.0);
        row(ui, |ui| {
            ui.add_space(4.0);
            ui.label(
                RichText::new(header)
                    .font(crate::fonts::medium(13.5))
                    .color(dc.muted),
            );
        });
        ui.add_space(6.0);
    }
    card_frame(dc).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut g = Group { ui, dc, rows: 0 };
        add(&mut g);
    });
    if let Some(footer) = footer {
        ui.add_space(4.0);
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(4, 0))
            .show(ui, |ui| footnote(ui, dc, footer));
    }
    ui.add_space(24.0);
}

/// A card of exactly `size`, for content that scrolls (release notes, a
/// log): the card is allocated and painted first and the content placed
/// inside it, clipped, so nothing in it can make the card wider than the
/// page or taller than `size`.
pub fn fixed_card(ui: &mut Ui, dc: &DialogColors, size: Vec2, add: impl FnOnce(&mut Ui)) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(CARD_RADIUS), dc.card);
    p.rect_stroke(
        rect,
        CornerRadius::same(CARD_RADIUS),
        Stroke::new(1.0_f32, dc.card_border),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(14.0, 10.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    add(&mut child);
}

/// The rows of one [`group`]; each one after the first gets a hairline.
pub struct Group<'a> {
    ui: &'a mut Ui,
    dc: &'a DialogColors,
    rows: usize,
}

/// What leads a row.
#[derive(Clone, Copy)]
enum Lead {
    None,
    Icon(Option<egui::TextureId>),
    /// A picture's texture and size.
    Picture(Option<(egui::TextureId, egui::Vec2)>),
}

/// Width of a picture preview in a row (16:9).
const PICTURE_W: f32 = 96.0;

/// A picture's preview in `r`: cropped to fill the frame (like Fill),
/// rounded and outlined; an empty frame while it loads, or when there is
/// none. `picture` is its texture and size.
pub fn paint_picture(
    ui: &Ui,
    dc: &DialogColors,
    r: Rect,
    picture: Option<(egui::TextureId, egui::Vec2)>,
) {
    let rounding = CornerRadius::same(4);
    ui.painter().rect_filled(r, rounding, dc.inset);
    if let Some((id, size)) = picture {
        let (img, frame) = (size.x / size.y.max(1.0), r.width() / r.height().max(1.0));
        let uv = if img > frame {
            let w = frame / img;
            Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
        } else {
            let h = img / frame;
            Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
        };
        egui::Image::new((id, r.size()))
            .uv(uv)
            .corner_radius(rounding)
            .paint_at(ui, r);
    }
    ui.painter().rect_stroke(
        r,
        rounding,
        Stroke::new(1.0_f32, dc.card_border),
        egui::StrokeKind::Inside,
    );
}

/// One choice in a drop-down list, led by its picture's preview (the
/// Wallpaper Engine library). `load` gives the preview and is only called
/// while the row is in view, so a long list only loads what is seen.
/// Returns whether it was clicked.
pub fn picture_choice(
    ui: &mut Ui,
    dc: &DialogColors,
    selected: bool,
    title: &str,
    load: impl FnOnce() -> Option<egui::TextureHandle>,
) -> bool {
    let h = 44.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    if selected || resp.hovered() {
        let fill = if selected {
            dc.tab_active.gamma_multiply(0.35)
        } else {
            dc.inner
        };
        ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    }
    let pic_h = h - 8.0;
    let pic = Rect::from_min_size(
        pos2(rect.left() + 4.0, rect.top() + 4.0),
        vec2(pic_h * 16.0 / 9.0, pic_h),
    );
    let texture = load();
    paint_picture(
        ui,
        dc,
        pic,
        texture.as_ref().map(|t| (t.id(), t.size_vec2())),
    );
    let x = pic.right() + 8.0;
    let mut job = egui::text::LayoutJob::simple(
        title.to_owned(),
        FontId::proportional(12.5),
        dc.title,
        (rect.right() - x - 4.0).max(40.0),
    );
    job.wrap.max_rows = 2;
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(x, y), galley, dc.title);
    resp.clicked()
}

impl Group<'_> {
    fn divider(&mut self) {
        if self.rows > 0 {
            let x = self.ui.available_rect_before_wrap().x_range();
            let y = self.ui.cursor().top();
            self.ui
                .painter()
                .hline(x, y, Stroke::new(1.0_f32, self.dc.card_border));
        }
        self.rows += 1;
    }

    /// A row: `title` (and `subtitle`) left, `control` right-aligned.
    pub fn row(&mut self, title: &str, subtitle: Option<&str>, control: impl FnOnce(&mut Ui)) {
        self.row_inner(Lead::None, title, subtitle, control);
    }

    /// A row led by a program's icon (a generic one when `icon` is None, so
    /// rows line up).
    pub fn row_icon(
        &mut self,
        icon: Option<&egui::TextureHandle>,
        title: &str,
        subtitle: Option<&str>,
        control: impl FnOnce(&mut Ui),
    ) {
        self.row_inner(
            Lead::Icon(icon.map(egui::TextureHandle::id)),
            title,
            subtitle,
            control,
        );
    }

    /// A row led by a picture's preview, cropped to fill a 16:9 frame (an
    /// empty frame while it loads, or when there is none).
    pub fn row_picture(
        &mut self,
        picture: Option<&egui::TextureHandle>,
        title: &str,
        subtitle: Option<&str>,
        control: impl FnOnce(&mut Ui),
    ) {
        let picture = picture.map(|t| (t.id(), t.size_vec2()));
        self.row_inner(Lead::Picture(picture), title, subtitle, control);
    }

    fn row_inner(
        &mut self,
        lead_with: Lead,
        title: &str,
        subtitle: Option<&str>,
        control: impl FnOnce(&mut Ui),
    ) {
        self.divider();
        // Room for the icon before the text.
        let lead = match lead_with {
            Lead::None => 0.0,
            Lead::Icon(_) => 34.0,
            Lead::Picture(_) => PICTURE_W + 12.0,
        };
        let dc = self.dc;
        let w = self.ui.available_width();
        // The text is laid out first, at the width left of a typical
        // control, so a wrapping subtitle makes the row taller instead of
        // running into the next one.
        let texts = |ui: &Ui, wrap: f32| {
            let title = layout_text(ui, title, crate::fonts::medium(14.0), dc.title, wrap);
            let sub =
                subtitle.map(|s| layout_text(ui, s, FontId::proportional(12.0), dc.muted, wrap));
            (title, sub)
        };
        let text_h = |t: &(
            std::sync::Arc<egui::Galley>,
            Option<std::sync::Arc<egui::Galley>>,
        )| { t.0.size().y + t.1.as_ref().map_or(0.0, |g| g.size().y + 2.0) };
        let estimate = texts(self.ui, (w - CONTROL_W - 16.0 - lead).max(80.0));
        let base = match lead_with {
            Lead::Picture(_) => PICTURE_W * 9.0 / 16.0 + 16.0,
            _ if subtitle.is_some() => ROW_H_SUB,
            _ => ROW_H,
        };
        let h = base.max(text_h(&estimate) + 16.0);
        self.ui
            .allocate_ui_with_layout(vec2(w, h), end_layout(), |ui| {
                ui.set_min_height(h);
                ui.spacing_mut().item_spacing.x = 6.0;
                let row = ui.max_rect();
                control(ui);
                // What the control left, minus a gap.
                let wrap = (ui.available_width() - 12.0 - lead).max(60.0);
                let laid = texts(ui, wrap);
                let mut y = row.center().y - text_h(&laid) / 2.0;
                let (title, sub) = laid;
                let title_h = title.size().y;
                // The lead sits on the reading side: left, or right in Arabic.
                let rtl = rtl();
                if let Lead::Picture(picture) = lead_with {
                    let left = if rtl {
                        row.right() - PICTURE_W
                    } else {
                        row.left()
                    };
                    let r = Rect::from_min_size(
                        pos2(left, row.center().y - PICTURE_W * 9.0 / 32.0),
                        vec2(PICTURE_W, PICTURE_W * 9.0 / 16.0),
                    );
                    paint_picture(ui, dc, r, picture);
                }
                if let Lead::Icon(icon) = lead_with {
                    let cx = if rtl {
                        row.right() - 12.0
                    } else {
                        row.left() + 12.0
                    };
                    let r = Rect::from_center_size(pos2(cx, row.center().y), vec2(24.0, 24.0));
                    match icon {
                        Some(id) => {
                            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                            ui.painter().image(id, r, uv, Color32::WHITE);
                        }
                        None => {
                            ui.painter().rect_filled(r, CornerRadius::same(6), dc.inner);
                            paint_glyph(ui.painter(), r.shrink(5.0), Icon::Rules, dc.muted);
                        }
                    }
                }
                // Right-aligned galleys (Arabic) are painted from their right edge.
                let x = if rtl {
                    row.right() - lead
                } else {
                    row.left() + lead
                };
                ui.painter().galley(pos2(x, y), title, dc.title);
                if let Some(sub) = sub {
                    y += title_h + 2.0;
                    ui.painter().galley(pos2(x, y), sub, dc.muted);
                }
            });
    }

    /// Free-form content as one row (a table, a note).
    pub fn block(&mut self, add: impl FnOnce(&mut Ui)) {
        self.divider();
        self.ui.add_space(10.0);
        add(self.ui);
        self.ui.add_space(10.0);
    }

    pub fn ui(&mut self) -> &mut Ui {
        self.ui
    }
}

// ── Controls ──────────────────────────────────────────────────────────────

/// An on/off switch, animated.
pub fn toggle(ui: &mut Ui, dc: &DialogColors, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, ""));
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(14),
            Stroke::new(1.5_f32, dc.toggle_on),
            StrokeKind::Outside,
        );
    }
    if resp.hovered() && ui.is_enabled() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let t = ui
            .ctx()
            .animate_bool_with_time(resp.id, *on, theme::tokens::MOTION);
        let dim = if ui.is_enabled() { 1.0 } else { 0.4 };
        let bg = dc
            .toggle_off
            .lerp_to_gamma(dc.toggle_on, t)
            .gamma_multiply(dim);
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(12), bg);
        let r = rect.height() / 2.0 - 2.5;
        let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
        p.circle_filled(
            pos2(x, rect.center().y + 1.0),
            r,
            Color32::from_black_alpha(50),
        );
        p.circle_filled(
            pos2(x, rect.center().y),
            r,
            Color32::WHITE.gamma_multiply(dim),
        );
    }
    resp
}

/// A one-line text field `width` wide and as tall as the other controls:
/// an inset plate whose edge turns to the accent colour while it is typed
/// in. `hint` shows while it is empty (already in the user's language).
pub fn field(
    ui: &mut Ui,
    dc: &DialogColors,
    text: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, CONTROL_H), Sense::hover());
    // The plate is painted under the text, with what the text then says
    // about focus.
    let plate = ui.painter().add(Shape::Noop);
    let layout = if rtl() {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(theme::tokens::SPACE_S + 2.0, 0.0)))
            .layout(layout),
    );
    let resp = child.add(
        egui::TextEdit::singleline(text)
            .frame(egui::Frame::NONE)
            .hint_text(hint)
            .text_color(dc.text)
            .desired_width(f32::INFINITY),
    );
    let focus = ui.ctx().animate_bool_with_time(
        resp.id.with("focus"),
        resp.has_focus(),
        theme::tokens::MOTION_FAST,
    );
    let dim = if ui.is_enabled() { 1.0 } else { 0.5 };
    ui.painter().set(
        plate,
        egui::epaint::RectShape::new(
            rect,
            CornerRadius::same(theme::tokens::RADIUS_CONTROL),
            dc.inset.gamma_multiply(dim),
            Stroke::new(
                1.0 + 0.5 * focus,
                dc.btn_sec_border.lerp_to_gamma(dc.toggle_on, focus),
            ),
            StrokeKind::Inside,
        ),
    );
    resp
}

/// Every component of the kit on one page, each in its states: what a
/// development build shows in place of General when `TZT_RIG_GALLERY` is
/// set, to look the whole system over at once.
#[cfg(debug_assertions)]
pub fn gallery(ui: &mut Ui, dc: &DialogColors) {
    use theme::ButtonKind;
    #[derive(Clone)]
    struct State {
        on: bool,
        off: bool,
        choice: u8,
        pct: f64,
        steps: i32,
        text: String,
        empty: String,
        pick: u8,
    }
    let id = egui::Id::unique("kit-gallery");
    let mut s = ui.ctx().data(|d| d.get_temp::<State>(id)).unwrap_or(State {
        on: true,
        off: false,
        choice: 1,
        pct: 0.6,
        steps: 25,
        text: "Text".to_owned(),
        empty: String::new(),
        pick: 0,
    });
    page_header(
        ui,
        dc,
        "Components",
        "Every piece the screens are built from.",
    );
    group(
        ui,
        dc,
        Some("Buttons"),
        Some("Primary, secondary, text and danger; then one that can't be used."),
        |g| {
            g.row("Buttons", Some("Hover, press and Tab to each"), |ui| {
                theme::button(ui, dc, "Disabled", ButtonKind::Secondary, false);
                theme::button(ui, dc, "Delete", ButtonKind::Danger, true);
                theme::button(ui, dc, "Text", ButtonKind::Text, true);
                theme::button(ui, dc, "Secondary", ButtonKind::Secondary, true);
                theme::button(ui, dc, "Primary", ButtonKind::Primary, true);
            });
        },
    );
    group(ui, dc, Some("Choices"), None, |g| {
        g.row("Switch", Some("On and off"), |ui| {
            toggle(ui, dc, &mut s.off);
            toggle(ui, dc, &mut s.on);
        });
        g.row("Segmented control", None, |ui| {
            segmented(
                ui,
                dc,
                &mut s.choice,
                &[(0, "One"), (1, "Two"), (2, "Three")],
            );
        });
        g.row("Drop-down", None, |ui| {
            let names = ["First", "Second", "Third"];
            dropdown(ui, "gallery-drop", names[usize::from(s.pick)], |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut s.pick, i as u8, *name);
                }
            });
        });
        g.row("Chips", None, |ui| {
            chip(ui, dc, "Chosen", true);
            chip(ui, dc, "Plain", false);
        });
    });
    group(ui, dc, Some("Values"), None, |g| {
        g.row("Slider, percent", None, |ui| {
            slider_pct(ui, dc, &mut s.pct, 0.0..=1.0);
        });
        g.row("Slider, steps", None, |ui| {
            slider_range(ui, dc, &mut s.steps, 5..=60, 5, " min");
        });
        g.row("Field", Some("Filled, and empty with its hint"), |ui| {
            field(ui, dc, &mut s.empty, "Hint", 120.0);
            field(ui, dc, &mut s.text, "Hint", 120.0);
        });
    });
    group(
        ui,
        dc,
        Some("Notes"),
        Some("A footnote under a group reads like this."),
        |g| {
            g.row("Status", None, |ui| {
                status(ui, C_BAD, "Problem");
                status(ui, C_ATTENTION, "Attention");
                status(ui, C_GOOD, "Good");
            });
            g.row("Needs VANTA", None, |ui| {
                needs_vanta_badge(ui, dc);
            });
        },
    );
    callout(
        ui,
        dc,
        C_WARN,
        "A callout says one thing the user should know before going on.",
    );
    ui.ctx().data_mut(|d| d.insert_temp(id, s));
}

/// A segmented control: one of a few short options, all visible at once.
/// Returns whether the value changed.
pub fn segmented<T: PartialEq + Clone>(
    ui: &mut Ui,
    dc: &DialogColors,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let font = FontId::proportional(12.0);
    let seg_w = options
        .iter()
        .map(|(_, l)| {
            ui.painter()
                .layout_no_wrap(l.to_string(), font.clone(), dc.text)
                .size()
                .x
        })
        .fold(0.0_f32, f32::max)
        + 24.0;
    let size = vec2(seg_w * options.len() as f32 + 4.0, CONTROL_H);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter().clone();
    let track = if dc.is_dark {
        Color32::from_gray(22)
    } else {
        Color32::from_gray(222)
    };
    let raised = if dc.is_dark {
        Color32::from_gray(70)
    } else {
        Color32::WHITE
    };
    p.rect_filled(rect, CornerRadius::same(8), track);
    let mut changed = false;
    for (i, (v, label)) in options.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(rect.left() + 2.0 + i as f32 * seg_w, rect.top() + 2.0),
            vec2(seg_w, rect.height() - 4.0),
        );
        let id = egui::Id::unique(("segmented", rect.min.x as i32, rect.min.y as i32, i));
        let resp = ui.interact(r, id, Sense::click());
        let selected = *value == *v;
        if selected {
            p.rect_filled(r, CornerRadius::same(6), raised);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(6), raised.gamma_multiply(0.35));
        }
        if resp.hovered() && ui.is_enabled() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let color = if selected { dc.title } else { dc.muted };
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            *label,
            font.clone(),
            color,
        );
        if resp.clicked() && !selected {
            *value = v.clone();
            changed = true;
        }
    }
    changed
}

/// A drop-down list of [`CONTROL_W`] width.
pub fn dropdown(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    selected: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut Ui),
) -> Response {
    combo(ui, id, CONTROL_W, selected, add)
}

/// A drop-down list of `width`, as tall as the other controls
/// ([`CONTROL_H`]). Every drop-down goes through here.
pub fn combo(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    width: f32,
    selected: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut Ui),
) -> Response {
    // The list is given exactly width to live in: a long choice is then cut
    // with an ellipsis instead of pushing the control wider than its row.
    ui.allocate_ui(egui::vec2(width, CONTROL_H), |ui| {
        ui.set_max_width(width);
        ui.spacing_mut().interact_size.y = CONTROL_H;
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .height(320.0)
            .truncate()
            .selected_text(selected)
            .show_ui(ui, add)
            .response
    })
    .inner
}

/// A slider with its value shown to the right of it, as a percentage.
/// For a row's control (right-to-left layout). Returns whether it changed.
pub fn slider_pct(
    ui: &mut Ui,
    dc: &DialogColors,
    value: &mut f64,
    range: RangeInclusive<f64>,
) -> bool {
    ui.add_sized(
        [PCT_LABEL_W, 20.0],
        egui::Label::new(
            RichText::new(format!("{:.0} %", *value * 100.0))
                .size(12.0)
                .color(dc.text),
        ),
    );
    ui.spacing_mut().slider_width = SLIDER_W;
    // Whole percents, and only an actual drag writes the value: a stepped
    // float slider snaps a stored 0.87 to 0.85 the moment it is drawn,
    // which reads as an edit (an "Unsaved changes" nobody made).
    let pct = |v: f64| (v * 100.0).round() as i32;
    let mut p = pct(*value);
    let changed = ui
        .add(
            egui::Slider::new(&mut p, pct(*range.start())..=pct(*range.end()))
                .show_value(false)
                .trailing_fill(true),
        )
        .changed()
        && p != pct(*value);
    if changed {
        *value = f64::from(p) / 100.0;
    }
    changed
}

/// A whole-number slider 0–`max` with its value beside it, the same look and
/// width as [`slider_pct`] — for a device's own scale (sidetone 0–20). The
/// response says when a drag ends, for values that are sent to a device
/// once rather than on every step.
pub fn slider_steps(ui: &mut Ui, dc: &DialogColors, value: &mut u8, max: u8) -> Response {
    ui.add_sized(
        [PCT_LABEL_W, 20.0],
        egui::Label::new(RichText::new(value.to_string()).size(12.0).color(dc.text)),
    );
    ui.spacing_mut().slider_width = SLIDER_W;
    ui.add(
        egui::Slider::new(value, 0..=max)
            .show_value(false)
            .trailing_fill(true),
    )
}

/// A whole-number slider over `range` in steps of `step`, its value and
/// `unit` beside it ("−5°", "20 %") — the same look and width as
/// [`slider_pct`], for a device's own scale that can go below zero. A range
/// spanning 100× or more (DPI 50–36 000) is logarithmic, so the values in
/// everyday use aren't crowded into its first tenth. The
/// response says when a drag ends (send to a device then).
pub fn slider_range(
    ui: &mut Ui,
    dc: &DialogColors,
    value: &mut i32,
    range: RangeInclusive<i32>,
    step: i32,
    unit: &str,
) -> Response {
    ui.add_sized(
        [PCT_LABEL_W, 20.0],
        egui::Label::new(
            RichText::new(format!("{value}{unit}"))
                .size(12.0)
                .color(dc.text),
        ),
    );
    ui.spacing_mut().slider_width = SLIDER_W;
    ui.add(
        egui::Slider::new(value, range.clone())
            .step_by(f64::from(step.max(1)))
            .logarithmic(*range.start() > 0 && *range.end() >= 100 * *range.start())
            .show_value(false)
            .trailing_fill(true),
    )
}

/// Text field for an optional threshold value; hint "—" when None.
pub fn threshold_field(ui: &mut Ui, value: &mut Option<u8>) {
    let mut text = value.map(|v| v.to_string()).unwrap_or_default();
    let resp = ui.add_sized(
        [48.0, CONTROL_H],
        egui::TextEdit::singleline(&mut text)
            .align(egui::Align2::CENTER_CENTER)
            .hint_text("—")
            .font(egui::TextStyle::Monospace),
    );
    if resp.changed() {
        *value = text.trim().parse::<u8>().ok();
    }
}

/// A live level meter (#427): a row of rounded segments, lit in green up to
/// `level` (0–1), the rest in the switch's off colour. The lit part falls
/// back smoothly instead of flickering with every peak, and the meter keeps
/// repainting itself while shown. `id_salt` keeps the smoothing apart when
/// several meters are on screen.
pub fn meter(ui: &mut Ui, dc: &DialogColors, id_salt: &str, level: f32, width: f32) -> Response {
    const SEGMENTS: usize = 24;
    const GAP: f32 = 2.0;
    const FALL_PER_SEC: f32 = 1.2;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 8.0), Sense::hover());
    let id = ui.scope_id().with(("meter", id_salt));
    let now = ui.input(|i| i.time);
    let (prev, at) = ui
        .data(|d| d.get_temp::<(f32, f64)>(id))
        .unwrap_or((0.0, now));
    let fallen = prev - FALL_PER_SEC * (now - at) as f32;
    let shown = level.clamp(0.0, 1.0).max(fallen).max(0.0);
    ui.data_mut(|d| d.insert_temp(id, (shown, now)));
    if ui.is_rect_visible(rect) {
        let seg_w = (rect.width() - GAP * (SEGMENTS - 1) as f32) / SEGMENTS as f32;
        let lit = (shown * SEGMENTS as f32).round() as usize;
        let p = ui.painter();
        for i in 0..SEGMENTS {
            let x = rect.left() + i as f32 * (seg_w + GAP);
            let seg = egui::Rect::from_min_size(pos2(x, rect.top()), vec2(seg_w, rect.height()));
            let color = if i < lit { C_GOOD } else { dc.toggle_off };
            p.rect_filled(seg, CornerRadius::same(2), color);
        }
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
    resp
}

/// Small clickable reorder button with a painted triangle arrow.
pub fn arrow_btn(ui: &mut Ui, dc: &DialogColors, down: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(5), dc.inner);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let color = if resp.hovered() { dc.title } else { dc.muted };
        let c = rect.center();
        let tri = if down {
            vec![
                pos2(c.x - 5.0, c.y - 3.0),
                pos2(c.x + 5.0, c.y - 3.0),
                pos2(c.x, c.y + 4.0),
            ]
        } else {
            vec![
                pos2(c.x, c.y - 4.0),
                pos2(c.x + 5.0, c.y + 3.0),
                pos2(c.x - 5.0, c.y + 3.0),
            ]
        };
        ui.painter()
            .add(Shape::convex_polygon(tri, color, Stroke::NONE));
    }
    resp
}

/// Shows or hides `key` in `list`; a shown key goes back to its place in
/// `order` (the registry's natural order), not to the end.
pub fn toggle_in_order(list: &mut Vec<String>, key: &str, on: bool, order: &[&str]) {
    let present = list.iter().any(|k| k == key);
    if on && !present {
        let rank = |k: &str| order.iter().position(|o| *o == k).unwrap_or(usize::MAX);
        let at = list
            .iter()
            .position(|k| rank(k) > rank(key))
            .unwrap_or(list.len());
        list.insert(at, key.to_string());
    } else if !on {
        list.retain(|k| k != key);
    }
}

/// Moves `key` one place up (`-1`) or down (`1`) in `list`.
pub fn move_by(list: &mut [String], key: &str, delta: isize) {
    if let Some(i) = list.iter().position(|k| k == key) {
        let j = i as isize + delta;
        if (0..list.len() as isize).contains(&j) {
            list.swap(i, j as usize);
        }
    }
}

/// One row per `(key, label)` in a group: a switch to show it and, while
/// shown, arrows to move it. Shown items come first, in their order; the
/// rest follow in the registry's order. `unavailable` keys are greyed out.
pub fn ordered_rows(
    g: &mut Group<'_>,
    list: &mut Vec<String>,
    items: &[(&str, String)],
    unavailable: impl Fn(&str) -> bool,
) {
    ordered_rows_with(g, list, items, unavailable, |_, _| {});
}

/// [`ordered_rows`] with one more control per shown item, left of its arrows:
/// `extra(ui, key)` (the row lays out right to left) — the panels' Full /
/// Compact choice (#596).
pub fn ordered_rows_with(
    g: &mut Group<'_>,
    list: &mut Vec<String>,
    items: &[(&str, String)],
    unavailable: impl Fn(&str) -> bool,
    mut extra: impl FnMut(&mut Ui, &str),
) {
    let dc = g.dc;
    let order: Vec<&str> = items.iter().map(|(k, _)| *k).collect();
    let mut rows: Vec<&(&str, String)> = list
        .iter()
        .filter_map(|k| items.iter().find(|(i, _)| i == k))
        .collect();
    rows.extend(items.iter().filter(|(k, _)| !list.iter().any(|l| l == k)));
    let shown = list.len();
    let mut toggle_to: Option<(&str, bool)> = None;
    let mut shift: Option<(&str, isize)> = None;
    for (key, label) in rows {
        let pos = list.iter().position(|k| k == key);
        let off = unavailable(key);
        g.row(label, off.then_some("Not available on this PC"), |ui| {
            ui.add_enabled_ui(!off, |ui| {
                let mut on = pos.is_some();
                if toggle(ui, dc, &mut on).changed() {
                    toggle_to = Some((key, on));
                }
                ui.add_space(8.0);
                if let Some(i) = pos {
                    // A missing arrow keeps its place — allocated like the
                    // arrow, so the item spacing after it is the same too and
                    // what `extra` draws lines up on every row.
                    let blank = |ui: &mut Ui| {
                        ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    };
                    if i + 1 < shown {
                        if arrow_btn(ui, dc, true).on_hover_text("Move down").clicked() {
                            shift = Some((key, 1));
                        }
                    } else {
                        blank(ui);
                    }
                    if i > 0 {
                        if arrow_btn(ui, dc, false).on_hover_text("Move up").clicked() {
                            shift = Some((key, -1));
                        }
                    } else {
                        blank(ui);
                    }
                    extra(ui, key);
                }
            });
        });
    }
    if let Some((key, on)) = toggle_to {
        toggle_in_order(list, key, on, &order);
    }
    if let Some((key, delta)) = shift {
        move_by(list, key, delta);
    }
}

/// Colour circles to pick from, the chosen one ringed. Returns whether the
/// choice changed.
pub fn swatches(
    ui: &mut Ui,
    dc: &DialogColors,
    value: &mut String,
    options: &[(&str, Color32, &str)],
) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing.x = 8.0;
    // Right-to-left row: add in reverse so they read left to right.
    for (key, color, name) in options.iter().rev() {
        let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        let selected = value == key;
        let p = ui.painter();
        if selected {
            p.circle_stroke(rect.center(), 10.5, Stroke::new(2.0_f32, dc.title));
        }
        p.circle_filled(rect.center(), if selected { 7.0 } else { 9.0 }, *color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text(*name).clicked() && !selected {
            *value = key.to_string();
            changed = true;
        }
    }
    changed
}

// ── Navigation ────────────────────────────────────────────────────────────

/// A small heading between groups of sidebar items.
pub fn nav_header(ui: &mut Ui, dc: &DialogColors, text: &str) {
    ui.add_space(10.0);
    row(ui, |ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(text).size(11.0).strong().color(dc.muted));
    });
    ui.add_space(2.0);
}

/// What a list or pane shows while it has nothing: a quiet drawn mark, what
/// is missing, and what to do about it — in the middle of the room left.
pub fn empty_state(ui: &mut Ui, dc: &DialogColors, title: &str, hint: &str) {
    let room = ui.available_rect_before_wrap();
    let width = room.width().min(340.0);
    let top = room.top() + ((room.height() - 150.0) * 0.38).max(16.0);
    let column = Rect::from_min_size(
        pos2((room.center().x - width / 2.0).round(), top),
        vec2(width, 150.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
        ui.vertical_centered(|ui| {
            let (mark, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(mark.center(), 28.0, dc.inner);
            p.circle_stroke(mark.center(), 28.0, Stroke::new(1.0, dc.card_border));
            // Three rising bars: something will be drawn here.
            for (i, h) in [8.0_f32, 14.0, 20.0].into_iter().enumerate() {
                let x = mark.center().x - 9.0 + i as f32 * 9.0;
                p.rect_filled(
                    Rect::from_min_max(
                        pos2(x - 2.5, mark.center().y + 10.0 - h),
                        pos2(x + 2.5, mark.center().y + 10.0),
                    ),
                    CornerRadius::same(2),
                    dc.muted.gamma_multiply(0.7),
                );
            }
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(crate::i18n::tr(title))
                    .font(crate::fonts::medium(15.0))
                    .color(dc.title),
            );
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(crate::i18n::tr(hint))
                        .size(12.5)
                        .color(dc.muted),
                )
                .wrap(),
            );
        });
    });
}

/// A sidebar item: coloured icon and label, filled while selected.
pub fn nav_item(
    ui: &mut Ui,
    dc: &DialogColors,
    icon: Icon,
    label: &str,
    selected: bool,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let hover =
        ui.ctx()
            .animate_bool_with_time(resp.id.with("hover"), resp.hovered(), motion::QUICK);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let rtl = rtl();
        if resp.has_focus() {
            p.rect_stroke(
                rect.shrink(1.0),
                CornerRadius::same(8),
                Stroke::new(1.5_f32, dc.toggle_on),
                StrokeKind::Inside,
            );
        }
        if selected {
            // A soft wash of the brand colour and a short bar at the
            // reading side: chosen, without shouting.
            p.rect_filled(
                rect,
                CornerRadius::same(8),
                dc.tab_active.gamma_multiply(0.20),
            );
            let x = if rtl {
                rect.right() - 1.5
            } else {
                rect.left() + 1.5
            };
            p.line_segment(
                [
                    pos2(x, rect.center().y - 8.0),
                    pos2(x, rect.center().y + 8.0),
                ],
                Stroke::new(3.0, dc.tab_active),
            );
        } else if hover > 0.0 {
            p.rect_filled(rect, CornerRadius::same(8), dc.inner.gamma_multiply(hover));
        }
        let badge_x = if rtl {
            rect.right() - 20.0
        } else {
            rect.left() + 20.0
        };
        let badge = Rect::from_center_size(pos2(badge_x, rect.center().y), vec2(22.0, 22.0));
        icon_badge(p, badge, icon);
        let color = if selected { dc.title } else { dc.text };
        let (at, anchor) = if rtl {
            (
                pos2(rect.right() - 40.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
            )
        } else {
            (
                pos2(rect.left() + 40.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
            )
        };
        p.text(at, anchor, label, crate::fonts::medium(14.0), color);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.add_space(2.0);
    resp
}

/// The sidebar's search box: a quiet field with a magnifier, lit while
/// typed in.
pub fn search_field(
    ui: &mut Ui,
    dc: &DialogColors,
    id: egui::Id,
    text: &mut String,
    hint: &str,
) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let lit = ui
        .ctx()
        .animate_bool_with_time(id.with("lit"), focused, 0.18);
    let border = dc.card_border.lerp_to_gamma(dc.tab_active, lit * 0.8);
    egui::Frame::new()
        .fill(dc.inset)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            row(ui, |ui| {
                let (glass, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
                let p = ui.painter();
                let c = glass.center() + vec2(-1.0, -1.0);
                p.circle_stroke(c, 4.5, Stroke::new(1.5, dc.muted));
                p.line_segment(
                    [c + vec2(3.3, 3.3), c + vec2(6.5, 6.5)],
                    Stroke::new(1.5, dc.muted),
                );
                ui.add_space(6.0);
                ui.add(
                    egui::TextEdit::singleline(text)
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .hint_text(crate::i18n::tr(hint))
                        .text_color(dc.text)
                        .desired_width(f32::INFINITY),
                )
            })
        })
        .inner
}

/// A search result in the sidebar: the option's name, and under it the
/// page it is on.
pub fn result_item(ui: &mut Ui, dc: &DialogColors, title: &str, page: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let over = motion::hover(ui.ctx(), resp.id, resp.hovered());
        let p = ui.painter();
        if over > 0.0 {
            p.rect_filled(rect, CornerRadius::same(8), dc.inner.gamma_multiply(over));
        }
        let (x, anchor) = if rtl() {
            (rect.right() - 12.0, egui::Align2::RIGHT_CENTER)
        } else {
            (rect.left() + 12.0, egui::Align2::LEFT_CENTER)
        };
        // A long name ends in "…" instead of running out of the sidebar.
        let mut job = egui::text::LayoutJob::simple_singleline(
            crate::i18n::tr(title).to_owned(),
            crate::fonts::medium(13.5),
            dc.title,
        );
        job.wrap = egui::text::TextWrapping {
            max_width: rect.width() - 24.0,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let name = p.layout_job(job);
        let left = if rtl() { x - name.size().x } else { x };
        p.galley(
            pos2(left, rect.center().y - 8.0 - name.size().y / 2.0),
            name,
            dc.title,
        );
        p.text(
            pos2(x, rect.center().y + 10.0),
            anchor,
            crate::i18n::tr(page),
            FontId::proportional(11.0),
            dc.muted,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.add_space(2.0);
    resp
}

/// Good / attention / bad, for [`status`].
pub const C_GOOD: Color32 = Color32::from_rgb(48, 209, 88);
pub const C_ATTENTION: Color32 = Color32::from_rgb(255, 179, 71);
pub const C_BAD: Color32 = Color32::from_rgb(255, 99, 88);

/// The colour of a problem's severity — the same three as [`status`].
pub fn severity_color(severity: Severity, dc: &DialogColors) -> Color32 {
    match severity {
        Severity::Info => dc.tab_active,
        Severity::Attention => C_ATTENTION,
        Severity::Error => C_BAD,
    }
}

/// A problem, shown the same way in every window (#370): a card tinted by
/// its severity with the title, what happened and what to do, the technical
/// detail (selectable, for a bug report) and a button per action. Returns
/// the action clicked; [`super::run_problem_action`] carries it out.
pub fn notice(ui: &mut Ui, dc: &DialogColors, problem: &Problem) -> Option<ProblemAction> {
    let color = severity_color(problem.severity, dc);
    let mut clicked = None;
    egui::Frame::new()
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.8)))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.0, color);
                ui.label(
                    RichText::new(&problem.title)
                        .size(13.0)
                        .strong()
                        .color(color),
                );
            });
            ui.add_space(4.0);
            ui.label(RichText::new(&problem.message).size(12.0).color(dc.text));
            if let Some(detail) = &problem.detail {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(detail).size(11.0).color(dc.muted))
                        .selectable(true),
                );
            }
            let actions: Vec<_> = problem
                .actions
                .iter()
                .filter(|a| a.kind != ProblemActionKind::Unknown)
                .collect();
            if !actions.is_empty() {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for action in actions {
                        if theme::dialog_btn_secondary(ui, &action.label, dc).clicked() {
                            clicked = Some(action.clone());
                        }
                    }
                });
            }
        });
    ui.add_space(10.0);
    clicked
}

/// A problem inside a row (a lighting device that needs attention): a dot and
/// the text in the severity's colour, wrapping — the compact form of
/// [`notice`] for where a card would be too much.
pub fn row_problem(ui: &mut Ui, dc: &DialogColors, severity: Severity, text: &str) {
    let color = severity_color(severity, dc);
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
        ui.add(egui::Label::new(RichText::new(text).size(11.0).color(color)).wrap());
    });
}

/// A [`row_problem`] with a dismiss button on the same line, at the right;
/// the text wraps in the width left of it. True when dismissed.
pub fn row_problem_dismiss(ui: &mut Ui, dc: &DialogColors, severity: Severity, text: &str) -> bool {
    let mut dismissed = false;
    // A row as tall as the button (it grows if the text wraps further), so
    // the button and the text centre on the same line.
    let size = vec2(ui.available_width(), 30.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        dismissed = icon_button(ui, dc, Icon::Close, "Dismiss").clicked();
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            row_problem(ui, dc, severity, text);
        });
    });
    dismissed
}

/// A state as a coloured dot and text ("● Running"). For a row's control.
pub fn status(ui: &mut Ui, color: Color32, text: &str) {
    // Right-to-left row: the text first, so the dot ends up before it.
    ui.label(RichText::new(text).size(12.0).color(color));
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 12.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

/// A two-line item in a sidebar list (a recording session): title, a muted
/// subtitle and an optional coloured dot before the subtitle. Filled while
/// selected.
pub fn list_item(
    ui: &mut Ui,
    dc: &DialogColors,
    title: &str,
    subtitle: &str,
    selected: bool,
    dot: Option<Color32>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, CornerRadius::same(7), dc.tab_active);
        } else if resp.hovered() {
            p.rect_filled(rect, CornerRadius::same(7), dc.inner);
        }
        let (title_c, sub_c) = if selected {
            (dc.tab_active_text, dc.tab_active_text.gamma_multiply(0.75))
        } else {
            (dc.title, dc.muted)
        };
        let clip = rect.shrink2(vec2(10.0, 0.0));
        let p = p.with_clip_rect(clip);
        p.text(
            pos2(clip.left(), rect.top() + 14.0),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::proportional(13.0),
            title_c,
        );
        let mut x = clip.left();
        if let Some(c) = dot {
            p.circle_filled(pos2(x + 4.0, rect.top() + 32.0), 3.5, c);
            x += 12.0;
        }
        p.text(
            pos2(x, rect.top() + 32.0),
            egui::Align2::LEFT_CENTER,
            subtitle,
            FontId::proportional(11.0),
            sub_c,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.add_space(2.0);
    resp
}

/// What [`needs_vanta_badge`] says, and why, on hover.
pub const NEEDS_VANTA: &str = "Needs VANTA running";
const NEEDS_VANTA_WHY: &str = "VANTA draws this while it runs. Close or remove VANTA and Windows shows its own look again; your choice is kept for the next start.";

/// The small pill on every option that only shows while VANTA runs (what
/// its engine draws inside Windows), next to the option's title.
pub fn needs_vanta_badge(ui: &mut Ui, dc: &DialogColors) -> Response {
    let label = crate::i18n::tr(NEEDS_VANTA);
    let font = FontId::proportional(11.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, dc.muted);
    let (dot, gap, pad) = (6.0, 6.0, 8.0);
    let w = galley.size().x + dot + gap + pad * 2.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(10), dc.inner);
        p.rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.0_f32, dc.card_border),
            StrokeKind::Inside,
        );
        // The dot leads on the reading side, the words follow it.
        let (dot_x, text_x) = if rtl() {
            (rect.right() - pad - dot / 2.0, rect.left() + pad)
        } else {
            (rect.left() + pad + dot / 2.0, rect.left() + pad + dot + gap)
        };
        p.circle_filled(egui::pos2(dot_x, rect.center().y), dot / 2.0, dc.toggle_on);
        p.galley(
            egui::pos2(text_x, rect.center().y - galley.size().y / 2.0),
            galley,
            dc.muted,
        );
    }
    resp.on_hover_text(crate::i18n::tr(NEEDS_VANTA_WHY))
}

/// A pill-shaped choice (a profile). Filled while selected.
pub fn chip(ui: &mut Ui, dc: &DialogColors, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(13.0);
    let w = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), dc.text)
        .size()
        .x
        + 30.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w.max(64.0), 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let (fill, text) = if selected {
            (dc.tab_active, dc.tab_active_text)
        } else if resp.hovered() {
            (dc.inner, dc.title)
        } else {
            (dc.card, dc.title)
        };
        p.rect_filled(rect, CornerRadius::same(15), fill);
        if !selected {
            p.rect_stroke(
                rect,
                CornerRadius::same(15),
                Stroke::new(1.0_f32, dc.card_border),
                StrokeKind::Inside,
            );
        }
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            text,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A round icon-only button (more, add).
pub fn icon_button(ui: &mut Ui, dc: &DialogColors, icon: Icon, tooltip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(
            rect,
            CornerRadius::same(15),
            if resp.hovered() { dc.inner } else { dc.card },
        );
        p.rect_stroke(
            rect,
            CornerRadius::same(15),
            Stroke::new(1.0_f32, dc.card_border),
            StrokeKind::Inside,
        );
        paint_glyph(
            p,
            Rect::from_center_size(rect.center(), vec2(16.0, 16.0)),
            icon,
            dc.title,
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tooltip)
}

/// Height of a summary [`tile`].
pub const TILE_H: f32 = 64.0;

/// A clickable summary tile (the Control Center's overview, #440): the
/// icon on the left, title and value beside it on one line each, and an
/// optional colour dot; a value cut short shows in full on hover. Compact,
/// so a whole profile fits on one screen.
pub fn tile(
    ui: &mut Ui,
    dc: &DialogColors,
    size: Vec2,
    icon: Icon,
    title: &str,
    value: &str,
    dot: Option<Color32>,
) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if resp.hovered() { dc.inner } else { dc.card };
        p.rect_filled(rect, CornerRadius::same(CARD_RADIUS), fill);
        let border = if resp.hovered() {
            dc.tab_active.gamma_multiply(0.7)
        } else {
            dc.card_border
        };
        p.rect_stroke(
            rect,
            CornerRadius::same(CARD_RADIUS),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        let pad = 12.0;
        let badge = Rect::from_min_size(
            pos2(rect.left() + pad, rect.center().y - 13.0),
            vec2(26.0, 26.0),
        );
        icon_badge(p, badge, icon);
        let chevron_x = rect.right() - pad - 4.0;
        paint_glyph(
            p,
            Rect::from_center_size(pos2(chevron_x, rect.center().y), vec2(12.0, 12.0)),
            Icon::Chevron,
            dc.muted,
        );
        let left = badge.right() + 12.0;
        let right = chevron_x - 12.0;
        p.text(
            pos2(left, rect.center().y - 2.0),
            egui::Align2::LEFT_BOTTOM,
            title,
            FontId::proportional(12.0),
            dc.muted,
        );
        let mut x = left;
        let y = rect.center().y + 1.0;
        if let Some(c) = dot {
            p.circle_filled(pos2(x + 5.0, y + 9.0), 5.0, c);
            x += 16.0;
        }
        let mut job = LayoutJob::single_section(
            value.to_owned(),
            TextFormat::simple(FontId::proportional(14.0), dc.title),
        );
        job.wrap.max_width = right - x;
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('…');
        let galley = p.layout_job(job);
        let elided = galley.elided;
        p.galley(pos2(x, y), galley, dc.title);
        if elided {
            resp = resp.on_hover_text(value);
        }
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

// ── Icons ─────────────────────────────────────────────────────────────────

/// Line icons painted with shapes (the embedded font has no symbols).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Overview,
    Dashboard,
    Overlay,
    Alerts,
    Desktop,
    Power,
    Fans,
    Cpu,
    Gpu,
    Lighting,
    Headset,
    Mouse,
    Keyboard,
    General,
    Display,
    Rules,
    /// A camera with its record light: the capture.
    Capture,
    /// A wrench: the tweaks.
    Tweaks,
    /// A palette: how Windows looks.
    Aesthetics,
    /// Four app tiles: the desktop's app icons.
    Apps,
    More,
    Plus,
    Chevron,
    /// Dismiss / close — painted, since the app's font has no ✕ (#479).
    Close,
}

impl Icon {
    /// The badge colour, one per kind of setting (as in Apple's System Settings).
    pub fn tint(self) -> Color32 {
        match self {
            Icon::Overview => Color32::from_rgb(99, 110, 130),
            Icon::Dashboard => Color32::from_rgb(10, 132, 255),
            Icon::Overlay => Color32::from_rgb(175, 82, 222),
            Icon::Alerts => Color32::from_rgb(255, 69, 58),
            Icon::Desktop => Color32::from_rgb(0, 190, 180),
            Icon::Power => Color32::from_rgb(48, 176, 80),
            Icon::Fans => Color32::from_rgb(50, 173, 200),
            Icon::Cpu => Color32::from_rgb(255, 149, 0),
            Icon::Gpu => Color32::from_rgb(94, 92, 230),
            Icon::Lighting => Color32::from_rgb(255, 55, 95),
            Icon::Headset => Color32::from_rgb(88, 86, 214),
            Icon::Mouse => Color32::from_rgb(52, 120, 246),
            Icon::Keyboard => Color32::from_rgb(90, 200, 250),
            Icon::General => Color32::from_rgb(142, 142, 147),
            Icon::Display => Color32::from_rgb(0, 122, 255),
            Icon::Rules => Color32::from_rgb(255, 159, 10),
            Icon::Capture => Color32::from_rgb(52, 199, 89),
            Icon::Tweaks => Color32::from_rgb(94, 92, 230),
            Icon::Aesthetics => Color32::from_rgb(255, 55, 135),
            Icon::Apps => Color32::from_rgb(10, 132, 255),
            Icon::More | Icon::Plus | Icon::Chevron | Icon::Close => {
                Color32::from_rgb(142, 142, 147)
            }
        }
    }
}

/// The icon in white on its tinted rounded square.
pub fn icon_badge(p: &egui::Painter, rect: Rect, icon: Icon) {
    // VANTA's own look: brushed graphite with a faint hint of the page's
    // colour, a soft sheen on top and a silver glyph — like the app icon.
    let hint = icon.tint();
    let mix = |base: (u8, u8, u8), k: f32| {
        let m = |a: u8, b: u8| (f32::from(a) * (1.0 - k) + f32::from(b) * k).round() as u8;
        Color32::from_rgb(
            m(base.0, hint.r()),
            m(base.1, hint.g()),
            m(base.2, hint.b()),
        )
    };
    let top = mix((70, 76, 88), 0.16);
    let bottom = mix((30, 34, 42), 0.10);
    let r = CornerRadius::same((rect.width() * 0.28) as u8);
    p.rect_filled(rect, r, bottom);
    // The sheen: a lighter top half fading down.
    let mut mesh = egui::Mesh::default();
    let mid = pos2(rect.right(), rect.center().y + rect.height() * 0.1);
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(mid, bottom);
    mesh.colored_vertex(pos2(rect.left(), mid.y), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.with_clip_rect(rect.shrink(rect.width() * 0.08)).add(mesh);
    p.rect_stroke(
        rect,
        r,
        Stroke::new(1.0, Color32::from_white_alpha(34)),
        egui::StrokeKind::Inside,
    );
    paint_glyph(
        p,
        rect.shrink(rect.width() * 0.2),
        icon,
        Color32::from_rgb(222, 226, 233),
    );
}

/// Paints `icon` into the square `rect`.
pub fn paint_glyph(p: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width();
    let c = rect.center();
    let at = |x: f32, y: f32| -> Pos2 { c + vec2(x * s, y * s) };
    let stroke = Stroke::new((s * 0.11).max(1.2), color);
    let fill = |pts: Vec<Pos2>| Shape::convex_polygon(pts, color, Stroke::NONE);
    match icon {
        Icon::Overview => {
            let q = s * 0.36;
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let r = Rect::from_center_size(at(dx * 0.22, dy * 0.22), vec2(q, q));
                p.rect_filled(r, CornerRadius::same(2), color);
            }
        }
        Icon::Dashboard => {
            let r = Rect::from_center_size(c, vec2(s * 0.6, s * 0.9));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            for dy in [-0.22, 0.0, 0.22] {
                let bar = Rect::from_center_size(at(0.0, dy), vec2(s * 0.3, s * 0.1));
                p.rect_filled(bar, CornerRadius::same(1), color);
            }
        }
        Icon::Overlay => {
            let back = Rect::from_center_size(at(-0.12, -0.12), vec2(s * 0.6, s * 0.6));
            p.rect_stroke(back, CornerRadius::same(2), stroke, StrokeKind::Inside);
            let front = Rect::from_center_size(at(0.14, 0.14), vec2(s * 0.6, s * 0.6));
            p.rect_filled(front, CornerRadius::same(2), color);
        }
        Icon::Alerts => {
            p.add(fill(vec![
                at(-0.08, -0.4),
                at(0.08, -0.4),
                at(0.27, -0.2),
                at(0.32, 0.24),
                at(-0.32, 0.24),
                at(-0.27, -0.2),
            ]));
            p.circle_filled(at(0.0, 0.36), s * 0.08, color);
        }
        Icon::Tweaks => {
            // Three sliders: settings to tune.
            for (i, x) in [(-0.3f32, -0.15f32), (0.0, 0.2), (0.3, -0.05)]
                .iter()
                .enumerate()
            {
                let y = -0.3 + i as f32 * 0.3;
                p.line_segment([at(-0.4, y), at(0.4, y)], stroke);
                p.circle_filled(at(x.1 * 1.6, y), s * 0.09, color);
                let _ = x.0;
            }
        }
        Icon::Aesthetics => {
            // A painter's palette with three dabs of colour.
            p.circle_stroke(at(0.0, 0.0), s * 0.36, stroke);
            p.circle_filled(at(0.12, 0.16), s * 0.09, color);
            for (x, y) in [(-0.16f32, -0.12f32), (0.04, -0.2), (-0.18, 0.1)] {
                p.circle_filled(at(x, y), s * 0.06, color);
            }
        }
        Icon::Apps => {
            // Four rounded app tiles.
            for (x, y) in [(-0.2f32, -0.2f32), (0.2, -0.2), (-0.2, 0.2), (0.2, 0.2)] {
                let r = Rect::from_center_size(at(x, y), vec2(s * 0.3, s * 0.3));
                p.rect_filled(r, CornerRadius::same(2), color);
            }
        }
        Icon::Capture => {
            // A video camera: the body and its lens, with the record dot.
            let body = Rect::from_center_size(at(-0.08, 0.04), vec2(s * 0.62, s * 0.5));
            p.rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.add(fill(vec![at(0.24, 0.04), at(0.44, -0.16), at(0.44, 0.24)]));
            p.circle_filled(at(-0.08, 0.04), s * 0.1, color);
        }
        Icon::Desktop => {
            // A framed picture: a hill and the sun.
            let r = Rect::from_center_size(c, vec2(s * 0.84, s * 0.64));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.add(fill(vec![at(-0.3, 0.22), at(-0.06, -0.06), at(0.18, 0.22)]));
            p.add(fill(vec![at(0.04, 0.22), at(0.18, 0.06), at(0.32, 0.22)]));
            p.circle_filled(at(0.18, -0.12), s * 0.07, color);
        }
        Icon::Power => {
            p.add(fill(vec![at(0.1, -0.48), at(-0.26, 0.08), at(0.04, 0.08)]));
            p.add(fill(vec![
                at(-0.04, -0.08),
                at(0.26, -0.08),
                at(-0.1, 0.48),
            ]));
        }
        Icon::Fans => {
            for k in 0..3 {
                let a = std::f32::consts::TAU * k as f32 / 3.0;
                let rot = |x: f32, y: f32| at(x * a.cos() - y * a.sin(), x * a.sin() + y * a.cos());
                p.add(fill(vec![
                    rot(0.0, 0.0),
                    rot(0.16, -0.12),
                    rot(0.1, -0.46),
                    rot(-0.08, -0.42),
                ]));
            }
            p.circle_filled(c, s * 0.1, color);
        }
        Icon::Cpu => {
            let r = Rect::from_center_size(c, vec2(s * 0.56, s * 0.56));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.rect_filled(
                Rect::from_center_size(c, vec2(s * 0.22, s * 0.22)),
                CornerRadius::same(1),
                color,
            );
            let thin = Stroke::new(stroke.width * 0.8, color);
            for o in [-0.14, 0.0, 0.14] {
                p.line_segment([at(o, -0.28), at(o, -0.44)], thin);
                p.line_segment([at(o, 0.28), at(o, 0.44)], thin);
                p.line_segment([at(-0.28, o), at(-0.44, o)], thin);
                p.line_segment([at(0.28, o), at(0.44, o)], thin);
            }
        }
        Icon::Gpu => {
            let r = Rect::from_center_size(at(0.04, -0.04), vec2(s * 0.84, s * 0.56));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.circle_stroke(at(0.14, -0.04), s * 0.15, stroke);
            p.line_segment([at(-0.38, 0.24), at(-0.38, 0.44)], stroke);
        }
        Icon::Mouse => {
            // Rounded body, a centre line and the wheel.
            let body = Rect::from_center_size(c + vec2(0.0, s * 0.04), vec2(s * 0.5, s * 0.78));
            p.rect_stroke(
                body,
                CornerRadius::same((s * 0.25) as u8),
                stroke,
                egui::StrokeKind::Inside,
            );
            p.line_segment([body.center_top(), c + vec2(0.0, -s * 0.06)], stroke);
            p.line_segment(
                [c + vec2(0.0, -s * 0.24), c + vec2(0.0, -s * 0.14)],
                Stroke::new(s * 0.1, color),
            );
        }
        Icon::Keyboard => {
            // A wide body with two rows of keys and a space bar.
            let body = Rect::from_center_size(c, vec2(s * 0.86, s * 0.5));
            p.rect_stroke(
                body,
                CornerRadius::same((s * 0.08) as u8),
                stroke,
                egui::StrokeKind::Inside,
            );
            for row in [-0.1_f32, 0.04] {
                for k in 0..4 {
                    let x = -0.24 + k as f32 * 0.16;
                    p.circle_filled(c + vec2(x * s, row * s), s * 0.035, color);
                }
            }
            p.line_segment(
                [c + vec2(-s * 0.18, s * 0.15), c + vec2(s * 0.18, s * 0.15)],
                stroke,
            );
        }
        Icon::Headset => {
            // Headband over two ear cups.
            let band: Vec<Pos2> = (0..=16)
                .map(|k| {
                    let a = std::f32::consts::PI * (1.0 + k as f32 / 16.0);
                    c + vec2(a.cos(), a.sin()) * s * 0.36 + vec2(0.0, s * 0.06)
                })
                .collect();
            p.add(egui::Shape::line(band, stroke));
            for x in [-0.36, 0.36] {
                let cup = Rect::from_center_size(c + vec2(x * s, s * 0.2), vec2(s * 0.2, s * 0.34));
                p.rect_filled(cup, CornerRadius::same((s * 0.07) as u8), color);
            }
        }
        Icon::Lighting => {
            p.circle_filled(c, s * 0.18, color);
            for k in 0..8 {
                let a = std::f32::consts::TAU * k as f32 / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * s * 0.3, c + d * s * 0.46], stroke);
            }
        }
        Icon::General => {
            p.circle_stroke(c, s * 0.2, Stroke::new(s * 0.13, color));
            let teeth = Stroke::new(s * 0.15, color);
            for k in 0..8 {
                let a = std::f32::consts::TAU * k as f32 / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * s * 0.27, c + d * s * 0.42], teeth);
            }
        }
        Icon::Display => {
            let r = Rect::from_center_size(at(0.0, -0.1), vec2(s * 0.84, s * 0.56));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.line_segment([at(0.0, 0.18), at(0.0, 0.34)], stroke);
            p.line_segment([at(-0.2, 0.36), at(0.2, 0.36)], stroke);
        }
        Icon::Rules => {
            // A program window with a "play" mark: starts with an app.
            let r = Rect::from_center_size(c, vec2(s * 0.84, s * 0.7));
            p.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Inside);
            p.line_segment([at(-0.42, -0.18), at(0.42, -0.18)], stroke);
            p.add(fill(vec![at(-0.1, -0.04), at(0.16, 0.12), at(-0.1, 0.28)]));
        }
        Icon::More => {
            for dx in [-0.3, 0.0, 0.3] {
                p.circle_filled(at(dx, 0.0), s * 0.08, color);
            }
        }
        Icon::Plus => {
            p.line_segment([at(-0.32, 0.0), at(0.32, 0.0)], stroke);
            p.line_segment([at(0.0, -0.32), at(0.0, 0.32)], stroke);
        }
        Icon::Chevron => {
            p.add(Shape::line(
                vec![at(-0.15, -0.3), at(0.15, 0.0), at(-0.15, 0.3)],
                stroke,
            ));
        }
        Icon::Close => {
            p.line_segment([at(-0.25, -0.25), at(0.25, 0.25)], stroke);
            p.line_segment([at(-0.25, 0.25), at(0.25, -0.25)], stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: &[&str] = &["header", "clock", "cpu", "gpu", "ram"];

    #[test]
    fn what_comes_after_the_arrows_lines_up_on_every_row() {
        // The first row has no up arrow and the last no down arrow; what
        // `extra` draws (Full / Compact) must still start at the same x.
        let ctx = egui::Context::default();
        let dc = DialogColors::dark();
        let items: Vec<(&str, String)> = ORDER.iter().map(|k| (*k, k.to_string())).collect();
        let mut shown = list(&["cpu", "gpu", "ram"]);
        let mut at = Vec::new();
        for _ in 0..2 {
            at.clear();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                group(ui, &dc, None, None, |g| {
                    ordered_rows_with(
                        g,
                        &mut shown,
                        &items,
                        |_| false,
                        |ui, key| at.push((key.to_string(), ui.cursor().max.x)),
                    );
                });
            });
            out.textures_delta.clear();
        }
        assert_eq!(at.len(), 3, "{at:?}");
        assert!(at.iter().all(|(_, x)| (x - at[1].1).abs() < 0.5), "{at:?}");
    }

    fn list(keys: &[&str]) -> Vec<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn a_shown_item_goes_back_to_its_natural_place() {
        let mut l = list(&["header", "gpu"]);
        toggle_in_order(&mut l, "cpu", true, ORDER);
        assert_eq!(l, list(&["header", "cpu", "gpu"]));
        toggle_in_order(&mut l, "ram", true, ORDER);
        assert_eq!(l, list(&["header", "cpu", "gpu", "ram"]));
    }

    #[test]
    fn a_user_order_is_kept_and_hiding_removes() {
        // The user had GPU before CPU; showing the clock must not reorder them.
        let mut l = list(&["gpu", "cpu"]);
        toggle_in_order(&mut l, "clock", true, ORDER);
        assert_eq!(l, list(&["clock", "gpu", "cpu"]));
        toggle_in_order(&mut l, "gpu", false, ORDER);
        assert_eq!(l, list(&["clock", "cpu"]));
        toggle_in_order(&mut l, "cpu", true, ORDER);
        assert_eq!(l, list(&["clock", "cpu"]), "already shown: no duplicate");
    }

    #[test]
    fn move_by_swaps_with_the_neighbour_and_stops_at_the_ends() {
        let mut l = list(&["a", "b", "c"]);
        move_by(&mut l, "c", -1);
        assert_eq!(l, list(&["a", "c", "b"]));
        move_by(&mut l, "a", -1);
        assert_eq!(l, list(&["a", "c", "b"]), "first can't move up");
        move_by(&mut l, "b", 1);
        assert_eq!(l, list(&["a", "c", "b"]), "last can't move down");
    }
}
