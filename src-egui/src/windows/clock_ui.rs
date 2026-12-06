//! The choices for VANTA's taskbar clock, inside Aesthetics: its faces, each
//! shown as it comes out on this PC right now, and what the time and the
//! date say. Every change is on the taskbar at once.

use super::ui_kit;
use crate::clock_face::{BarSide, Calendar, Clock, DateForm, Font, Style, Weight};
use crate::i18n::tr;
use crate::iconify::Failed;
use crate::lock_ext::LockSafe;
use crate::taskbar_clock::{self, Saved, Stick};
use crate::theme::DialogColors;
use crate::weather;
use eframe::egui;
use egui::{pos2, vec2, Color32, Rect, Stroke};
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
    kept_picture(ctx, &format!("clock-{:?}", clock.style), of, || {
        taskbar_clock::preview(clock, scale)
    })
}

/// The picture of `clock` as it is set, kept under `slot` (one per place
/// it is shown).
pub(super) fn clock_picture_in(
    ctx: &egui::Context,
    slot: &str,
    clock: &Clock,
) -> Option<(egui::TextureHandle, bool)> {
    let scale = ctx.pixels_per_point();
    let now = taskbar_clock::now();
    let of = format!(
        "{clock:?}|{scale}|{}:{}|{}|{}",
        now.hour,
        now.minute,
        now.day,
        crate::i18n::is_arabic()
    );
    // Seconds would have every card drawn again each second: left out.
    let still = Clock {
        seconds: false,
        ..clock.clone()
    };
    kept_picture(ctx, slot, of, || taskbar_clock::preview(&still, scale))
}

/// [`clock_picture_in`] for a drawn taskbar whose clock is at its right end.
pub(super) fn clock_picture_at_right(
    ctx: &egui::Context,
    slot: &str,
    clock: &Clock,
) -> Option<(egui::TextureHandle, bool)> {
    let scale = ctx.pixels_per_point();
    let now = taskbar_clock::now();
    let of = format!(
        "{clock:?}|{scale}|{}:{}|{}|{}",
        now.hour,
        now.minute,
        now.day,
        crate::i18n::is_arabic()
    );
    let still = Clock {
        seconds: false,
        ..clock.clone()
    };
    kept_picture(ctx, slot, of, || {
        taskbar_clock::preview_at_right(&still, scale)
    })
}

/// The picture of the weather in `style` beside `clock`.
fn weather_picture(
    ctx: &egui::Context,
    clock: &Clock,
    style: weather::Style,
) -> Option<(egui::TextureHandle, bool)> {
    let scale = ctx.pixels_per_point();
    let of = format!(
        "{:?}|{:?}|{}|{:?}|{scale}|{}",
        clock.font,
        weather::reading(),
        clock.size,
        weather::current().fahrenheit,
        crate::i18n::is_arabic()
    );
    kept_picture(ctx, &format!("weather-{style:?}"), of, || {
        taskbar_clock::preview_weather(clock, style, scale)
    })
}

/// The picture kept under `slot`, made again only when `of` (all it
/// depends on) is no longer what it was made for.
fn kept_picture(
    ctx: &egui::Context,
    slot: &str,
    of: String,
    make: impl FnOnce() -> Option<(image::RgbaImage, bool)>,
) -> Option<(egui::TextureHandle, bool)> {
    static KEPT: Mutex<Vec<(String, Kept)>> = Mutex::new(Vec::new());
    let mut kept = KEPT.lock_safe();
    if let Some((_, k)) = kept.iter().find(|(s, k)| s == slot && k.of == of) {
        return Some((k.texture.clone(), k.light));
    }
    let (img, light) = make()?;
    let size = [img.width() as usize, img.height() as usize];
    let texture = ctx.load_texture(
        format!("taskbar-{slot}"),
        egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    kept.retain(|(s, _)| s != slot);
    kept.push((
        slot.to_owned(),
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
    let ctx = ui.ctx().clone();
    let faces: Vec<(Style, &str)> = Style::ALL.iter().map(|s| (*s, s.name())).collect();
    let shown = c.clone();
    let over = picture_rows(
        ui,
        dc,
        "taskbar-clock-faces",
        &mut c.style,
        &faces,
        |style| {
            picture(
                &ctx,
                &Clock {
                    style: *style,
                    ..shown.clone()
                },
            )
        },
    );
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
        fonts.push((Font::Mono, tr("Fixed-width")));
        fonts.push((Font::Serif, tr("Serif")));
        ui_kit::segmented(ui, dc, &mut c.font, &fonts);
    });
    option_row(ui, dc, "Weight", |ui| {
        ui_kit::segmented(
            ui,
            dc,
            &mut c.weight,
            &[
                (Weight::Auto, tr("Automatic")),
                (Weight::Light, tr("Slim")),
                (Weight::Regular, tr("Regular")),
                (Weight::Bold, tr("Bold")),
                (Weight::Heavy, tr("Heavy")),
            ],
        );
    });
    let shows_date = c.date != DateForm::Hidden;
    option_row(ui, dc, "Time size", |ui| {
        let mut pct = (c.size * 100.0).round() as i32;
        // The row runs from its far end: slider first, then its number.
        ui_kit::slider_range(ui, dc, &mut pct, 80..=130, 5, "%");
        c.size = pct as f32 / 100.0;
    });
    if shows_date {
        option_row(ui, dc, "Date size", |ui| {
            let mut pct = (c.date_size * 100.0).round() as i32;
            ui_kit::slider_range(ui, dc, &mut pct, 70..=140, 5, "%");
            c.date_size = pct as f32 / 100.0;
        });
    }
    // Two lines one over the other: their order and the room between.
    let stacked = matches!(c.style, Style::Big | Style::Thin);
    if shows_date && c.style != Style::Flip {
        option_row(ui, dc, "Space between time and date", |ui| {
            let mut half = (c.spacing * 2.0).round() as i32;
            ui_kit::slider_range(ui, dc, &mut half, 0..=24, 1, "");
            c.spacing = half as f32 / 2.0;
        });
    }
    if shows_date && stacked {
        option_row(ui, dc, "Date position", |ui| {
            ui_kit::segmented(
                ui,
                dc,
                &mut c.date_first,
                &[(false, tr("Below the time")), (true, tr("Above the time"))],
            );
        });
    }
    colour_row(ui, dc, "Time colour", &mut c.time_colour);
    if shows_date {
        colour_row(ui, dc, "Date colour", &mut c.date_colour);
    }
    if c.style == Style::Big {
        option_row(ui, dc, "Side bar", |ui| {
            ui_kit::segmented(
                ui,
                dc,
                &mut c.bar,
                &[
                    (BarSide::Outer, tr("Screen side")),
                    (BarSide::Inner, tr("Apps side")),
                    (BarSide::Hidden, tr("None")),
                ],
            );
        });
        if c.bar != BarSide::Hidden {
            option_row(ui, dc, "Bar thickness", |ui| {
                let mut w = c.bar_width.round() as i32;
                ui_kit::slider_range(ui, dc, &mut w, 2..=6, 1, "");
                c.bar_width = w as f32;
            });
        }
    }
    if (c.style == Style::Big && c.bar != BarSide::Hidden) || (c.style == Style::Line && shows_date)
    {
        let mut bar = Some(c.bar_colour);
        colours(ui, dc, "Accent colour", &mut bar, false);
        if let Some(bar) = bar {
            c.bar_colour = bar;
        }
    }
    if c.style != Style::Flip {
        option_row(ui, dc, "Background", |ui| {
            ui_kit::toggle(ui, dc, &mut c.plate);
        });
        if c.plate {
            colour_row(ui, dc, "Background colour", &mut c.plate_colour);
        }
    }
    // Where it stands: against the screen's edge at either end (when that
    // end is free), or exactly where Windows' own clock is.
    let mut stick = before.stick;
    let own = if taskbar_clock::at_left() {
        Stick::Left
    } else {
        Stick::Right
    };
    option_row(ui, dc, "Position on the taskbar", |ui| {
        // "Against the edge" shows as the end the clock is at.
        let mut shown = if stick == Stick::Edge { own } else { stick };
        let was = shown;
        ui_kit::segmented(
            ui,
            dc,
            &mut shown,
            &[
                (Stick::Left, tr("Left edge")),
                (Stick::Right, tr("Right edge")),
                (Stick::InPlace, tr("Where Windows puts it")),
            ],
        );
        if shown != was {
            stick = shown;
        }
    });
    if matches!(stick, Stick::Left | Stick::Right) && taskbar_clock::end_taken() {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 24.0),
            ui_kit::row_layout(),
            |ui| {
                ui.add_space(18.0);
                ui.label(
                    egui::RichText::new(tr(
                        "That end of the taskbar is taken, so the clock keeps its own end.",
                    ))
                    .size(12.5)
                    .color(ui_kit::C_WARN),
                );
            },
        );
    }
    weather_options(ui, dc, &c);
    if c != before.clock || stick != before.stick {
        taskbar_clock::set(&Saved {
            clock: c,
            stick,
            ..before
        });
    } else {
        // Resting on a face tries it on the real taskbar.
        let tried = over.map(|style| Clock { style, ..c.clone() });
        let id = egui::Id::unique("live-taskbar-clock");
        if let Some(change) = super::live_preview::settle(ui.ctx(), id, tried) {
            taskbar_clock::preview_show(change.as_ref());
        }
        taskbar_clock::preview_alive();
    }
    // The pictures follow the minute.
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
}

/// The faces one under the other, each with its name and its picture on a
/// piece of taskbar.
fn picture_rows<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    key: &str,
    value: &mut T,
    options: &[(T, &str)],
    picture: impl Fn(&T) -> Option<(egui::TextureHandle, bool)>,
) -> Option<T> {
    // The option the pointer rests on, when it isn't the chosen one.
    let mut over = None;
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = options.len();
        for (i, (style, name)) in options.iter().copied().enumerate() {
            let w = ui.available_width();
            let tile = vec2((w * 0.5).clamp(150.0, 240.0), 56.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, tile.y + 20.0), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = *value == style;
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
                tr(name),
                crate::fonts::medium(14.0),
                if chosen { dc.title } else { dc.muted },
            );
            let x = if rtl {
                rect.left() + 16.0
            } else {
                rect.right() - 16.0 - tile.x
            };
            let r = Rect::from_min_size(pos2(x, rect.center().y - tile.y / 2.0), tile);
            let picture = picture(&style);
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
            if resp.hovered() && !chosen {
                over = Some(style);
            }
            if resp.clicked() {
                *value = style;
            }
        }
    });
    over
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
pub(super) fn colours(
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

/// What the search for a city is doing.
#[derive(Default)]
struct CitySearch {
    open: bool,
    query: String,
    /// When the last key was pressed: the search waits for a pause.
    typed: Option<Instant>,
    /// What the answer below is for.
    asked: String,
    waiting: bool,
    found: Option<Result<Vec<weather::City>, Failed>>,
}

static CITY: Mutex<Option<CitySearch>> = Mutex::new(None);

/// The weather beside the clock: how it shows, for which city, in which
/// degrees, and where the readings come from.
fn weather_options(ui: &mut egui::Ui, dc: &DialogColors, clock: &Clock) {
    let before = weather::current();
    let mut w = before.clone();
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 24.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(18.0);
            ui.label(
                egui::RichText::new(tr("Weather beside the clock"))
                    .font(crate::fonts::medium(13.5))
                    .color(dc.muted),
            );
        },
    );
    let ctx = ui.ctx().clone();
    picture_rows(
        ui,
        dc,
        "taskbar-weather",
        &mut w.style,
        &[
            (weather::Style::Hidden, "Hidden"),
            (weather::Style::Full, "Full"),
            (weather::Style::Compact, "Compact"),
            (weather::Style::Text, "Text only"),
        ],
        |style| weather_picture(&ctx, clock, *style),
    );
    if w.style != weather::Style::Hidden {
        ui.add_space(8.0);
        city_rows(ui, dc, &mut w);
        option_row(ui, dc, "Degrees", |ui| {
            ui_kit::segmented(ui, dc, &mut w.fahrenheit, &[(false, "°C"), (true, "°F")]);
        });
        // The credit the data's licence asks for, beside its choices.
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 24.0),
            ui_kit::row_layout(),
            |ui| {
                ui.add_space(18.0);
                let text = egui::RichText::new(tr(
                    "Weather data by Open-Meteo.com. Places from GeoNames.",
                ))
                .size(12.0)
                .color(dc.muted);
                let link = ui
                    .add(egui::Label::new(text).sense(egui::Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("open-meteo.com");
                if link.clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://open-meteo.com/"));
                }
            },
        );
    }
    if w != before {
        weather::set(&w);
    }
}

/// The chosen city, and the search that changes it.
fn city_rows(ui: &mut egui::Ui, dc: &DialogColors, w: &mut weather::Saved) {
    let mut guard = CITY.lock_safe();
    let search = guard.get_or_insert_with(CitySearch::default);
    // A development build can be started with a search already typed, to
    // look at its answer.
    if cfg!(debug_assertions) && search.query.is_empty() && search.asked.is_empty() {
        if let Ok(q) = std::env::var("TZT_RIG_CITY_QUERY") {
            search.query = q;
            search.open = true;
        }
    }
    // With no city yet, the search is what there is to do.
    if w.city.is_none() {
        search.open = true;
    }
    let name = w.city.as_ref().map(|c| c.name.clone());
    option_row(ui, dc, "City", |ui| {
        if let Some(name) = &name {
            let label = if search.open { "Cancel" } else { "Change" };
            if crate::theme::dialog_btn_secondary(ui, tr(label), dc).clicked() {
                search.open = !search.open;
            }
            ui.add_space(8.0);
            ui.label(egui::RichText::new(name).size(13.5).color(dc.text));
        }
    });
    if !search.open {
        return;
    }
    let width = ui.available_width() - 36.0;
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 36.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(18.0);
            let field = egui::Frame::new()
                .fill(dc.inset)
                .stroke(Stroke::new(1.0, dc.card_border))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(width - 26.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut search.query)
                            .frame(egui::Frame::NONE)
                            .hint_text(tr("Search for your city"))
                            .text_color(dc.text)
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner;
            if field.changed() {
                search.typed = Some(Instant::now());
            }
        },
    );
    // Asked once the typing pauses, off this thread.
    let query = search.query.trim().to_owned();
    if query.chars().count() >= 2
        && query != search.asked
        && !search.waiting
        && search
            .typed
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(450))
    {
        search.waiting = true;
        search.asked.clone_from(&query);
        let ctx = ui.ctx().clone();
        let arabic = crate::i18n::is_arabic();
        let asked = query.clone();
        std::thread::spawn(move || {
            let found = weather::search(&asked, arabic);
            if let Some(s) = CITY.lock_safe().as_mut() {
                s.waiting = false;
                s.found = Some(found);
            }
            ctx.request_repaint();
        });
    } else if query != search.asked {
        ui.ctx().request_repaint_after(Duration::from_millis(120));
    }
    ui.add_space(4.0);
    let note = |ui: &mut egui::Ui, text: &str| {
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), 28.0),
            ui_kit::row_layout(),
            |ui| {
                ui.add_space(22.0);
                ui.label(egui::RichText::new(tr(text)).size(12.5).color(dc.muted));
            },
        );
    };
    if search.waiting {
        note(ui, "Searching…");
        return;
    }
    if query.chars().count() < 2 {
        return;
    }
    match &search.found {
        None => {}
        Some(Err(_)) => note(ui, "Couldn't search. Check the internet connection."),
        Some(Ok(places)) if places.is_empty() => note(ui, "No city by that name."),
        Some(Ok(places)) => {
            let mut picked = None;
            for (i, place) in places.iter().enumerate() {
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), egui::Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let hover = ui
                    .ctx()
                    .animate_bool_with_time(resp.id.with(i), resp.hovered(), 0.15);
                let p = ui.painter();
                if hover > 0.0 {
                    p.rect_filled(
                        rect.shrink2(vec2(12.0, 2.0)),
                        8.0,
                        Color32::from_white_alpha((12.0 * hover) as u8),
                    );
                }
                let rtl = ui_kit::rtl();
                let (x, align) = if rtl {
                    (rect.right() - 24.0, egui::Align2::RIGHT_CENTER)
                } else {
                    (rect.left() + 24.0, egui::Align2::LEFT_CENTER)
                };
                let name = p.text(
                    pos2(x, rect.center().y),
                    align,
                    &place.name,
                    crate::fonts::medium(13.5),
                    dc.title,
                );
                let x2 = if rtl {
                    name.left() - 10.0
                } else {
                    name.right() + 10.0
                };
                p.text(
                    pos2(x2, rect.center().y),
                    align,
                    &place.region,
                    egui::FontId::proportional(12.5),
                    dc.muted,
                );
                if resp.clicked() {
                    picked = Some(place.clone());
                }
            }
            if let Some(place) = picked {
                w.city = Some(place);
                *search = CitySearch::default();
            }
        }
    }
}
