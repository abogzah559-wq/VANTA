//! Game profiles on the Overlay page: the games that have one, what each
//! switches (overlay, recording, screen), and adding a game from the
//! programs that run now or from its file.

use super::ui_kit;
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use eframe::egui::{self, RichText};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tzt_core::game_profiles::{exe_name, shown_name, GameCapture, GameOverlay, GameProfile};
use tzt_core::settings::Settings;

struct State {
    /// The programs with a window, read every few seconds.
    running: Vec<String>,
    read_at: Option<Instant>,
    /// A file dialog's answer to come.
    picking: Option<Receiver<Option<String>>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    running: Vec::new(),
    read_at: None,
    picking: None,
});

fn add(draft: &mut Settings, now: &Settings, exe: &str) {
    let exe = exe_name(exe);
    if exe.is_empty() || draft.game_profiles.iter().any(|p| p.exe == exe) {
        return;
    }
    draft.game_profiles.push(GameProfile {
        name: shown_name(&exe),
        exe,
        parts: tzt_core::game_profiles::Parts::capture(now),
    });
}

/// `now`: the settings as the app runs them (the draft with what other
/// places change), which is what "as it is now" means.
pub fn group(ui: &mut egui::Ui, dc: &DialogColors, draft: &mut Settings, now: &Settings) {
    let (running, answer) = {
        let mut st = STATE.lock_safe();
        if st
            .read_at
            .is_none_or(|t| t.elapsed() > Duration::from_secs(4))
        {
            st.running = crate::game_watch::candidates();
            st.read_at = Some(Instant::now());
        }
        let answer = st.picking.as_ref().and_then(|rx| rx.try_recv().ok());
        if answer.is_some() {
            st.picking = None;
        }
        (st.running.clone(), answer.flatten())
    };
    if let Some(path) = answer {
        add(draft, now, &path);
    }
    let on_for = now.game_profile_before.as_ref().map(|b| b.exe.clone());
    let mut remove: Option<usize> = None;
    let mut to_add: Option<String> = None;
    let mut browse = false;
    ui_kit::group(
        ui,
        dc,
        Some("Game profiles"),
        Some("While one of these games runs, VANTA uses what was kept for it, and what you had comes back when it closes. Set things up the way you want them in the game, then add it or press Update."),
        |g| {
            for (i, p) in draft.game_profiles.iter_mut().enumerate() {
                let running_now = on_for.as_deref() == Some(p.exe.as_str());
                let sub = if running_now {
                    format!("{} · {}", p.exe, tr("Running now"))
                } else {
                    p.exe.clone()
                };
                g.row(&p.name, Some(&sub), |ui| {
                    if ui_kit::icon_button(ui, dc, ui_kit::Icon::Close, tr("Remove")).clicked() {
                        remove = Some(i);
                    }
                    ui.add_space(4.0);
                    if theme::dialog_btn_secondary(ui, tr("Update"), dc)
                        .on_hover_text(tr("Keeps the overlay, recording and screen settings as they are now"))
                        .clicked()
                    {
                        let all = tzt_core::game_profiles::Parts::capture(now);
                        if p.parts.overlay.is_some() {
                            p.parts.overlay = all.overlay;
                        }
                        if p.parts.capture.is_some() {
                            p.parts.capture = all.capture;
                        }
                        if p.parts.screen.is_some() {
                            p.parts.screen = all.screen;
                        }
                    }
                });
                g.row("Switches", None, |ui| {
                    // In reading order: overlay, recording, screen.
                    if ui_kit::chip(ui, dc, tr("Screen filter"), p.parts.screen.is_some()).clicked() {
                        p.parts.screen = match p.parts.screen {
                            Some(_) => None,
                            None => Some(now.screen_filter.clone()),
                        };
                    }
                    ui.add_space(4.0);
                    if ui_kit::chip(ui, dc, tr("Recording"), p.parts.capture.is_some()).clicked() {
                        p.parts.capture = match p.parts.capture {
                            Some(_) => None,
                            None => Some(GameCapture::capture(now)),
                        };
                    }
                    ui.add_space(4.0);
                    if ui_kit::chip(ui, dc, tr("Overlay"), p.parts.overlay.is_some()).clicked() {
                        p.parts.overlay = match p.parts.overlay {
                            Some(_) => None,
                            None => Some(GameOverlay::capture(now)),
                        };
                    }
                });
            }
            g.row(
                "Add a game",
                Some("From the programs open now, or its file"),
                |ui| {
                    if theme::dialog_btn_secondary(ui, tr("Browse…"), dc).clicked() {
                        browse = true;
                    }
                    ui.add_space(8.0);
                    ui_kit::dropdown(ui, "game_profile_add", tr("Open now"), |ui| {
                        let free: Vec<&String> = running
                            .iter()
                            .filter(|exe| !draft.game_profiles.iter().any(|p| &p.exe == *exe))
                            .collect();
                        if free.is_empty() {
                            ui.label(RichText::new(tr("Nothing to add")).color(dc.muted));
                        }
                        for exe in free {
                            if ui.selectable_label(false, shown_name(exe)).clicked() {
                                to_add = Some(exe.clone());
                                ui.close();
                            }
                        }
                    });
                },
            );
        },
    );
    if let Some(i) = remove {
        draft.game_profiles.remove(i);
    }
    if let Some(exe) = to_add {
        add(draft, now, &exe);
    }
    if browse {
        let (tx, rx) = channel();
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter(tr("Programs"), &["exe"])
                .pick_file()
                .map(|p| p.display().to_string());
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
        STATE.lock_safe().picking = Some(rx);
    }
}
