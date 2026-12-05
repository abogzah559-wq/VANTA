//! "Aesthetics > Windows": the corners, border and title bar of every
//! app's window, each choice with a real picture of a window wearing it.
//! Resting the pointer on a choice tries it on the open windows.

use super::aesthetics_page::{live_block, picture_options};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use crate::window_look::{self, Border, Corners, Saved, TitleBar};
use eframe::egui;
use std::sync::Mutex;

pub fn blocks(ui: &mut egui::Ui, dc: &DialogColors) {
    // What is chosen, read again after a "Reset everything".
    static KEPT: Mutex<Option<(u32, Saved)>> = Mutex::new(None);
    let epoch = window_look::epoch();
    let mut look = {
        let mut kept = KEPT.lock_safe();
        if kept.as_ref().is_none_or(|(e, _)| *e != epoch) {
            *kept = Some((epoch, window_look::current()));
        }
        kept.as_ref().map(|(_, l)| l.clone()).unwrap_or_default()
    };
    let before = look.clone();
    // The choice the pointer rests on, as the look would be with it.
    let mut over: Option<Saved> = None;

    live_block(ui, dc, "Window corners", "Of every app's window", |ui| {
        if let Some(corners) = picture_options(
            ui,
            dc,
            "win-corners",
            &mut look.corners,
            &[
                (Corners::Windows, "Windows", "win-corners-windows"),
                (Corners::Small, "Small", "win-corners-small"),
                (Corners::Square, "Square", "win-corners-square"),
            ],
        ) {
            over = Some(Saved {
                corners,
                ..before.clone()
            });
        }
    });
    live_block(
        ui,
        dc,
        "Window border",
        "The thin line round every window",
        |ui| {
            if let Some(border) = picture_options(
                ui,
                dc,
                "win-border",
                &mut look.border,
                &[
                    (Border::Windows, "Windows", "win-border-windows"),
                    (Border::Hidden, "Hidden", "win-border-hidden"),
                    (Border::Accent, "Accent colour", "win-border-accent"),
                    (Border::Colour, "My colour", "win-border-colour"),
                ],
            ) {
                over = Some(Saved {
                    border,
                    ..before.clone()
                });
            }
            if look.border == Border::Colour {
                ui.add_space(4.0);
                let mut colour = Some(look.border_colour);
                super::clock_ui::colours(ui, dc, "Colour", &mut colour, false);
                if let Some(c) = colour {
                    look.border_colour = c;
                }
            }
        },
    );
    live_block(
        ui,
        dc,
        "Title bars",
        "What the top of a classic app's window is made of",
        |ui| {
            if window_look::title_bars_here() {
                if let Some(title_bar) = picture_options(
                    ui,
                    dc,
                    "win-title",
                    &mut look.title_bar,
                    &[
                        (TitleBar::Windows, "Windows", "win-title-windows"),
                        (TitleBar::DeepMica, "Deep Mica", "win-title-micaalt"),
                        (TitleBar::Acrylic, "Acrylic", "win-title-acrylic"),
                    ],
                ) {
                    over = Some(Saved {
                        title_bar,
                        ..before.clone()
                    });
                }
            } else {
                ui.label(
                    egui::RichText::new(tr("Title-bar materials need Windows 11 22H2 or newer."))
                        .size(12.5)
                        .color(dc.muted),
                );
            }
        },
    );

    if look != before {
        window_look::set(&look);
    } else if let Some(change) =
        super::live_preview::settle(ui.ctx(), egui::Id::unique("live-window-look"), over)
    {
        window_look::preview(change.as_ref());
    }
    window_look::preview_alive();
    snapping(ui, dc);
}

/// Windows that stick to edges while they are dragged.
fn snapping(ui: &mut egui::Ui, dc: &DialogColors) {
    use crate::window_snap::{self, Mode};
    static KEPT: Mutex<Option<(u32, window_snap::Saved)>> = Mutex::new(None);
    let epoch = window_snap::epoch();
    let mut snap = {
        let mut kept = KEPT.lock_safe();
        if kept.as_ref().is_none_or(|(e, _)| *e != epoch) {
            *kept = Some((epoch, window_snap::current()));
        }
        kept.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
    };
    let before = snap.clone();
    live_block(
        ui,
        dc,
        "Windows that stick",
        "A window you drag or resize stops exactly at an edge it comes near. Hold Alt to place it freely.",
        |ui| {
            // Resting on a choice shows nothing by itself: it is felt
            // while dragging a window.
            let _ = picture_options(
                ui,
                dc,
                "win-snap",
                &mut snap.mode,
                &[
                    (Mode::Off, "Off", "snap-off"),
                    (Mode::Edges, "The screen's edges", "snap-edges"),
                    (Mode::Windows, "Edges and other windows", "snap-windows"),
                ],
            );
        },
    );
    if snap != before {
        window_snap::set(&snap);
    }
}
