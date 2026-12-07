//! VANTA's weather on the taskbar, inside Aesthetics: whether it stands in
//! place of Windows' own, its looks (each shown as it comes out on this PC
//! now), the city, and the same editor the clock has.

use super::clock_ui::{colour_row, kept_picture, option_row, picture_rows};
use super::ui_kit;
use crate::clock_face::{Font, Weight};
use crate::i18n::tr;
use crate::iconify::Failed;
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use crate::weather;
use eframe::egui;
use egui::{pos2, vec2, Color32, Stroke};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The picture of the weather as `w` sets it, kept under `slot`.
pub(super) fn picture_in(
    ctx: &egui::Context,
    slot: &str,
    w: &weather::Saved,
) -> Option<(egui::TextureHandle, bool)> {
    let scale = ctx.pixels_per_point();
    let of = format!(
        "{w:?}|{:?}|{scale}|{}",
        weather::reading(),
        crate::i18n::is_arabic()
    );
    kept_picture(ctx, slot, of, || {
        crate::taskbar_clock::preview_weather(w, scale)
    })
}

/// The look the switch turns on: the last one chosen, kept while it is off.
static LAST_STYLE: Mutex<Option<weather::Style>> = Mutex::new(None);

/// The switch for VANTA's weather. True while it is on (the rest of the
/// block then shows [`options`] instead of the looks for Windows' own).
pub fn switch(ui: &mut egui::Ui, dc: &DialogColors) -> bool {
    let mut saved = weather::current();
    let was = saved.style != weather::Style::Hidden;
    let mut on = was;
    option_row(ui, dc, "VANTA's weather", |ui| {
        ui_kit::toggle(ui, dc, &mut on);
    });
    if on != was {
        let mut last = LAST_STYLE.lock_safe();
        if on {
            saved.style = last.unwrap_or(weather::Style::Full);
        } else {
            *last = Some(saved.style);
            saved.style = weather::Style::Hidden;
        }
        weather::set(&saved);
    }
    on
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

/// A line of small words under the rows.
fn small(ui: &mut egui::Ui, text: &str, colour: Color32) -> egui::Response {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 24.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(18.0);
            ui.add(
                egui::Label::new(egui::RichText::new(tr(text)).size(12.5).color(colour))
                    .sense(egui::Sense::click()),
            )
        },
    )
    .inner
}

/// Every choice for VANTA's weather: its look, for which city, in which
/// degrees, how it is written, and where the readings come from.
pub fn options(ui: &mut egui::Ui, dc: &DialogColors) {
    let before = weather::current();
    let mut w = before.clone();
    let ctx = ui.ctx().clone();
    let shown = w.clone();
    picture_rows(
        ui,
        dc,
        "taskbar-weather",
        &mut w.style,
        &[
            (weather::Style::Full, "Full"),
            (weather::Style::Compact, "Compact"),
            (weather::Style::Text, "Text only"),
        ],
        |style| {
            picture_in(
                &ctx,
                &format!("weather-{style:?}"),
                &weather::Saved {
                    style: *style,
                    ..shown.clone()
                },
            )
        },
    );
    ui.add_space(8.0);
    city_rows(ui, dc, &mut w);
    if w.city.is_some() && weather::reading().is_none() {
        small(
            ui,
            "Waiting for the first reading. It shows on the taskbar as soon as it arrives.",
            dc.muted,
        );
    }
    if crate::taskbar_clock::weather_has_no_room() {
        small(
            ui,
            "No free place on the taskbar: Windows shows no weather there, and the end across from the clock is taken.",
            ui_kit::C_WARN,
        );
    }
    option_row(ui, dc, "Degrees", |ui| {
        ui_kit::segmented(ui, dc, &mut w.fahrenheit, &[(false, "°C"), (true, "°F")]);
    });
    option_row(ui, dc, "Font", |ui| {
        let mut fonts = vec![
            (Font::Geometric, tr("Geometric")),
            (Font::Modern, tr("Windows")),
        ];
        // Thmanyah is offered only where it is installed.
        if crate::clock_draw::has_thmanyah() {
            fonts.push((Font::Thmanyah, tr("Thmanyah")));
        } else if w.font == Font::Thmanyah {
            w.font = Font::Geometric;
        }
        fonts.push((Font::Mono, tr("Fixed-width")));
        fonts.push((Font::Serif, tr("Serif")));
        ui_kit::segmented(ui, dc, &mut w.font, &fonts);
    });
    option_row(ui, dc, "Weight", |ui| {
        ui_kit::segmented(
            ui,
            dc,
            &mut w.weight,
            &[
                (Weight::Auto, tr("Automatic")),
                (Weight::Light, tr("Slim")),
                (Weight::Regular, tr("Regular")),
                (Weight::Bold, tr("Bold")),
                (Weight::Heavy, tr("Heavy")),
            ],
        );
    });
    option_row(ui, dc, "Temperature size", |ui| {
        let mut pct = (w.size * 100.0).round() as i32;
        ui_kit::slider_range(ui, dc, &mut pct, 80..=130, 5, "%");
        w.size = pct as f32 / 100.0;
    });
    let with_words = w.style != weather::Style::Compact;
    if with_words {
        option_row(ui, dc, "Description size", |ui| {
            let mut pct = (w.words_size * 100.0).round() as i32;
            ui_kit::slider_range(ui, dc, &mut pct, 70..=140, 5, "%");
            w.words_size = pct as f32 / 100.0;
        });
    }
    colour_row(ui, dc, "Temperature colour", &mut w.temp_colour);
    if with_words {
        colour_row(ui, dc, "Description colour", &mut w.words_colour);
    }
    option_row(ui, dc, "Background", |ui| {
        ui_kit::toggle(ui, dc, &mut w.plate);
    });
    if w.plate {
        colour_row(ui, dc, "Background colour", &mut w.plate_colour);
    }
    // The credit the data's licence asks for, beside its choices.
    let link = small(
        ui,
        "Weather data by Open-Meteo.com. Places from GeoNames.",
        dc.muted,
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text("open-meteo.com");
    if link.clicked() {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab("https://open-meteo.com/"));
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
