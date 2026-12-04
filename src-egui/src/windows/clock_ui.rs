//! The choices for VANTA's taskbar clock, inside Aesthetics: its faces, each
//! shown as it comes out on this PC right now, and what the time and the
//! date say. Every change is on the taskbar at once.

use super::ui_kit;
use crate::clock_face::{Calendar, Clock, DateForm, Font, Style};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::taskbar_clock::{self, Saved};
use crate::theme::DialogColors;
use eframe::egui;
use egui::{pos2, vec2, Color32, Rect, Stroke};
use std::sync::Mutex;

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);

/// The colours offered for the clock's pieces.
const COLOURS: [([u8; 3], &str); 7] = [
    ([255, 255, 255], "White"),
    ([96, 205, 255], "Blue"),
    ([124, 108, 255], "Violet"),
    ([108, 229, 168], "Green"),
    ([255, 178, 89], "Orange"),
    ([255, 122, 168], "Pink"),
    ([255, 217, 102], "Gold"),
];

/// A face's picture, kept until what it shows changes.
struct Kept {
    of: String,
    texture: egui::TextureHandle,
    light: bool,
}

/// The picture of `clock`, drawn again only when it would look different.
fn picture(ctx: &egui::Context, clock: &Clock) -> Option<(egui::TextureHandle, bool)> {
    static KEPT: Mutex<Vec<(Style, Kept)>> = Mutex::new(Vec::new());
    let scale = ctx.pixels_per_point();
    let now = taskbar_clock::now();
    let of = format!(
        "{clock:?}|{scale}|{}:{}:{}|{}|{}",
        now.hour,
        now.minute,
        if clock.seconds { now.second } else { 0 },
        now.day,
        crate::i18n::is_arabic()
    );
    let mut kept = KEPT.lock_safe();
    if let Some((_, k)) = kept.iter().find(|(s, k)| *s == clock.style && k.of == of) {
        return Some((k.texture.clone(), k.light));
    }
    let (img, light) = taskbar_clock::preview(clock, scale)?;
    let size = [img.width() as usize, img.height() as usize];
    let texture = ctx.load_texture(
        format!("taskbar-clock-{:?}", clock.style),
        egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    kept.retain(|(s, _)| *s != clock.style);
    kept.push((
        clock.style,
        Kept {
            of,
            texture: texture.clone(),
            light,
        },
    ));
    Some((texture, light))
}

/// The switch for VANTA's clock. True while it is on (the rest of the block
/// then shows [`options`] instead of the looks for Windows' own clock).
pub fn switch(ui: &mut egui::Ui, dc: &DialogColors) -> bool {
    let mut saved = taskbar_clock::current();
    let mut on = saved.on;
    option_row(ui, dc, "VANTA's clock", |ui| {
        ui_kit::toggle(ui, dc, &mut on);
    });
    if on != saved.on {
        saved.on = on;
        taskbar_clock::set(&saved);
    }
    on
}

/// The faces and every choice for VANTA's clock.
pub fn options(ui: &mut egui::Ui, dc: &DialogColors) {
    let before = taskbar_clock::current();
    let mut c = before.clock.clone();
    faces(ui, dc, &mut c);
    ui.add_space(8.0);
    option_row(ui, dc, "Time", |ui| {
        ui_kit::segmented(
            ui,
            dc,
            &mut c.hour24,
            &[(false, tr("12 hours")), (true, tr("24 hours"))],
        );
    });
    if !c.hour24 {
        option_row(ui, dc, "AM and PM", |ui| {
            ui_kit::toggle(ui, dc, &mut c.ampm);
        });
    }
    option_row(ui, dc, "Seconds", |ui| {
        ui_kit::toggle(ui, dc, &mut c.seconds);
    });
    option_row(ui, dc, "Date", |ui| {
        ui_kit::segmented(
            ui,
            dc,
            &mut c.date,
            &[
                (DateForm::Long, tr("Day and date")),
                (DateForm::Short, tr("Date only")),
                (DateForm::Numbers, tr("Numbers")),
                (DateForm::Hidden, tr("None")),
            ],
        );
    });
    if c.date != DateForm::Hidden {
        option_row(ui, dc, "Calendar", |ui| {
            ui_kit::segmented(
                ui,
                dc,
                &mut c.calendar,
                &[
                    (Calendar::Gregorian, tr("Gregorian")),
                    (Calendar::Hijri, tr("Hijri")),
                ],
            );
        });
    }
    option_row(ui, dc, "Font", |ui| {
        let mut fonts = vec![
            (Font::Geometric, tr("Geometric")),
            (Font::Modern, tr("Windows")),
        ];
        // Thmanyah is offered only where it is installed.
        if crate::clock_draw::has_thmanyah() {
            fonts.push((Font::Thmanyah, tr("Thmanyah")));
        } else if c.font == Font::Thmanyah {
            c.font = Font::Geometric;
        }
        ui_kit::segmented(ui, dc, &mut c.font, &fonts);
    });
    option_row(ui, dc, "Size", |ui| {
        let mut pct = (c.size * 100.0).round() as i32;
        // The row runs from its far end: slider first, then its number.
        ui_kit::slider_range(ui, dc, &mut pct, 80..=130, 5, "%");
        c.size = pct as f32 / 100.0;
    });
    colour_row(ui, dc, "Time colour", &mut c.time_colour);
    if c.date != DateForm::Hidden {
        colour_row(ui, dc, "Date colour", &mut c.date_colour);
    }
    if matches!(c.style, Style::Big | Style::Line) {
        let mut bar = Some(c.bar_colour);
        colours(ui, dc, "Accent colour", &mut bar, false);
        if let Some(bar) = bar {
            c.bar_colour = bar;
        }
    }
    if c != before.clock {
        taskbar_clock::set(&Saved { clock: c, ..before });
    }
    // The pictures follow the minute.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
}

/// The faces one under the other, each with its name and its picture on a
/// piece of taskbar.
fn faces(ui: &mut egui::Ui, dc: &DialogColors, c: &mut Clock) {
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    ui.push_id("taskbar-clock-faces", |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = Style::ALL.len();
        for (i, style) in Style::ALL.into_iter().enumerate() {
            let w = ui.available_width();
            let tile = vec2((w * 0.5).clamp(150.0, 240.0), 56.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, tile.y + 20.0), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = c.style == style;
            let hover = ctx.animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            let p = ui.painter();
            if hover > 0.0 {
                p.rect_filled(
                    rect.shrink2(vec2(4.0, 2.0)),
                    8.0,
                    Color32::from_white_alpha((10.0 * hover) as u8),
                );
            }
            if i + 1 < n {
                p.line_segment(
                    [
                        pos2(rect.left() + 16.0, rect.bottom() - 0.5),
                        pos2(rect.right() - 16.0, rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, dc.card_border),
                );
            }
            let rtl = ui_kit::rtl();
            let mark_x = if rtl {
                rect.right() - 26.0
            } else {
                rect.left() + 26.0
            };
            let mark = pos2(mark_x, rect.center().y);
            if chosen {
                p.circle_filled(mark, 9.0, ACCENT);
                p.circle_filled(mark, 3.5, Color32::WHITE);
            } else {
                p.circle_stroke(mark, 8.5, Stroke::new(1.5, dc.muted));
            }
            let (tx, align) = if rtl {
                (mark_x - 20.0, egui::Align2::RIGHT_CENTER)
            } else {
                (mark_x + 20.0, egui::Align2::LEFT_CENTER)
            };
            p.text(
                pos2(tx, rect.center().y),
                align,
                tr(style.name()),
                crate::fonts::medium(14.0),
                if chosen { dc.title } else { dc.muted },
            );
            let x = if rtl {
                rect.left() + 16.0
            } else {
                rect.right() - 16.0 - tile.x
            };
            let r = Rect::from_min_size(pos2(x, rect.center().y - tile.y / 2.0), tile);
            let shown = Clock { style, ..c.clone() };
            let picture = picture(&ctx, &shown);
            let light = picture.as_ref().is_some_and(|(_, light)| *light);
            p.rect_filled(
                r,
                8.0,
                if light {
                    Color32::from_rgb(238, 238, 242)
                } else {
                    Color32::from_rgb(24, 24, 28)
                },
            );
            if let Some((t, _)) = picture {
                let size = t.size_vec2() / ppp;
                // Its own size, smaller only when the tile is.
                let k = ((r.width() - 8.0) / size.x)
                    .min(r.height() / size.y)
                    .min(1.0);
                let at = Rect::from_center_size(r.center(), size * k);
                p.with_clip_rect(r).image(
                    t.id(),
                    at,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            p.rect_stroke(
                r.expand(1.0),
                9.0,
                Stroke::new(
                    if chosen { 2.0 } else { 1.0 },
                    if chosen { ACCENT } else { dc.card_border },
                ),
                egui::StrokeKind::Outside,
            );
            if resp.clicked() {
                c.style = style;
            }
        }
    });
}

/// A name on the reading side and its control at the far end.
fn option_row(ui: &mut egui::Ui, dc: &DialogColors, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 44.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(18.0);
            ui.label(
                egui::RichText::new(tr(name))
                    .font(crate::fonts::medium(13.5))
                    .color(dc.title),
            );
            ui.with_layout(ui_kit::end_layout(), |ui| {
                ui.add_space(16.0);
                add(ui);
            });
        },
    );
}

/// A colour for a piece of the clock; none chosen follows the taskbar
/// (white on a dark one, dark on a light one).
fn colour_row(ui: &mut egui::Ui, dc: &DialogColors, name: &str, value: &mut Option<[u8; 3]>) {
    colours(ui, dc, name, value, true);
}

/// A name and round swatches; with `automatic`, a ring first that stands
/// for "follow the taskbar".
fn colours(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    name: &str,
    value: &mut Option<[u8; 3]>,
    automatic: bool,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 44.0), egui::Sense::hover());
    let rtl = ui_kit::rtl();
    let p = ui.painter().clone();
    let (tx, align) = if rtl {
        (rect.right() - 18.0, egui::Align2::RIGHT_CENTER)
    } else {
        (rect.left() + 18.0, egui::Align2::LEFT_CENTER)
    };
    p.text(
        pos2(tx, rect.center().y),
        align,
        tr(name),
        crate::fonts::medium(13.5),
        dc.title,
    );
    let mut all: Vec<(Option<[u8; 3]>, &str)> = Vec::new();
    if automatic {
        all.push((None, "Automatic"));
    }
    all.extend(COLOURS.iter().map(|(c, n)| (Some(*c), *n)));
    let n = all.len();
    for (i, (colour, label)) in all.into_iter().enumerate() {
        let off = (n - 1 - i) as f32 * 30.0 + 26.0;
        let x = if rtl {
            rect.left() + off
        } else {
            rect.right() - off
        };
        let c = pos2(x, rect.center().y);
        let r = Rect::from_center_size(c, vec2(26.0, 26.0));
        let resp = ui
            .interact(r, ui.scope_id().with((name, i)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr(label));
        let chosen = *value == colour;
        match colour {
            None => {
                p.circle_stroke(c, 9.0, Stroke::new(1.5, dc.muted));
                p.line_segment(
                    [c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)],
                    Stroke::new(1.5, dc.muted),
                );
            }
            Some([r, g, b]) => {
                p.circle_filled(c, 9.0, Color32::from_rgb(r, g, b));
            }
        }
        let ring = ui.ctx().animate_bool_with_time(resp.id, chosen, 0.15);
        if ring > 0.0 {
            p.circle_stroke(c, 12.5, Stroke::new(2.0, ACCENT.gamma_multiply(ring)));
        } else if resp.hovered() {
            p.circle_stroke(c, 12.5, Stroke::new(1.0, dc.muted));
        }
        if resp.clicked() {
            *value = colour;
        }
    }
}
