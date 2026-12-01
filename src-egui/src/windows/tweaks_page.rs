//! The Tweaks page: the Game Optimizer's three steps, the taskbar and
//! window extras, and the list of Windows tweaks — each with what it does,
//! whether it needs administrator rights and what makes it take effect.
//! Every change can be undone; turning a tweak off puts back what was
//! there before.

use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use crate::tweaks_runner::{self, Job, Shared};
use crate::windows::ui_kit;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tzt_core::settings;
use tzt_core::tweaks::{self, catalog, Group, Request, Restart};

#[derive(Default)]
struct State {
    /// Each tweak's state as last read (None = can't tell).
    states: BTreeMap<&'static str, Option<bool>>,
    read_at: Option<Instant>,
    reading: bool,
    /// Changes waiting for "Apply": id → on.
    pending: BTreeMap<&'static str, bool>,
    /// The last applied changes' strongest restart.
    restart: Option<Restart>,
    filter: String,
    /// The optimizer step asking to restart the PC.
    reboot_step: Option<u8>,
    /// Which edge the taskbar is on, as last read.
    edge: Option<u8>,
}

fn state() -> &'static Arc<Mutex<State>> {
    static S: OnceLock<Arc<Mutex<State>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn job() -> &'static Shared {
    static J: OnceLock<Shared> = OnceLock::new();
    J.get_or_init(|| Arc::new(Mutex::new(Job::default())))
}

/// Reads every tweak's state on a thread (some need a program run).
fn refresh(ctx: &egui::Context) {
    {
        let mut st = state().lock_safe();
        if st.reading {
            return;
        }
        st.reading = true;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let states: BTreeMap<&'static str, Option<bool>> = catalog::all()
            .iter()
            .map(|t| (t.id, tweaks::is_on(t)))
            .collect();
        let mut st = state().lock_safe();
        st.states = states;
        st.read_at = Some(Instant::now());
        st.reading = false;
        ctx.request_repaint();
    });
}

fn badge(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    // Painted at its own size, so a tall row doesn't stretch it.
    let galley =
        ui.painter()
            .layout_no_wrap(tr(text).to_owned(), egui::FontId::proportional(10.5), color);
    let size = galley.size() + egui::vec2(12.0, 4.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(6),
        color.gamma_multiply(0.16),
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
}

fn restart_words(r: Restart) -> Option<&'static str> {
    match r {
        Restart::None => None,
        Restart::Explorer => Some("Restarts Explorer"),
        Restart::SignOut => Some("After signing in again"),
        Restart::Reboot => Some("After a restart"),
    }
}

/// One Game Optimizer step: number, title, what it does, a button.
#[allow(clippy::too_many_arguments)]
fn step_card(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    n: u8,
    title: &str,
    lines: &[&str],
    warning: Option<&str>,
    button: &str,
    running: Option<&Job>,
    dir: &std::path::Path,
) {
    egui::Frame::NONE
        .fill(dc.card)
        .stroke(egui::Stroke::new(1.0, dc.card_border))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui_kit::row(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 13.0, dc.toggle_on);
                ui.painter().text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    n.to_string(),
                    egui::FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
                ui.label(
                    egui::RichText::new(tr(title))
                        .size(15.0)
                        .strong()
                        .color(dc.title),
                );
            });
            ui.add_space(4.0);
            for line in lines {
                ui_kit::row(ui, |ui| {
                    ui.label(egui::RichText::new("•").color(dc.muted));
                    ui.label(egui::RichText::new(tr(line)).size(12.0).color(dc.text));
                });
            }
            if let Some(w) = warning {
                ui.add_space(4.0);
                ui.with_layout(ui_kit::text_layout(), |ui| {
                    ui.label(
                        egui::RichText::new(tr(w))
                            .size(11.5)
                            .color(egui::Color32::from_rgb(255, 159, 10)),
                    );
                });
            }
            ui.add_space(8.0);
            ui_kit::row(ui, |ui| {
                let busy = job().lock_safe().running;
                let clicked = ui
                    .add_enabled_ui(!busy, |ui| theme::dialog_btn_primary(ui, tr(button)))
                    .inner
                    .clicked();
                if clicked {
                    state().lock_safe().reboot_step = None;
                    tweaks_runner::start(
                        dir,
                        Request {
                            changes: Vec::new(),
                            optimizer_step: Some(n),
                        },
                        job(),
                        ui.ctx().clone(),
                    );
                }
                if let Some(j) = running {
                    if j.step == n {
                        if j.running {
                            ui.spinner();
                            let (phase, count) = j.progress.split_once('|').unwrap_or(("", "0"));
                            let phase = match phase {
                                "temp" => tr("Cleaning temporary files"),
                                "prefetch" => tr("Cleaning Prefetch"),
                                "gpu" => tr("Cleaning the graphics card's cache"),
                                "logs" => tr("Deleting log files"),
                                "icons" => tr("Rebuilding the icon cache"),
                                "settings" => tr("Applying the settings"),
                                "done" => tr("Finishing"),
                                _ => tr("Waiting for the administrator prompt"),
                            };
                            ui.label(
                                egui::RichText::new(trf("{} · {} files", &[&phase, &count]))
                                    .size(11.5)
                                    .color(dc.muted),
                            );
                        } else if let Some(failed) = &j.failed {
                            if failed.is_empty() {
                                ui.label(
                                    egui::RichText::new(tr("Done"))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(52, 199, 89)),
                                );
                            } else {
                                ui.label(
                                    egui::RichText::new(trf(
                                        "Done, {} items couldn't change",
                                        &[&failed.len()],
                                    ))
                                    .size(12.0)
                                    .color(egui::Color32::from_rgb(255, 159, 10)),
                                )
                                .on_hover_text(failed.join("\n"));
                            }
                        }
                    }
                }
            });
        });
}

pub fn page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    dir: &std::path::Path,
) {
    ui_kit::page_header(
        ui,
        dc,
        "Tweaks",
        "Make Windows faster, quieter and more private. Every change says what it does, and turning it off puts back what was there before.",
    );
    let ctx = ui.ctx().clone();
    let stale = state()
        .lock_safe()
        .read_at
        .is_none_or(|t| t.elapsed() > Duration::from_secs(30));
    if stale {
        refresh(&ctx);
    }
    let current = job().lock_safe().clone();
    if current.running {
        ctx.request_repaint_after(Duration::from_millis(300));
    }
    // A finished tweak run: read the states again, once.
    if !current.running && current.failed.is_some() && current.step == 0 {
        let mut j = job().lock_safe();
        if j.failed.take().is_some() {
            drop(j);
            state().lock_safe().read_at = None;
        }
    }
    // A finished optimizer step 2 or 3: offer the restart.
    if !current.running && current.failed.is_some() && matches!(current.step, 2 | 3) {
        state().lock_safe().reboot_step = Some(current.step);
    }

    // ── Game Optimizer ───────────────────────────────────────────────
    ui_kit::group(
        ui,
        dc,
        Some("Game Optimizer"),
        Some("Three steps, each with one button. The work runs at low priority, so the PC stays responsive."),
        |g| {
            g.block(|ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        step_card(
                            ui,
                            dc,
                            1,
                            "Deep clean",
                            &[
                                "Empties the temporary folders (yours and Windows')",
                                "Empties Prefetch, Windows' record of how programs start",
                                "Empties the NVIDIA graphics card's shader cache (it rebuilds on its own)",
                                "Deletes the log files Windows, crash reports and the temporary folders keep",
                                "Rebuilds the desktop icon cache (Explorer restarts for a moment)",
                            ],
                            Some("Log files are records of what happened, kept for finding problems. Only those in Windows' log, temporary and crash-report folders are deleted, never a program's own, so nothing you use loses its history."),
                            "Apply now",
                            Some(&current),
                            dir,
                        );
                        step_card(
                            ui,
                            dc,
                            2,
                            "Optimise Windows for games",
                            &[
                                "Everything in step 1",
                                "The Ultimate Performance power plan",
                                "Game Mode on",
                                "SysMain (Superfetch) and search indexing off",
                                "Xbox Game Bar recording off",
                                "Makes sure Windows Defender keeps protecting the PC",
                            ],
                            None,
                            "Apply now",
                            Some(&current),
                            dir,
                        );
                        step_card(
                            ui,
                            dc,
                            3,
                            "Restore the defaults",
                            &[
                                "Puts back the power plan, SysMain, search indexing and Game Bar recording as they were before step 2",
                                "Files deleted in step 1 don't come back (Windows makes them again as it needs)",
                            ],
                            None,
                            "Apply now",
                            Some(&current),
                            dir,
                        );
                        let reboot = state().lock_safe().reboot_step;
                        if let Some(step) = reboot {
                            ui_kit::row(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(trf(
                                        "Step {} is done. A restart finishes it.",
                                        &[&step],
                                    ))
                                    .size(12.5)
                                    .color(dc.title),
                                );
                                if theme::dialog_btn_primary(ui, tr("Restart now")).clicked() {
                                    let _ = std::process::Command::new(tzt_core::tweaks::system_tool("shutdown"))
                                        .args(["/r", "/t", "5"])
                                        .spawn();
                                }
                                if theme::dialog_btn_secondary(ui, tr("Later"), dc).clicked() {
                                    state().lock_safe().reboot_step = None;
                                    job().lock_safe().failed = None;
                                }
                            });
                        }
                    });
            });
        },
    );

    // ── Taskbar and windows (done by the app itself) ─────────────────
    let win11 = crate::tweaks::is_windows_11();
    let st_edge = {
        let mut st = state().lock_safe();
        if st.edge.is_none() {
            st.edge = crate::tweaks::taskbar_edge();
        }
        st.edge
    };
    ui_kit::group(
        ui,
        dc,
        Some("Taskbar and windows"),
        Some("Done by 3zT Rig while it runs; nothing in Windows is changed, and turning them off is instant."),
        |g| {
            if !win11 {
            g.row(
                "Taskbar look",
                Some("Clear shows the desktop through the taskbar; blur and acrylic frost it"),
                |ui| {
                    let mut style = draft.taskbar_style.clone();
                    if ui_kit::segmented(
                        ui,
                        dc,
                        &mut style,
                        &[
                            ("normal".to_owned(), "Normal"),
                            ("clear".to_owned(), "Clear"),
                            ("blur".to_owned(), "Blur"),
                            ("acrylic".to_owned(), "Acrylic"),
                        ],
                    ) {
                        draft.taskbar_style = style;
                    }
                },
            );
            }
            if !win11 {
                g.row(
                    "Taskbar position",
                    Some("Which edge of the screen the taskbar sits on (Explorer restarts for a moment)"),
                    |ui| {
                        let mut edge = st_edge.unwrap_or(3);
                        let before = edge;
                        ui_kit::segmented(
                            ui,
                            dc,
                            &mut edge,
                            &[(3u8, "Bottom"), (1, "Top"), (0, "Left"), (2, "Right")],
                        );
                        if edge != before && crate::tweaks::set_taskbar_edge(edge) {
                            state().lock_safe().edge = Some(edge);
                        }
                    },
                );
                g.row(
                    "Hide the Start button",
                    Some("The taskbar starts with your apps; the Windows key still opens Start"),
                    |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_hide_start);
                    },
                );
            }
            g.row(
                "Volume on the taskbar",
                Some("Scroll the mouse wheel over the taskbar to turn the volume up or down"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.tweak_volume_wheel);
                },
            );
            g.row(
                "Alt + drag moves windows",
                Some("Hold Alt and drag anywhere in a window to move it"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.tweak_alt_drag);
                },
            );
            g.row(
                "Ctrl + Shift + wheel: see-through windows",
                Some("Over a window, makes it more or less see-through"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.tweak_wheel_opacity);
                },
            );
            let pin = draft
                .shortcuts
                .get(tzt_core::shortcut::Action::PinOnTop)
                .map(|c| c.to_string())
                .unwrap_or_else(|| tr("Off").to_owned());
            g.row(
                "Keep a window on top",
                Some("The window in front stays above the others; press again to let it go (change the key in Shortcuts)"),
                |ui| {
                    ui.label(egui::RichText::new(pin).size(12.5).strong().color(dc.title));
                },
            );
        },
    );

    // ── Windows tweaks ───────────────────────────────────────────────
    let mut st = state().lock_safe();
    ui_kit::row(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut st.filter)
                .hint_text(tr("Search the tweaks"))
                .desired_width(260.0),
        );
        if st.reading {
            ui.spinner();
        }
    });
    ui.add_space(6.0);
    let all = catalog::all();
    let filter = st.filter.to_lowercase();
    for group in Group::ALL {
        let items: Vec<&tweaks::Tweak> = all
            .iter()
            .filter(|t| t.group == group)
            // Only what this Windows has.
            .filter(|t| {
                if win11 {
                    !t.title.contains("(Windows 10)")
                } else {
                    !t.title.contains("(Windows 11)")
                }
            })
            .filter(|t| {
                filter.is_empty()
                    || tr(t.title).to_lowercase().contains(&filter)
                    || tr(t.what).to_lowercase().contains(&filter)
                    || t.title.to_lowercase().contains(&filter)
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        ui_kit::group(ui, dc, Some(group.title()), None, |g| {
            for t in items {
                let read = st.states.get(t.id).copied().flatten();
                let mut on = st.pending.get(t.id).copied().or(read).unwrap_or(false);
                g.row(t.title, Some(t.what), |ui| {
                    let before = on;
                    ui_kit::toggle(ui, dc, &mut on);
                    if on != before {
                        if Some(on) == read {
                            st.pending.remove(t.id);
                        } else {
                            st.pending.insert(t.id, on);
                        }
                    }
                    if let Some(words) = restart_words(t.restart) {
                        badge(ui, words, egui::Color32::from_rgb(10, 132, 255));
                    }
                    if t.admin() && !crate::elevation::is_elevated() {
                        badge(ui, "Administrator", egui::Color32::from_rgb(255, 159, 10));
                    }
                });
            }
        });
    }

    // ── Apply bar ────────────────────────────────────────────────────
    let waiting = st.pending.len();
    let restart = st.restart;
    drop(st);
    if waiting > 0 || current.running && current.step == 0 || restart.is_some() {
        ui.add_space(6.0);
        egui::Frame::NONE
            .fill(dc.card)
            .stroke(egui::Stroke::new(1.0, dc.toggle_on))
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui_kit::row(ui, |ui| {
                    if current.running && current.step == 0 {
                        ui.spinner();
                        ui.label(egui::RichText::new(tr("Applying…")).color(dc.title));
                    } else if waiting > 0 {
                        ui.label(
                            egui::RichText::new(trf("Changes waiting: {}", &[&waiting]))
                                .size(13.0)
                                .strong()
                                .color(dc.title),
                        );
                        if theme::dialog_btn_primary(ui, tr("Apply")).clicked() {
                            let mut st = state().lock_safe();
                            let changes: Vec<(String, bool)> = st
                                .pending
                                .iter()
                                .map(|(id, on)| ((*id).to_owned(), *on))
                                .collect();
                            st.restart = st
                                .pending
                                .keys()
                                .filter_map(|id| catalog::find(id).map(|t| t.restart))
                                .max()
                                .filter(|r| *r != Restart::None);
                            st.pending.clear();
                            drop(st);
                            tweaks_runner::start(
                                dir,
                                Request {
                                    changes,
                                    optimizer_step: None,
                                },
                                job(),
                                ui.ctx().clone(),
                            );
                        }
                        if theme::dialog_btn_secondary(ui, tr("Cancel"), dc).clicked() {
                            state().lock_safe().pending.clear();
                        }
                    } else if let Some(r) = restart {
                        match r {
                            Restart::Explorer => {
                                ui.label(
                                    egui::RichText::new(tr(
                                        "Some changes show after Explorer restarts.",
                                    ))
                                    .color(dc.title),
                                );
                                if theme::dialog_btn_primary(ui, tr("Restart Explorer")).clicked() {
                                    std::thread::spawn(tweaks::restart_explorer);
                                    state().lock_safe().restart = None;
                                }
                            }
                            Restart::SignOut => {
                                ui.label(
                                    egui::RichText::new(tr(
                                        "Some changes take effect after you sign out and in again.",
                                    ))
                                    .color(dc.title),
                                );
                            }
                            _ => {
                                ui.label(
                                    egui::RichText::new(tr(
                                        "Some changes take effect after a restart.",
                                    ))
                                    .color(dc.title),
                                );
                            }
                        }
                        if theme::dialog_btn_secondary(ui, tr("OK"), dc).clicked() {
                            state().lock_safe().restart = None;
                        }
                    }
                });
            });
    }
}
