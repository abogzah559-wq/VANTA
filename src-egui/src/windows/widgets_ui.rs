//! Widgets in Aesthetics: the panel's switch, a switch for each of its
//! pieces, and what the pieces need to be told (a calendar, whose prayer
//! times, which cities, how long a focus round is).

use super::ui_kit;
use crate::i18n::{tr, trf};
use crate::theme::DialogColors;
use crate::widgets::{self, prayer, world, Kind};
use eframe::egui;
use tzt_core::settings::Settings;

/// Whether a piece is offered on this Windows.
fn offered(kind: Kind) -> bool {
    // Windows 10 keeps the tray's icons elsewhere and has no switch for
    // each: the piece is not shown there at all.
    kind != Kind::Tray || crate::tweaks::is_windows_11()
}

fn pick_calendar(ctx: egui::Context) {
    std::thread::spawn(move || {
        let picked = rfd::FileDialog::new()
            .add_filter(tr("Calendar"), &["ics"])
            .pick_file();
        if let Some(path) = picked {
            let mut saved = widgets::current();
            saved.calendar = path.display().to_string();
            widgets::set(&saved);
            ctx.request_repaint();
        }
    });
}

/// The section.
pub fn section(ui: &mut egui::Ui, dc: &DialogColors, draft: &Settings) {
    let before = widgets::current();
    let mut saved = before.clone();
    let key = draft
        .shortcuts
        .get(tzt_core::shortcut::Action::Widgets)
        .map(|c| c.to_string());
    let opens = match &key {
        Some(key) => trf(
            "A panel of small tools at the screen's edge. {} opens it (change the key in Shortcuts).",
            &[key],
        ),
        None => tr("A panel of small tools at the screen's edge. Give it a key in Shortcuts to open it.")
            .to_owned(),
    };
    ui_kit::group(
        ui,
        dc,
        Some("Widgets"),
        Some("Needs VANTA running. Off, the panel takes no key and nothing of it runs."),
        |g| {
            g.row("Widgets panel", Some(&opens), |ui| {
                ui_kit::toggle(ui, dc, &mut saved.on);
            });
        },
    );
    if saved.on {
        ui_kit::group(
            ui,
            dc,
            Some("Pieces"),
            Some("A piece that is off does nothing. The rest work only while the panel is open, but for the two marked as listening: they sleep until Windows tells them something."),
            |g| {
                for kind in Kind::ALL.into_iter().filter(|k| offered(*k)) {
                    let mut on = saved.pieces.contains(&kind);
                    let about = if kind.listens() {
                        format!("{} \u{00b7} {}", tr(kind.about()), tr("Listens while on"))
                    } else {
                        tr(kind.about()).to_owned()
                    };
                    g.row(kind.name(), Some(&about), |ui| {
                        if ui_kit::toggle(ui, dc, &mut on).changed() {
                            saved.put(kind, on);
                        }
                    });
                }
            },
        );
        if saved.pieces.contains(&Kind::Calendar) {
            ui_kit::group(
                ui,
                dc,
                Some("Calendar"),
                Some("A calendar file (.ics), or the private link your calendar service gives for it (https or webcal). The link is asked for the calendar when the panel opens; nothing else is sent."),
                |g| {
                    g.row("Calendar file or link", None, |ui| {
                        if crate::theme::dialog_btn_secondary(ui, tr("Choose a file…"), dc).clicked() {
                            pick_calendar(ui.ctx().clone());
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut saved.calendar)
                                .hint_text(tr("https://… or a file"))
                                .text_color(dc.text)
                                .desired_width(230.0),
                        );
                    });
                },
            );
        }
        if saved.pieces.contains(&Kind::Prayer) {
            let city = crate::weather::current().city;
            let place = match &city {
                Some(c) => trf("For {}, the weather's city.", &[&c.name]),
                None => tr("Choose the weather's city (Weather, above): the times are for it.").to_owned(),
            };
            ui_kit::group(ui, dc, Some("Prayer times"), Some(&place), |g| {
                g.row("Calculation", None, |ui| {
                    ui_kit::dropdown(ui, "prayer-method", tr(saved.prayer.name()), |ui| {
                        for m in prayer::Method::ALL {
                            ui.selectable_value(&mut saved.prayer, m, tr(m.name()));
                        }
                    });
                });
                g.row("Asr", None, |ui| {
                    ui_kit::segmented(
                        ui,
                        dc,
                        &mut saved.hanafi,
                        &[(false, tr("Majority")), (true, tr("Hanafi"))],
                    );
                });
            });
        }
        if saved.pieces.contains(&Kind::World) {
            ui_kit::group(ui, dc, Some("World clocks"), None, |g| {
                let mut remove = None;
                for (i, name) in saved.cities.iter().enumerate() {
                    g.row(name, None, |ui| {
                        if crate::theme::dialog_btn_secondary(ui, tr("Remove"), dc).clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    saved.cities.remove(i);
                }
                if saved.cities.len() < widgets::CITIES_MAX {
                    g.row("Add a city", None, |ui| {
                        let mut add: Option<&str> = None;
                        ui_kit::dropdown(ui, "world-add", tr("Choose…"), |ui| {
                            for c in world::CITIES {
                                if !saved.cities.iter().any(|have| have == c.name)
                                    && ui.selectable_label(false, tr(c.name)).clicked()
                                {
                                    add = Some(c.name);
                                }
                            }
                        });
                        if let Some(name) = add {
                            saved.cities.push(name.to_owned());
                        }
                    });
                }
            });
        }
        if saved.pieces.contains(&Kind::Timer) {
            ui_kit::group(ui, dc, Some("Focus timer"), None, |g| {
                for (i, (name, most)) in [("Focus", 120), ("Break", 30), ("Long break", 60)]
                    .into_iter()
                    .enumerate()
                {
                    g.row(name, None, |ui| {
                        let mut v = saved.focus[i] as i32;
                        let unit = format!(" {}", tr("min"));
                        if ui_kit::slider_range(ui, dc, &mut v, 5..=most, 5, &unit).changed() {
                            saved.focus[i] = v.max(1) as u32;
                        }
                    });
                }
            });
        }
        if saved.pieces.contains(&Kind::ScreenTime) {
            ui_kit::group(ui, dc, Some("Screen time"), None, |g| {
                g.row(
                    "What was counted",
                    Some("A week of days, kept on this PC only"),
                    |ui| {
                        if crate::theme::dialog_btn_secondary(ui, tr("Forget it"), dc).clicked() {
                            widgets::watch::clear();
                        }
                    },
                );
            });
        }
    }
    if saved != before {
        widgets::set(&saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_but_the_trays_is_offered_everywhere() {
        assert!(Kind::ALL
            .into_iter()
            .filter(|k| *k != Kind::Tray)
            .all(offered));
    }
}
