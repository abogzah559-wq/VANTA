//! The Tweaks page: the Game Optimizer's three steps and the list of
//! Windows tweaks — each with what it does,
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

/// How a tweak stands, for its badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Windows has it now.
    Applied,
    NotApplied,
    /// Switched here, not yet applied.
    Waiting,
    /// Windows would not say.
    Unknown,
}

/// A tweak's standing from what was read from Windows itself (`read`) and
/// a change waiting for "Apply" (`pending`). Never from the settings.
fn standing(read: Option<bool>, pending: Option<bool>) -> Standing {
    match (pending, read) {
        (Some(want), have) if Some(want) != have => Standing::Waiting,
        (_, Some(true)) => Standing::Applied,
        (_, Some(false)) => Standing::NotApplied,
        (_, None) => Standing::Unknown,
    }
}

fn standing_badge(ui: &mut egui::Ui, dc: &DialogColors, s: Standing) {
    let (words, colour) = match s {
        Standing::Applied => ("Applied", egui::Color32::from_rgb(52, 199, 89)),
        Standing::NotApplied => ("Not applied", dc.muted),
        Standing::Waiting => ("Waiting", egui::Color32::from_rgb(255, 159, 10)),
        Standing::Unknown => ("Can't tell", dc.muted),
    };
    badge(ui, words, colour);
}

fn restart_words(r: Restart) -> Option<&'static str> {
    match r {
        Restart::None => None,
        Restart::Explorer => Some("Restarts Explorer"),
        Restart::SignOut => Some("After signing in again"),
        Restart::Reboot => Some("After a restart"),
    }
}

/// One level as a card filling its column: name, what it is, what it
/// does, and its buttons at the bottom.
#[allow(clippy::too_many_arguments)]
fn level_card(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    lines: &[&str],
    buttons: impl FnOnce(&mut egui::Ui),
    running: Option<&Job>,
) {
    let rect = ui.max_rect();
    let hover = ui.rect_contains_pointer(rect);
    let lift = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with(title), hover, 0.15);
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(18), dc.card);
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(18),
        egui::Stroke::new(1.0, dc.card_border.lerp_to_gamma(dc.toggle_on, lift * 0.5)),
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink2(egui::vec2(20.0, 20.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(ui_kit::text_layout()),
    );
    let ui = &mut child;
    ui.label(
        egui::RichText::new(tr(title))
            .font(crate::fonts::heading(22.0))
            .color(dc.title),
    );
    ui.add_space(6.0);
    ui.add(egui::Label::new(egui::RichText::new(tr(sub)).size(12.5).color(dc.muted)).wrap());
    ui.add_space(14.0);
    ui.spacing_mut().item_spacing.y = 7.0;
    for line in lines {
        ui_kit::row(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 2.5, dc.toggle_on);
            ui.add(
                egui::Label::new(egui::RichText::new(tr(line)).size(12.5).color(dc.text)).wrap(),
            );
        });
    }
    let room = inner.bottom() - ui.cursor().top() - 96.0;
    if room > 0.0 {
        ui.add_space(room);
    }
    ui.spacing_mut().item_spacing.y = 6.0;
    // The card's buttons share one width, so they stack as one column.
    ui.spacing_mut().interact_size.x = 148.0;
    buttons(ui);
    if let Some(j) = running {
        if j.running && j.step > 0 {
            ui_kit::row(ui, |ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(tr("Working…"))
                        .size(11.5)
                        .color(dc.muted),
                );
            });
        } else if j.step > 0 {
            if let Some(failed) = &j.failed {
                let (text, color) = if failed.is_empty() {
                    (tr("Done").to_owned(), egui::Color32::from_rgb(52, 199, 89))
                } else {
                    (
                        trf("Done, {} items couldn't change", &[&failed.len()]),
                        egui::Color32::from_rgb(255, 159, 10),
                    )
                };
                ui.label(egui::RichText::new(text).size(12.0).color(color));
            }
        }
    }
}

/// A Game Optimizer step's button.
fn optimizer_button(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    n: u8,
    label: &str,
    primary: bool,
    dir: &std::path::Path,
) {
    let busy = job().lock_safe().running;
    let clicked = ui
        .add_enabled_ui(!busy, |ui| {
            if primary {
                theme::dialog_btn_primary(ui, tr(label))
            } else {
                theme::dialog_btn_secondary(ui, tr(label), dc)
            }
        })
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
}

pub fn page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    _draft: &mut settings::Settings,
    dir: &std::path::Path,
) {
    ui_kit::page_header(
        ui,
        dc,
        "Tweaks",
        "Make Windows faster, quieter and more private. Every change says what it does, and turning it off puts back what was there before.",
    );
    let ctx = ui.ctx().clone();
    // A development build can open with the list filtered: TZT_RIG_TWEAK_FILTER.
    if cfg!(debug_assertions) {
        if let Ok(f) = std::env::var("TZT_RIG_TWEAK_FILTER") {
            let mut st = state().lock_safe();
            if st.read_at.is_none() {
                st.filter = f;
            }
        }
    }
    // Read again every few seconds while the page shows: a change made in
    // Windows itself turns up on its badge.
    let stale = state()
        .lock_safe()
        .read_at
        .is_none_or(|t| t.elapsed() > Duration::from_secs(8));
    ctx.request_repaint_after(Duration::from_secs(8));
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

    // ── Three levels, side by side: quick, medium, deep ─────────────
    let win11_here = crate::tweaks::is_windows_11();
    let medium: Vec<&'static str> = catalog::MEDIUM
        .iter()
        .copied()
        .filter(|id| {
            catalog::find(id).is_some_and(|t| {
                if win11_here {
                    !t.title.contains("(Windows 10)")
                } else {
                    !t.title.contains("(Windows 11)")
                }
            })
        })
        .collect();
    let medium_on = {
        let st = state().lock_safe();
        medium
            .iter()
            .filter(|id| st.states.get(**id).copied().flatten() == Some(true))
            .count()
    };
    let rtl = ui_kit::rtl();
    let gap = 14.0;
    let w = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
    let height = 430.0;
    let (strip, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    for i in 0..3 {
        let col = if rtl { 2 - i } else { i };
        let rect = egui::Rect::from_min_size(
            egui::pos2(strip.left() + col as f32 * (w + gap), strip.top()),
            egui::vec2(w, height),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(ui_kit::text_layout()),
        );
        let ui = &mut child;
        match i {
            0 => level_card(
                ui,
                dc,
                "Quick",
                "One click for games: cleans what Windows piles up and sets it up for play.",
                &[
                    "Empties the temporary files, Prefetch and the graphics card's shader cache",
                    "The Ultimate Performance power plan",
                    "Game Mode on, Game Bar recording off",
                    "SysMain and search indexing off",
                    "Restore puts every setting back",
                ],
                |ui| {
                    optimizer_button(ui, dc, 2, "Optimise now", true, dir);
                    optimizer_button(ui, dc, 1, "Clean only", false, dir);
                    optimizer_button(ui, dc, 3, "Restore", false, dir);
                },
                Some(&current),
            ),
            1 => level_card(
                ui,
                dc,
                "Medium",
                &trf(
                    "Safe changes for speed and privacy, chosen together ({} of {} on).",
                    &[&medium_on, &medium.len()],
                ),
                &[
                    "The app in front gets the processor first",
                    "Fewer background apps, services and processes",
                    "Telemetry, ads and suggestions off",
                    "Faster menus, hover and key repeat",
                    "Updates can be paused for longer",
                ],
                |ui| {
                    if theme::dialog_btn_primary(ui, tr("Choose all")).clicked() {
                        let mut st = state().lock_safe();
                        for id in &medium {
                            if st.states.get(*id).copied().flatten() != Some(true) {
                                st.pending.insert(id, true);
                            }
                        }
                    }
                    if theme::dialog_btn_secondary(ui, tr("Undo all"), dc).clicked() {
                        let mut st = state().lock_safe();
                        for id in &medium {
                            if st.states.get(*id).copied().flatten() == Some(true) {
                                st.pending.insert(id, false);
                            }
                        }
                    }
                },
                None,
            ),
            _ => level_card(
                ui,
                dc,
                "Deep",
                &trf(
                    "Every tweak, one by one ({}), for when you know exactly what you want.",
                    &[&catalog::all().len()],
                ),
                &[
                    "Games and performance",
                    "Privacy",
                    "File Explorer",
                    "Taskbar and Start",
                    "System and updates",
                ],
                |ui| {
                    ui.label(
                        egui::RichText::new(tr("The full list is below."))
                            .size(12.0)
                            .color(dc.muted),
                    );
                },
                None,
            ),
        }
    }
    ui.add_space(12.0);
    ui_kit::footnote(
        ui,
        dc,
        "Choosing a level marks its changes; nothing changes until you press Apply at the bottom. Every change can be turned off again in the list.",
    );
    // ── The file manager ──────────────────────────────────────────────
    ui.add_space(16.0);
    let reboot = state().lock_safe().reboot_step;
    if let Some(step) = reboot {
        ui.add_space(8.0);
        ui_kit::row(ui, |ui| {
            ui.label(
                egui::RichText::new(trf("Step {} is done. A restart finishes it.", &[&step]))
                    .size(13.0)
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
    ui.add_space(24.0);

    let win11 = crate::tweaks::is_windows_11();

    // ── Windows tweaks ───────────────────────────────────────────────
    let mut st = state().lock_safe();
    ui_kit::row(ui, |ui| {
        ui_kit::field(ui, dc, &mut st.filter, tr("Search the tweaks"), 260.0);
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
                    // Read from Windows itself, not from what VANTA remembers.
                    standing_badge(ui, dc, standing(read, st.pending.get(t.id).copied()));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_badge_says_what_windows_has_unless_a_change_waits() {
        assert_eq!(standing(Some(true), None), Standing::Applied);
        assert_eq!(standing(Some(false), None), Standing::NotApplied);
        assert_eq!(standing(None, None), Standing::Unknown);
        // Switched but not applied yet: neither claimed.
        assert_eq!(standing(Some(false), Some(true)), Standing::Waiting);
        assert_eq!(standing(Some(true), Some(false)), Standing::Waiting);
        assert_eq!(standing(None, Some(true)), Standing::Waiting);
        // A switch put back to what Windows has is no change.
        assert_eq!(standing(Some(true), Some(true)), Standing::Applied);
    }
}
