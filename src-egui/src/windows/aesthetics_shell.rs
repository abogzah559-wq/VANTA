//! The parts of Aesthetics that VANTA's engine draws inside Windows 11: the
//! taskbar's theme and its parts, the Start menu and the panels, File
//! Explorer and Settings, the clock and the weather. A choice is on as soon
//! as it is picked, and resting the pointer on one tries it on the real
//! thing.

use super::aesthetics_page::{live_block, picture_options};
use super::ui_kit;
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use crate::shell_mods::{self, Mods};
use crate::taskbar_look::{Back, Button, Mark, TaskbarLook};
use crate::theme::{self, DialogColors};
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Stroke};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);

/// What is chosen, read again after a "Reset everything".
static MODS: Mutex<Option<(u32, Mods)>> = Mutex::new(None);

/// The add-ons while the page edits them this frame.
pub struct Edit {
    pub m: Mods,
    before: Mods,
    /// The option the pointer rests on, as the add-ons would be with it.
    pub over: Option<Mods>,
    /// False while one of the engine's guards holds it back.
    pub enabled: bool,
    broken: shell_mods::Broken,
    epoch: u32,
    /// Which of a section's two things the pointer is on (0 the first, 1
    /// the second), for the preview to show that one.
    pub focus: Option<u8>,
}

/// Reads what is chosen, for this frame.
pub fn begin() -> Edit {
    let epoch = shell_mods::epoch();
    let m = {
        let mut kept = MODS.lock_safe();
        if kept.as_ref().is_none_or(|(e, _)| *e != epoch) {
            *kept = Some((epoch, shell_mods::load()));
        }
        kept.as_ref().map(|(_, m)| m.clone()).unwrap_or_default()
    };
    Edit {
        before: m.clone(),
        broken: shell_mods::broken(&m),
        enabled: crate::shell_guard::allowed().is_ok(),
        m,
        over: None,
        epoch,
        focus: None,
    }
}

/// What the preview shows: the option under the pointer, or what is chosen.
pub fn shown(e: &Edit) -> &Mods {
    e.over.as_ref().unwrap_or(&e.m)
}

/// The engine's two guards, said at the top of a section when one of them
/// holds it back: a Windows build it wasn't tried on, and the breaker that
/// stops it when Explorer keeps dying with it.
pub fn notes(ui: &mut egui::Ui, dc: &DialogColors) {
    let blocked = crate::shell_guard::allowed().err();
    match blocked {
        Some(crate::shell_guard::Blocked::Tripped) => {
            if guard_note(
                ui,
                dc,
                ui_kit::C_WARN,
                tr("Taskbar add-ons were stopped to protect Windows. Explorer closed twice right after they were loaded. Your choices are kept."),
                Some("Try again"),
            ) {
                shell_mods::retry();
            }
        }
        Some(crate::shell_guard::Blocked::UntestedBuild(build)) => {
            // A try that Explorer did not survive says so; either way the
            // user may try, under the breaker.
            let (text, button) = if crate::shell_guard::own_risk_failed() {
                (
                    "These looks were tried on this version of Windows (build {}) and Explorer closed twice right after they loaded, so they are off again. Your choices are kept.",
                    "Try again",
                )
            } else {
                (
                    "These looks haven't been tried on this version of Windows (build {}) yet, so they are off. You can try them at your own risk: if Explorer closes twice right after they load, VANTA turns them off again by itself.",
                    "Try on this Windows",
                )
            };
            if guard_note(ui, dc, ui_kit::C_WARN, &trf(text, &[&build]), Some(button)) {
                shell_mods::try_at_own_risk();
            }
        }
        _ => {}
    }
    if blocked.is_none()
        && crate::shell_guard::at_own_risk()
        && guard_note(
            ui,
            dc,
            ui_kit::C_WARN,
            &trf(
                "These looks are being tried on a version of Windows they weren't made for (build {}). If the taskbar misbehaves, stop the try.",
                &[&crate::shell_guard::build()],
            ),
            Some("Stop the try"),
        )
    {
        shell_mods::stop_trying();
    }
}

/// An option list of ids and names, its pictures named `<kind>-<id>`.
fn id_options(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    key: &str,
    kind: &str,
    value: &mut String,
    all: &[(&str, &str)],
) -> Option<String> {
    let pictures: Vec<String> = all.iter().map(|(id, _)| format!("{kind}-{id}")).collect();
    let options: Vec<(String, &str, &str)> = all
        .iter()
        .zip(&pictures)
        .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
        .collect();
    picture_options(ui, dc, key, value, &options)
}

/// The taskbar's ready-made themes.
pub fn taskbar_theme(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        live_block(
            ui,
            dc,
            "Taskbar theme",
            "Restyles Windows' own taskbar, live. A theme is a starting point: every part of it can be changed below.",
            |ui| {
                let mut theme = e.m.taskbar_theme.clone();
                let over = id_options(
                    ui,
                    dc,
                    "shell-theme",
                    "theme",
                    &mut theme,
                    shell_mods::TASKBAR_THEMES,
                );
                if theme != e.m.taskbar_theme {
                    e.m.set_theme(&theme);
                }
                if let Some(v) = over {
                    let mut tried = e.m.clone();
                    tried.set_theme(&v);
                    e.over = Some(tried);
                }
                if e.m.taskbar_theme == crate::taskbar_look::CUSTOM {
                    note(
                        ui,
                        dc.muted,
                        "Yours: a theme with parts you changed. Picking a theme above replaces them.",
                    );
                }
                if e.broken.theme {
                    note(ui, ui_kit::C_WARN, NO_EFFECT);
                }
            },
        );
    });
}

/// A whole-number slider for a part held as a small number.
fn part_slider(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    value: &mut u8,
    max: u8,
    step: u8,
    unit: &str,
) {
    let mut v = i32::from(*value);
    if ui_kit::slider_range(ui, dc, &mut v, 0..=i32::from(max), i32::from(step), unit).changed() {
        *value = v.clamp(0, i32::from(max)) as u8;
    }
}

/// A colour that is always one (no "automatic").
fn colour(ui: &mut egui::Ui, dc: &DialogColors, name: &str, value: &mut [u8; 3]) {
    let mut picked = Some(*value);
    super::clock_ui::colours(ui, dc, name, &mut picked, false);
    if let Some(c) = picked {
        *value = c;
    }
}

/// The taskbar's parts, each changed by itself: what the bar is laid on,
/// what lies behind the apps' buttons, the running mark, and the bar's own
/// corners and margins.
pub fn taskbar_parts(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    let mut t: TaskbarLook = e.m.taskbar.clone();
    ui.add_enabled_ui(e.enabled, |ui| {
        ui_kit::group(ui, dc, Some("The bar"), None, |g| {
            g.row("Background", Some("What the taskbar is laid on"), |ui| {
                ui_kit::segmented(
                    ui,
                    dc,
                    &mut t.back,
                    &[
                        (Back::Windows, "Windows"),
                        (Back::Clear, "Clear"),
                        (Back::Glass, "Glass"),
                        (Back::Colour, "Colour"),
                        (Back::Gradient, "Gradient"),
                    ],
                );
            });
            let tinted = matches!(t.back, Back::Glass | Back::Colour | Back::Gradient);
            if tinted {
                g.block(|ui| {
                    let name = if t.back == Back::Glass {
                        "Tint"
                    } else {
                        "Colour"
                    };
                    colour(ui, dc, name, &mut t.back_colour);
                    if t.back == Back::Gradient {
                        colour(ui, dc, "Second colour", &mut t.back_colour2);
                    }
                });
                g.row(
                    "Strength",
                    Some("How much of the colour shows over the desktop"),
                    |ui| part_slider(ui, dc, &mut t.back_strength, 100, 5, " %"),
                );
            }
            if t.back != Back::Windows {
                g.row(
                    "Darken",
                    Some("Keeps words readable over a bright desktop"),
                    |ui| part_slider(ui, dc, &mut t.back_dim, 100, 5, " %"),
                );
                g.row("Line along the edge", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut t.line);
                });
            }
            g.row("Round corners", None, |ui| {
                part_slider(ui, dc, &mut t.bar_corner, 20, 1, " px");
            });
            g.row(
                "Distance from the screen's edges",
                Some("Above zero the bar floats"),
                |ui| part_slider(ui, dc, &mut t.bar_inset, 12, 1, " px"),
            );
        });
        ui_kit::group(ui, dc, Some("App buttons"), None, |g| {
            g.row("Shape", Some("What lies behind each app"), |ui| {
                ui_kit::segmented(
                    ui,
                    dc,
                    &mut t.button,
                    &[
                        (Button::Windows, "Windows"),
                        (Button::None, "None"),
                        (Button::Square, "Square"),
                        (Button::Pill, "Pill"),
                        (Button::Outline, "Outline"),
                    ],
                );
            });
            if matches!(t.button, Button::Square | Button::Outline) {
                g.row("Corners", None, |ui| {
                    part_slider(ui, dc, &mut t.button_corner, 16, 1, " px");
                });
            }
            if matches!(t.button, Button::Square | Button::Pill | Button::Outline) {
                g.row("Line round it", None, |ui| {
                    part_slider(ui, dc, &mut t.button_border, 3, 1, " px");
                });
                g.row("Strength", None, |ui| {
                    part_slider(ui, dc, &mut t.button_opacity, 100, 5, " %");
                });
                g.block(|ui| {
                    super::clock_ui::colours(ui, dc, "Colour", &mut t.button_colour, true);
                });
            }
            g.row("Running mark", Some("The line under an open app"), |ui| {
                ui_kit::segmented(
                    ui,
                    dc,
                    &mut t.mark,
                    &[(Mark::Windows, "Shown"), (Mark::Hidden, "Hidden")],
                );
            });
            if t.mark == Mark::Windows {
                g.block(|ui| {
                    super::clock_ui::colours(ui, dc, "Mark colour", &mut t.mark_colour, true);
                });
            }
        });
    });
    if t != e.m.taskbar {
        e.m.taskbar = t;
        e.m.name_theme();
    }
}

/// The Start button, the icons' size and spacing, and the dock-like growth.
pub fn taskbar_more(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        live_block(ui, dc, "Start button", "", |ui| {
            if let Some(v) = picture_options(
                ui,
                dc,
                "shell-start",
                &mut e.m.hide_start,
                &[
                    (false, "Shown", "start-shown"),
                    (true, "Hidden", "start-hidden"),
                ],
            ) {
                e.over = Some(Mods {
                    hide_start: v,
                    ..e.m.clone()
                });
            }
            if e.broken.start {
                note(ui, ui_kit::C_WARN, NO_EFFECT);
            }
        });
        live_block(
            ui,
            dc,
            "Icon size",
            "The apps' icons on the taskbar",
            |ui| {
                if let Some(v) = id_options(
                    ui,
                    dc,
                    "shell-icons",
                    "icons",
                    &mut e.m.icon_size,
                    shell_mods::ICON_SIZES,
                ) {
                    e.over = Some(Mods {
                        icon_size: v,
                        ..e.m.clone()
                    });
                }
                if e.broken.icons && !e.m.icon_size.is_empty() {
                    note(ui, ui_kit::C_WARN, NO_EFFECT);
                }
            },
        );
        live_block(ui, dc, "Space between icons", "", |ui| {
            if let Some(v) = id_options(
                ui,
                dc,
                "shell-spacing",
                "spacing",
                &mut e.m.spacing,
                shell_mods::SPACINGS,
            ) {
                e.over = Some(Mods {
                    spacing: v,
                    ..e.m.clone()
                });
            }
            if e.broken.icons && !e.m.spacing.is_empty() {
                note(ui, ui_kit::C_WARN, NO_EFFECT);
            }
        });
        live_block(
            ui,
            dc,
            "Icons grow under the pointer",
            "As on a dock: the app under the pointer lifts a little",
            |ui| {
                if let Some(v) = picture_options(
                    ui,
                    dc,
                    "shell-dock",
                    &mut e.m.dock_hover,
                    &[(false, "Off", "dock-0"), (true, "On", "dock-1")],
                ) {
                    e.over = Some(Mods {
                        dock_hover: v,
                        ..e.m.clone()
                    });
                }
                if e.broken.icons && e.m.dock_hover {
                    note(ui, ui_kit::C_WARN, NO_EFFECT);
                }
            },
        );
    });
}

/// Runs `add` and says whether the pointer is over what it drew.
fn watched(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) -> bool {
    let rect = ui.scope(add).response.rect;
    ui.rect_contains_pointer(rect)
}

/// The Start menu and quick settings.
pub fn menus(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        let on_start = watched(ui, |ui| {
            live_block(
                ui,
                dc,
                "Start menu",
                "What the menu is laid on, from see-through to solid black",
                |ui| {
                    if let Some(v) = id_options(
                        ui,
                        dc,
                        "start-theme",
                        "startmenu",
                        &mut e.m.start_theme,
                        shell_mods::START_THEMES,
                    ) {
                        e.over = Some(Mods {
                            start_theme: v,
                            ..e.m.clone()
                        });
                    }
                    if !e.m.start_theme.is_empty()
                        && crate::shell_hosts::stopped(crate::shell_hosts::Host::Start)
                    {
                        note(
                            ui,
                            ui_kit::C_WARN,
                            "The Start menu closed twice with this look on, so it is left as Windows draws it until VANTA starts again.",
                        );
                    }
                },
            );
        });
        let on_panel = watched(ui, |ui| {
            live_block(
                ui,
                dc,
                "Quick settings",
                "The panel that opens from the network and sound icons",
                |ui| {
                    if let Some(v) = id_options(
                        ui,
                        dc,
                        "panel-theme",
                        "panel",
                        &mut e.m.panel_theme,
                        shell_mods::PANEL_THEMES,
                    ) {
                        e.over = Some(Mods {
                            panel_theme: v,
                            ..e.m.clone()
                        });
                    }
                    if !e.m.panel_theme.is_empty()
                        && crate::shell_hosts::stopped(crate::shell_hosts::Host::Panel)
                    {
                        note(
                            ui,
                            ui_kit::C_WARN,
                            "Quick settings closed twice with this look on, so it is left as Windows draws it until VANTA starts again.",
                        );
                    }
                },
            );
        });
        if on_start {
            e.focus = Some(0);
        } else if on_panel {
            e.focus = Some(1);
        }
        if e.m.start_theme == "glass" || e.m.panel_theme == "glass" {
            glass(ui, dc, e);
        }
    });
}

/// What the glass is made of: one glass for every menu and window laid on
/// it, as one pane would be.
fn glass(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    let mut g = e.m.glass;
    ui_kit::group(
        ui,
        dc,
        Some("Glass"),
        Some("Drawn by Windows itself, so it costs nothing while it shows. One glass for the Start menu, quick settings, File Explorer and Settings."),
        |rows| {
            rows.row(
                "Tint strength",
                Some("How much of the glass's own colour shows"),
                |ui| part_slider(ui, dc, &mut g.strength, 100, 5, " %"),
            );
            rows.row(
                "Darken",
                Some("Keeps words readable over a bright desktop"),
                |ui| part_slider(ui, dc, &mut g.dim, 100, 5, " %"),
            );
            rows.block(|ui| tint_row(ui, dc, &mut g.tint));
            rows.row(
                "Bright edge",
                Some("A thin line of light round the glass"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut g.edge);
                },
            );
        },
    );
    e.m.glass = g;
}

/// The glass's tints, as round swatches.
fn tint_row(ui: &mut egui::Ui, dc: &DialogColors, value: &mut [u8; 3]) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 44.0), egui::Sense::hover());
    let rtl = ui_kit::rtl();
    let p = ui.painter().clone();
    let (tx, align) = if rtl {
        (rect.right(), egui::Align2::RIGHT_CENTER)
    } else {
        (rect.left(), egui::Align2::LEFT_CENTER)
    };
    p.text(
        pos2(tx, rect.center().y),
        align,
        tr("Tint"),
        crate::fonts::medium(14.0),
        dc.title,
    );
    let all = crate::glass::TINTS;
    let n = all.len();
    for (i, (tint, label)) in all.iter().enumerate() {
        let off = (n - 1 - i) as f32 * 30.0 + 14.0;
        let x = if rtl {
            rect.left() + off
        } else {
            rect.right() - off
        };
        let c = pos2(x, rect.center().y);
        let r = Rect::from_center_size(c, vec2(26.0, 26.0));
        let resp = ui
            .interact(
                r,
                ui.scope_id().with(("glass-tint", i)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr(label));
        let [red, green, blue] = *tint;
        p.circle_filled(c, 9.0, Color32::from_rgb(red, green, blue));
        p.circle_stroke(c, 9.0, Stroke::new(1.0, dc.card_border));
        let ring = ui
            .ctx()
            .animate_bool_with_time(resp.id, *value == *tint, 0.15);
        if ring > 0.0 {
            p.circle_stroke(c, 12.5, Stroke::new(2.0, ACCENT.gamma_multiply(ring)));
        } else if resp.hovered() {
            p.circle_stroke(c, 12.5, Stroke::new(1.0, dc.muted));
        }
        if resp.clicked() {
            *value = *tint;
        }
    }
}

/// File Explorer and the Settings app.
pub fn files(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        let on_files = watched(ui, |ui| {
            live_block(
                ui,
                dc,
                "File Explorer",
                "The tabs, the address bar and the buttons under it, as one surface",
                |ui| {
                    if let Some(v) = id_options(
                        ui,
                        dc,
                        "files-theme",
                        "files",
                        &mut e.m.files_theme,
                        shell_mods::FILES_THEMES,
                    ) {
                        e.over = Some(Mods {
                            files_theme: v,
                            ..e.m.clone()
                        });
                    }
                },
            );
        });
        let on_settings = watched(ui, |ui| {
            live_block(
                ui,
                dc,
                "Settings app",
                "What the pages of Windows' Settings are laid on",
                |ui| {
                    if let Some(v) = id_options(
                        ui,
                        dc,
                        "settings-theme",
                        "settings",
                        &mut e.m.settings_theme,
                        shell_mods::SETTINGS_THEMES,
                    ) {
                        e.over = Some(Mods {
                            settings_theme: v,
                            ..e.m.clone()
                        });
                    }
                    if !e.m.settings_theme.is_empty()
                        && crate::shell_hosts::stopped(crate::shell_hosts::Host::Settings)
                    {
                        note(
                            ui,
                            ui_kit::C_WARN,
                            "Settings closed twice right after this look went on, so it is left as Windows draws it until VANTA starts again.",
                        );
                    }
                },
            );
        });
        if on_files {
            e.focus = Some(0);
        } else if on_settings {
            e.focus = Some(1);
        }
        if e.m.files_theme == "glass" || e.m.settings_theme == "glass" {
            glass(ui, dc, e);
        }
    });
}

/// The clock and the date.
pub fn clock(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        live_block(
            ui,
            dc,
            "Clock and date",
            "The clock's look and colours on the taskbar",
            |ui| {
                // VANTA's own clock, drawn over Windows' one; off, the
                // looks below restyle Windows' clock instead.
                if super::clock_ui::switch(ui, dc) {
                    super::clock_ui::options(ui, dc);
                    return;
                }
                if let Some(v) = id_options(
                    ui,
                    dc,
                    "clock-style",
                    "clock",
                    &mut e.m.clock_style,
                    shell_mods::CLOCK_STYLES,
                ) {
                    e.over = Some(Mods {
                        clock_style: v,
                        ..e.m.clone()
                    });
                }
                ui.add_space(6.0);
                colour_row(ui, dc, "Time colour", &mut e.m.time_color);
                colour_row(ui, dc, "Date colour", &mut e.m.date_color);
                if e.broken.clock {
                    note(ui, ui_kit::C_WARN, NO_EFFECT);
                }
            },
        );
    });
}

/// The weather on the taskbar.
pub fn weather(ui: &mut egui::Ui, dc: &DialogColors, e: &mut Edit) {
    ui.add_enabled_ui(e.enabled, |ui| {
        live_block(
            ui,
            dc,
            "Weather",
            "The weather beside the apps on the taskbar",
            |ui| {
                // VANTA's own weather, drawn over Windows' one; off, the
                // looks below restyle Windows' weather instead.
                if super::weather_ui::switch(ui, dc) {
                    super::weather_ui::options(ui, dc);
                    return;
                }
                if let Some(v) = id_options(
                    ui,
                    dc,
                    "weather-style",
                    "weather",
                    &mut e.m.weather_style,
                    shell_mods::WEATHER_STYLES,
                ) {
                    e.over = Some(Mods {
                        weather_style: v,
                        ..e.m.clone()
                    });
                }
                if e.broken.weather {
                    note(
                        ui,
                        ui_kit::C_WARN,
                        "This choice changes nothing right now: the weather isn't on the taskbar, or this version of Windows draws it differently.",
                    );
                }
            },
        );
    });
}

/// Saves what changed; with nothing changed, tries the option the pointer
/// rests on on the real taskbar (leaving it puts the chosen one back).
pub fn finish(ui: &egui::Ui, e: Edit) {
    let Edit {
        m,
        before,
        mut over,
        enabled,
        epoch,
        ..
    } = e;
    if m != before {
        shell_mods::set(&m);
        *MODS.lock_safe() = Some((epoch, m));
    } else if enabled {
        // A development build can be started as if the pointer rested on a
        // taskbar theme for its first seconds, to watch it come and go.
        if cfg!(debug_assertions) {
            static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let started = *STARTED.get_or_init(Instant::now);
            if let (true, Ok(theme)) = (
                started.elapsed() < Duration::from_secs(14),
                std::env::var("TZT_RIG_HOVER_THEME"),
            ) {
                let mut tried = m.clone();
                tried.set_theme(&theme);
                over = Some(tried);
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        }
        let id = egui::Id::unique("live-shell-mods");
        if let Some(change) = super::live_preview::settle(ui.ctx(), id, over) {
            shell_mods::preview(change.as_ref());
        }
        shell_mods::preview_alive();
    }
}

const NO_EFFECT: &str = "This choice doesn't work on this version of Windows.";

/// A line under an option: a warning that it changes nothing here, or a
/// quiet word about it.
fn note(ui: &mut egui::Ui, colour: Color32, text: &str) {
    ui.add_space(8.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 20.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(16.0);
            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 12.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, colour);
            ui.label(egui::RichText::new(tr(text)).size(12.5).color(colour));
        },
    );
}

/// A note about the taskbar engine, with a button when there is something
/// to do about it. True when the button was pressed.
fn guard_note(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    color: Color32,
    text: &str,
    button: Option<&str>,
) -> bool {
    let mut pressed = false;
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.28)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(12.5).color(dc.text)).wrap(),
                );
            });
            if let Some(label) = button {
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ui_kit::CONTROL_H),
                    ui_kit::end_layout(),
                    |ui| {
                        pressed = theme::dialog_btn_primary(ui, tr(label)).clicked();
                    },
                );
            }
        });
    ui.add_space(16.0);
    pressed
}

/// A name and the colours to pick from, as round swatches (Windows' own
/// first, shown as a ring).
fn colour_row(ui: &mut egui::Ui, dc: &DialogColors, name: &str, value: &mut String) {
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
    let n = shell_mods::COLOURS.len();
    for (i, (hex, label)) in shell_mods::COLOURS.iter().enumerate() {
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
        let chosen = *value == *hex;
        match hex_colour(hex) {
            None => {
                p.circle_stroke(c, 9.0, Stroke::new(1.5, dc.muted));
                p.line_segment(
                    [c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)],
                    Stroke::new(1.5, dc.muted),
                );
            }
            Some(col) => {
                p.circle_filled(c, 9.0, col);
            }
        }
        if chosen {
            p.circle_stroke(c, 12.5, Stroke::new(2.0, ACCENT));
        } else if resp.hovered() {
            p.circle_stroke(c, 12.5, Stroke::new(1.0, dc.muted));
        }
        if resp.clicked() {
            value.clone_from(&(*hex).to_owned());
        }
    }
}

/// The colour of a rule's `#AARRGGBB` (or `#RRGGBB`); none for "" and for
/// anything else.
pub fn hex_colour(hex: &str) -> Option<Color32> {
    let digits = hex.strip_prefix('#')?;
    let rgb = match digits.len() {
        8 => digits.get(2..)?,
        6 => digits,
        _ => return None,
    };
    let v = u32::from_str_radix(rgb, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rules_colour_is_read_and_anything_else_is_none() {
        assert_eq!(hex_colour("#FF102030"), Some(Color32::from_rgb(16, 32, 48)));
        assert_eq!(hex_colour("#102030"), Some(Color32::from_rgb(16, 32, 48)));
        for odd in ["", "#", "102030", "#12345", "#GGGGGG", "#FFé0203"] {
            assert_eq!(hex_colour(odd), None, "{odd}");
        }
        // Every colour the page offers is one of the two.
        for (hex, _) in shell_mods::COLOURS {
            assert!(hex.is_empty() || hex_colour(hex).is_some(), "{hex}");
        }
    }
}
