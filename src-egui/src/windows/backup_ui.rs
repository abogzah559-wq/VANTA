//! Backup and restore on the General page: one button writes every choice
//! to a file, the other reads such a file back and restarts VANTA.

use super::ui_kit;
use crate::backup::{self, Summary};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use eframe::egui::{self, Color32, RichText};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Idle,
    /// A file dialog is open, or the file is being written or read.
    Busy,
    Saved(String),
    /// Read and ready: asking before VANTA restarts.
    Asking(Summary),
    Failed(&'static str),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

fn set(state: State) {
    *STATE.lock_safe() = state;
}

/// The folder a dialog opens in: Documents, where things to keep go.
fn start_folder() -> Option<std::path::PathBuf> {
    let home = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?);
    ["Documents", "Desktop"]
        .iter()
        .map(|f| home.join(f))
        .find(|p| p.is_dir())
}

fn dialog() -> rfd::FileDialog {
    let d = rfd::FileDialog::new().add_filter(tr("VANTA backup"), &[backup::EXTENSION]);
    match start_folder() {
        Some(f) => d.set_directory(f),
        None => d,
    }
}

fn save(ctx: egui::Context) {
    set(State::Busy);
    std::thread::spawn(move || {
        let next = match dialog().set_file_name(backup::file_name()).save_file() {
            None => State::Idle,
            Some(to) => match backup::save_to(&to) {
                Ok(_) => State::Saved(
                    to.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
                Err(e) => State::Failed(e.text()),
            },
        };
        set(next);
        ctx.request_repaint();
    });
}

fn choose(ctx: egui::Context) {
    set(State::Busy);
    std::thread::spawn(move || {
        let next = match dialog().pick_file() {
            None => State::Idle,
            Some(from) => match backup::stage_from(&from) {
                Ok(summary) => State::Asking(summary),
                Err(e) => State::Failed(e.text()),
            },
        };
        set(next);
        ctx.request_repaint();
    });
}

pub fn group(ui: &mut egui::Ui, dc: &DialogColors) {
    let state = STATE.lock_safe().clone();
    let busy = state == State::Busy;
    ui_kit::group(
        ui,
        dc,
        Some("Backup"),
        Some("Everything chosen in VANTA in one file: the settings, the looks, the kits and the app icons. Keep it, or take it to another PC. Background pictures and videos stay where they are."),
        |g| {
            g.row("Save a backup", None, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if theme::dialog_btn_secondary(ui, tr("Save…"), dc).clicked() {
                        save(ui.ctx().clone());
                    }
                });
            });
            g.row("Restore from a backup", None, |ui| match &state {
                State::Asking(_) => {
                    if theme::dialog_btn_primary(ui, tr("Restore and restart")).clicked() {
                        backup::restart();
                    }
                    if theme::dialog_btn_secondary(ui, tr("Cancel"), dc).clicked() {
                        if let Some(dir) = super::aesthetics_page::data_dir() {
                            backup::forget_staged(&dir);
                        }
                        set(State::Idle);
                    }
                }
                _ => {
                    ui.add_enabled_ui(!busy, |ui| {
                        if theme::dialog_btn_secondary(ui, tr("Choose a file…"), dc).clicked() {
                            choose(ui.ctx().clone());
                        }
                    });
                }
            });
        },
    );
    let note = |ui: &mut egui::Ui, text: String, colour: Color32| {
        ui.label(RichText::new(text).size(12.0).color(colour));
    };
    match &state {
        State::Saved(name) => note(
            ui,
            format!("{} {name}", tr("Saved:")),
            Color32::from_rgb(52, 199, 89),
        ),
        State::Asking(s) => note(
            ui,
            format!(
                "{} {}. {}",
                tr("A backup from"),
                s.made,
                tr("VANTA takes its settings and starts again. What is chosen now is replaced.")
            ),
            Color32::from_rgb(255, 159, 10),
        ),
        State::Failed(why) => note(ui, tr(why).to_owned(), Color32::from_rgb(255, 99, 88)),
        State::Idle | State::Busy => {}
    }
}
