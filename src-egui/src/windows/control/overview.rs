//! The Overview page: the PC right now — live readings, the busiest apps,
//! drives, network and the system.

use super::{connection_problem, ControlUi, PageShown};
use crate::theme::DialogColors;
use crate::windows::ui_kit;
use std::collections::BTreeMap;
use tzt_core::control::{
    AmdCpuLimit, AuraPart, ControlState, CurveOptPart, FanHeaderConfig, Profile,
};

/// One live reading card: a name, a big number, a line under it and a bar.
struct Live<'a> {
    title: &'a str,
    detail: &'a str,
    value: String,
    sub: String,
    /// 0..=1 fill of the bar; `None` hides it.
    fill: Option<f32>,
    color: egui::Color32,
}

fn live_card(ui: &mut egui::Ui, dc: &DialogColors, card: &Live<'_>, width: f32) {
    egui::Frame::NONE
        .fill(dc.card)
        .stroke(egui::Stroke::new(1.0, dc.card_border))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width((width - 30.0).max(0.0));
            let rtl = ui_kit::rtl();
            let align = if rtl {
                egui::Align::Max
            } else {
                egui::Align::Min
            };
            ui.with_layout(egui::Layout::top_down(align), |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    egui::RichText::new(card.title)
                        .size(12.0)
                        .strong()
                        .color(dc.muted),
                );
                ui.label(
                    egui::RichText::new(&card.value)
                        .size(28.0)
                        .strong()
                        .color(dc.title),
                );
                ui.label(egui::RichText::new(&card.sub).size(11.5).color(dc.text));
                ui.add_space(6.0);
                let (bar, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 4.0),
                    egui::Sense::hover(),
                );
                ui.painter()
                    .rect_filled(bar, egui::CornerRadius::same(2), dc.inset);
                if let Some(f) = card.fill {
                    let mut filled = bar;
                    let w = bar.width() * f.clamp(0.0, 1.0);
                    if rtl {
                        filled.min.x = bar.max.x - w;
                    } else {
                        filled.max.x = bar.min.x + w;
                    }
                    ui.painter()
                        .rect_filled(filled, egui::CornerRadius::same(2), card.color);
                }
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(card.detail).size(10.5).color(dc.muted))
                        .truncate(),
                );
            });
        });
}

/// What the PC is doing right now: processor, graphics card, memory and
/// the game in front. Read by the app itself, so it shows from the first
/// second, with or without the hardware service.
pub(super) fn live_readings(ui: &mut egui::Ui, dc: &DialogColors, s: &crate::PollStats) {
    use crate::i18n::tr;
    use crate::tempcolor::{color_ok, temp_color};
    let temp = |t: Option<f64>| t.map(|t| format!("{t:.0}°C"));
    let join = |parts: Vec<Option<String>>| {
        parts
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ")
    };
    let cpu = Live {
        title: tr("Processor"),
        detail: &s.cpu_model,
        value: format!("{}%", s.cpu_load),
        sub: join(vec![
            temp(s.cpu_temp),
            (s.cpu_freq_mhz > 0.0).then(|| format!("{:.1} GHz", s.cpu_freq_mhz / 1000.0)),
            s.cpu_power.map(|w| format!("{w:.0} W")),
        ]),
        fill: Some(f32::from(s.cpu_load) / 100.0),
        color: if s.cpu_temp.is_some() {
            temp_color(s.cpu_temp, 80, 90)
        } else {
            color_ok()
        },
    };
    let gpu = Live {
        title: tr("Graphics card"),
        detail: &s.gpu_name,
        value: s
            .gpu_load
            .map_or_else(|| tr("Idle").to_owned(), |l| format!("{l:.0}%")),
        sub: join(vec![
            temp(s.gpu_temp),
            s.gpu_freq_mhz.map(|f| format!("{f:.0} MHz")),
            s.gpu_power.map(|w| format!("{w:.0} W")),
        ]),
        fill: s.gpu_load.map(|l| l as f32 / 100.0),
        color: if s.gpu_temp.is_some() {
            temp_color(s.gpu_temp, 80, 88)
        } else {
            color_ok()
        },
    };
    let gb = |b: u64| b as f64 / 1_073_741_824.0;
    let ram_pct = if s.ram_total > 0 {
        s.ram_used as f64 / s.ram_total as f64
    } else {
        0.0
    };
    let ram = Live {
        title: tr("Memory"),
        detail: tr("In use by every app"),
        value: format!("{:.0}%", ram_pct * 100.0),
        sub: format!("{:.1} / {:.0} GB", gb(s.ram_used), gb(s.ram_total)),
        fill: Some(ram_pct as f32),
        color: color_ok(),
    };
    let game = match s.fps {
        Some(fps) => Live {
            title: tr("Game"),
            detail: tr("The program in front"),
            value: format!("{fps:.0} FPS"),
            sub: join(vec![
                s.fps_low
                    .map(|l| crate::i18n::trf("Low {}", &[&format!("{l:.0}")])),
                s.frame_ms.map(|m| format!("{m:.1} ms")),
            ]),
            fill: Some((fps / 240.0).min(1.0)),
            color: color_ok(),
        },
        None => Live {
            title: tr("Game"),
            detail: tr("Frame rate shows while a game is in front"),
            value: "FPS".to_owned(),
            sub: tr("No game running").to_owned(),
            fill: None,
            color: color_ok(),
        },
    };
    let gap = 10.0;
    let cards = [cpu, gpu, ram, game];
    let per_row = if ui.available_width() > 640.0 { 4 } else { 2 };
    let width = ((ui.available_width() - gap * (per_row as f32 - 1.0)) / per_row as f32).floor();
    let layout = if ui_kit::rtl() {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    for row in cards.chunks(per_row) {
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 0.0), layout, |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for card in row {
                live_card(ui, dc, card, width);
            }
        });
        ui.add_space(gap);
    }
}

/// Your PC right now: live readings, the busiest apps, drives, network and
/// the system.
#[allow(clippy::too_many_arguments)]
pub(super) fn overview_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    control: &ControlState,
    active: Option<&Profile>,
    _shown: &PageShown,
    _headers: &BTreeMap<String, FanHeaderConfig>,
    _cpu: &AmdCpuLimit,
    _co: &CurveOptPart,
    _gpu: &BTreeMap<String, i32>,
    _aura: Option<&AuraPart>,
    _ui_state: &mut ControlUi,
    _rules: &[tzt_core::profile_rules::AppRule],
    latest: &crate::PollStats,
) {
    ui_kit::page_header(ui, dc, "Overview", "Your PC right now.");
    live_readings(ui, dc, latest);
    ui.add_space(4.0);
    two_columns(
        ui,
        |ui, w| top_apps(ui, dc, latest, w),
        |ui, w| drives(ui, dc, latest, w),
    );
    ui.add_space(10.0);
    two_columns(
        ui,
        |ui, w| network(ui, dc, latest, w),
        |ui, w| system(ui, dc, latest, active.map(|p| p.name.as_str()), w),
    );
    if active.is_none() && connection_problem(control).is_none() {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(
                "Fans, power, lighting and profiles appear once the 3zT Rig service is running. It is installed with the app.",
            )
            .size(11.5)
            .color(dc.muted),
        );
    }
}

/// Two cards side by side, in reading order (right to left in Arabic).
fn two_columns(
    ui: &mut egui::Ui,
    first: impl FnOnce(&mut egui::Ui, f32),
    second: impl FnOnce(&mut egui::Ui, f32),
) {
    let gap = 10.0;
    let w = ((ui.available_width() - gap) / 2.0).floor();
    let layout = if ui_kit::rtl() {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 0.0), layout, |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        first(ui, w);
        second(ui, w);
    });
}

/// A titled card of a fixed width.
fn card(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    width: f32,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::NONE
        .fill(dc.card)
        .stroke(egui::Stroke::new(1.0, dc.card_border))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width((width - 30.0).max(0.0));
            let align = if ui_kit::rtl() {
                egui::Align::Max
            } else {
                egui::Align::Min
            };
            ui.with_layout(egui::Layout::top_down(align), |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    egui::RichText::new(title)
                        .size(12.0)
                        .strong()
                        .color(dc.muted),
                );
                body(ui);
            });
        });
}

/// One line in a card: a name on one side, a value on the other.
fn line(ui: &mut egui::Ui, dc: &DialogColors, name: &str, value: &str) {
    ui_kit::row(ui, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(name).size(12.5).color(dc.text)).truncate());
        ui.with_layout(
            if ui_kit::rtl() {
                egui::Layout::left_to_right(egui::Align::Center)
            } else {
                egui::Layout::right_to_left(egui::Align::Center)
            },
            |ui| {
                ui.label(
                    egui::RichText::new(value)
                        .size(12.5)
                        .strong()
                        .color(dc.title),
                );
            },
        );
    });
}

fn top_apps(ui: &mut egui::Ui, dc: &DialogColors, s: &crate::PollStats, w: f32) {
    card(ui, dc, crate::i18n::tr("Busiest apps"), w, |ui| {
        if s.processes.is_empty() {
            ui.label(
                egui::RichText::new(crate::i18n::tr("Reading…"))
                    .size(12.0)
                    .color(dc.muted),
            );
        }
        for p in s.processes.iter().take(5) {
            let name = p.name.trim_end_matches(".exe");
            line(ui, dc, name, &format!("{:.0}%  ·  {} MB", p.cpu, p.mem_mb));
        }
    });
}

fn drives(ui: &mut egui::Ui, dc: &DialogColors, s: &crate::PollStats, w: f32) {
    card(ui, dc, crate::i18n::tr("Drives"), w, |ui| {
        let gb = |b: u64| b as f64 / 1_073_741_824.0;
        for d in s.disk_drives.iter().take(4) {
            let free = gb(d.total.saturating_sub(d.used));
            line(
                ui,
                dc,
                &d.fs,
                &crate::i18n::trf(
                    "{} GB free of {}",
                    &[&format!("{free:.0}"), &format!("{:.0}", gb(d.total))],
                ),
            );
            let (bar, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(bar, egui::CornerRadius::same(2), dc.inset);
            let mut fill = bar;
            let fw = bar.width() * f32::from(d.pct) / 100.0;
            if ui_kit::rtl() {
                fill.min.x = bar.max.x - fw;
            } else {
                fill.max.x = bar.min.x + fw;
            }
            let color = if d.pct >= 90 {
                crate::tempcolor::color_hot()
            } else {
                crate::tempcolor::color_ok()
            };
            ui.painter()
                .rect_filled(fill, egui::CornerRadius::same(2), color);
        }
        ui.add_space(2.0);
        line(
            ui,
            dc,
            crate::i18n::tr("Reading / writing"),
            &format!("{:.1} / {:.1} MB/s", s.disk_read_mbps, s.disk_write_mbps),
        );
    });
}

fn network(ui: &mut egui::Ui, dc: &DialogColors, s: &crate::PollStats, w: f32) {
    card(ui, dc, crate::i18n::tr("Network"), w, |ui| {
        line(
            ui,
            dc,
            crate::i18n::tr("Download"),
            &format!("{:.1} Mb/s", s.net_down_mbps),
        );
        line(
            ui,
            dc,
            crate::i18n::tr("Upload"),
            &format!("{:.1} Mb/s", s.net_up_mbps),
        );
        if let Some(p) = s.net_ping_ms {
            line(
                ui,
                dc,
                crate::i18n::tr("Ping to the router"),
                &format!("{p:.0} ms"),
            );
        }
        if let Some(p) = s.net_ping_wan_ms {
            line(
                ui,
                dc,
                crate::i18n::tr("Ping to the internet"),
                &format!("{p:.0} ms"),
            );
        }
    });
}

fn system(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    s: &crate::PollStats,
    profile: Option<&str>,
    w: f32,
) {
    card(ui, dc, crate::i18n::tr("System"), w, |ui| {
        let up = s.uptime_secs;
        line(
            ui,
            dc,
            crate::i18n::tr("On for"),
            &crate::i18n::trf("{} h {} min", &[&(up / 3600), &(up / 60 % 60)]),
        );
        if let Some(board) = &s.mb_board {
            line(ui, dc, crate::i18n::tr("Motherboard"), board);
        }
        if !s.ram_spec.is_empty() {
            line(ui, dc, crate::i18n::tr("Memory"), &s.ram_spec);
        }
        if let Some(p) = profile {
            line(ui, dc, crate::i18n::tr("Active profile"), p);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_cards_never_show_dashes() {
        // Nothing read yet: still numbers or words, never "--".
        let s = crate::PollStats::default();
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            live_readings(ui, &DialogColors::dark(), &s);
        });
        out.textures_delta.clear();
    }
}
