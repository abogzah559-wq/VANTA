//! The welcome tour: a few short screens the first time VANTA is opened
//! on a PC (pick a look, pick a colour, the keys worth knowing, done). It
//! shows in the app's window in place of the pages, can be skipped at any
//! step, and can be seen again from General.

use super::ui_kit;
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use eframe::egui::{self, pos2, vec2, RichText, Sense};
use std::sync::Mutex;
use tzt_core::shortcut::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Look,
    Colour,
    Keys,
    Done,
}

/// The screens, in order: the look comes from the taskbar add-ons, which
/// are for Windows 11.
fn steps(win11: bool) -> Vec<Step> {
    let mut s = Vec::new();
    if win11 {
        s.push(Step::Look);
    }
    s.extend([Step::Colour, Step::Keys, Step::Done]);
    s
}

/// The screen showing (`None`: the tour is not on).
static AT: Mutex<Option<usize>> = Mutex::new(None);

fn marker() -> Option<std::path::PathBuf> {
    super::aesthetics_page::data_dir().map(|d| d.join("tour-seen"))
}

/// On VANTA's start. `fresh`: there were no settings yet, so this is the
/// first time it runs here.
pub fn at_start(fresh: bool) {
    let seen = marker().is_some_and(|m| m.exists());
    let mut at = AT.lock_safe();
    if fresh && !seen {
        *at = Some(0);
    }
    // A development build can open at a screen: TZT_RIG_TOUR=0..3.
    if cfg!(debug_assertions) {
        if let Some(n) = std::env::var("TZT_RIG_TOUR")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
        {
            *at = Some(n);
        }
    }
}

/// Shows the tour again, from its first screen.
pub fn open() {
    *AT.lock_safe() = Some(0);
}

pub fn showing() -> bool {
    AT.lock_safe().is_some()
}

fn finish() {
    *AT.lock_safe() = None;
    if let Some(m) = marker() {
        let _ = std::fs::write(m, b"");
    }
}

/// The keys shown on the "keys" screen, with what each does.
const KEYS: &[(Action, &str)] = &[
    (Action::Overlay, "Show or hide the overlay"),
    (Action::CapturePanel, "Open the capture panel"),
    (Action::SaveReplay, "Save the last moments"),
    (Action::RecordVideo, "Start or stop a recording"),
    (Action::Screenshot, "Take a screenshot"),
    (Action::Microphone, "Mute or unmute the microphone"),
    (Action::PinOnTop, "Keep a window on top"),
];

pub fn show(ui: &mut egui::Ui, dc: &DialogColors) {
    let all = steps(crate::tweaks::is_windows_11());
    let Some(at) = *AT.lock_safe() else { return };
    let at = at.min(all.len() - 1);
    let step = all[at];
    let (title, sub) = match step {
        Step::Look => (
            "Welcome to VANTA",
            "Pick a look to start with. Everything in it can be changed later in Aesthetics.",
        ),
        Step::Colour => (
            "Choose your colour",
            "Windows' accent colour: keep it, take it from your background, or pick one.",
        ),
        Step::Keys => (
            "Keys worth knowing",
            "They work everywhere, in games too. Change any of them in Shortcuts.",
        ),
        Step::Done => (
            "You're set",
            "VANTA keeps running in the tray, next to the clock. Open it from there any time.",
        ),
    };
    // Each screen fades in and rises into place.
    let t = ui_kit::motion::entered(ui.ctx(), egui::Id::unique("tour_in"), at as u64);
    ui.set_opacity(t);
    ui.add_space(18.0 + (1.0 - t) * ui_kit::motion::RISE);
    dots(ui, dc, at, all.len());
    ui.add_space(18.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(tr(title))
                .font(crate::fonts::medium(26.0))
                .color(dc.title),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(tr(sub)).size(13.5).color(dc.muted));
    });
    ui.add_space(22.0);
    match step {
        Step::Look => super::kits_ui::cards(ui, dc),
        Step::Colour => super::accent_ui::group(ui, dc),
        Step::Keys => {
            let keys = crate::hotkey::current();
            ui_kit::group(ui, dc, None, None, |g| {
                for (action, what) in KEYS {
                    let chord = keys
                        .get(*action)
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| tr("Off").to_owned());
                    g.row(what, None, |ui| {
                        ui.label(RichText::new(chord).size(12.5).strong().color(dc.title));
                    });
                }
            });
        }
        Step::Done => {}
    }
    ui.add_space(26.0);
    // Skip at the reading side's far end; Back and Next together.
    ui_kit::row(ui, |ui| {
        ui.add_space(4.0);
        if at + 1 < all.len() && crate::theme::dialog_btn_secondary(ui, tr("Skip"), dc).clicked() {
            finish();
        }
        ui.with_layout(ui_kit::end_layout(), |ui| {
            ui.add_space(4.0);
            let last = at + 1 == all.len();
            let next = if last { "Done" } else { "Next" };
            if crate::theme::dialog_btn_primary(ui, tr(next)).clicked() {
                if last {
                    finish();
                } else {
                    *AT.lock_safe() = Some(at + 1);
                }
            }
            ui.add_space(8.0);
            if at > 0 && crate::theme::dialog_btn_secondary(ui, tr("Back"), dc).clicked() {
                *AT.lock_safe() = Some(at - 1);
            }
        });
    });
    ui.add_space(12.0);
}

/// Where the tour is: a row of dots, the current one wide.
fn dots(ui: &mut egui::Ui, dc: &DialogColors, at: usize, count: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
    let gap = 14.0;
    let total = gap * (count as f32 - 1.0);
    let rtl = ui_kit::rtl();
    for i in 0..count {
        let k = if rtl { count - 1 - i } else { i };
        let x = rect.center().x - total / 2.0 + gap * k as f32;
        let on =
            ui.ctx()
                .animate_bool_with_time(egui::Id::unique("tour_dot").with(i), i == at, 0.2);
        let half = 3.0 + 5.0 * on;
        let dot = egui::Rect::from_center_size(pos2(x, rect.center().y), vec2(half * 2.0, 6.0));
        ui.painter()
            .rect_filled(dot, 3.0, dc.muted.lerp_to_gamma(dc.tab_active, on));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_look_screen_is_for_windows_11_only() {
        assert_eq!(steps(true).first(), Some(&Step::Look));
        assert_eq!(steps(false).first(), Some(&Step::Colour));
        assert_eq!(steps(true).last(), Some(&Step::Done));
        assert_eq!(steps(false).len(), 3);
    }
}
