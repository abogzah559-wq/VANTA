//! "Aesthetics > Windows and colours": where Windows' accent colour comes
//! from (Windows itself, the desktop background, or one picked by hand).

use super::ui_kit;
use crate::accent::{self, Mode, Saved};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use eframe::egui::{self, vec2, Color32, Sense};
use std::sync::Mutex;

pub fn group(ui: &mut egui::Ui, dc: &DialogColors) {
    // What is chosen, read again after a "Reset everything".
    static KEPT: Mutex<Option<(u32, Saved)>> = Mutex::new(None);
    let epoch = accent::epoch();
    let mut s = {
        let mut kept = KEPT.lock_safe();
        if kept.as_ref().is_none_or(|(e, _)| *e != epoch) {
            *kept = Some((epoch, accent::current()));
        }
        kept.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
    };
    let before = s.clone();
    ui_kit::group(
        ui,
        dc,
        Some("Accent colour"),
        Some("The colour of switches, links and highlights everywhere in Windows. From the background, it changes by itself when the background does."),
        |g| {
            g.row("Taken from", None, |ui| {
                ui_kit::segmented(
                    ui,
                    dc,
                    &mut s.mode,
                    &[
                        (Mode::Windows, "Windows"),
                        (Mode::Background, "The background"),
                        (Mode::Chosen, "My own"),
                    ],
                );
                // The colour Windows shows now.
                let [r, g, b] = accent::showing();
                let (dot, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 8.0, Color32::from_rgb(r, g, b));
            });
            if s.mode == Mode::Chosen {
                if accent::parse(&s.colour).is_none() {
                    s.colour = accent::COLOURS[0].0.to_owned();
                }
                let names: Vec<String> = accent::COLOURS
                    .iter()
                    .map(|(_, n)| tr(n).to_owned())
                    .collect();
                let options: Vec<(&str, Color32, &str)> = accent::COLOURS
                    .iter()
                    .zip(&names)
                    .filter_map(|((hex, _), name)| {
                        let [r, g, b] = accent::parse(hex)?;
                        Some((*hex, Color32::from_rgb(r, g, b), name.as_str()))
                    })
                    .collect();
                g.row("Colour", None, |ui| {
                    ui_kit::swatches(ui, dc, &mut s.colour, &options);
                });
            }
        },
    );
    if s != before {
        if let Some((_, kept)) = KEPT.lock_safe().as_mut() {
            *kept = s.clone();
        }
        accent::set(&s);
        // The dot follows once Windows has taken the colour.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(600));
    }
}
