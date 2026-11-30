//! The capture panel (Alt+Q by default): a small window over the game with
//! the instant replay's switch and the three actions, the way NVIDIA's
//! overlay has them. Esc, the shortcut again, or a click elsewhere closes it.

use crate::TztRigApp;
use eframe::egui;
use std::time::Duration;
use tzt_core::shortcut::Action;
use tzt_rig::capture_link::{self, Request};
use tzt_rig::i18n::{tr, trf};
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::windows::capture_page::clock;

const ID: &str = "capture-panel";
const TITLE: &str = "3zT Rig \u{2014} Capture";
const SIZE: [f32; 2] = [620.0, 236.0];

/// Panel state.
#[derive(Default)]
pub(crate) struct CapturePanel {
    pub open: bool,
    /// Frames shown: focus is only checked once the window had it.
    frames: u32,
    focused_once: bool,
}

/// One tile: an accent bar, a title, a line under it, the shortcut.
fn tile(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    title: &str,
    line: &str,
    key: &str,
    accent: egui::Color32,
    lit: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hover = ui.ctx().animate_bool(resp.id, resp.hovered());
    let p = ui.painter();
    let base = egui::Color32::from_gray(30);
    let fill = base.lerp_to_gamma(accent, if lit { 0.22 } else { 0.04 + 0.08 * hover });
    p.rect_filled(rect, egui::CornerRadius::same(14), fill);
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(14),
        egui::Stroke::new(1.0, accent.gamma_multiply(0.35 + 0.5 * hover)),
        egui::StrokeKind::Inside,
    );
    // The accent dot.
    p.circle_filled(rect.center_top() + egui::vec2(0.0, 26.0), 9.0, accent);
    p.text(
        rect.center_top() + egui::vec2(0.0, 56.0),
        egui::Align2::CENTER_CENTER,
        tr(title),
        egui::FontId::proportional(14.5),
        egui::Color32::WHITE,
    );
    p.text(
        rect.center_top() + egui::vec2(0.0, 78.0),
        egui::Align2::CENTER_CENTER,
        line,
        egui::FontId::proportional(11.5),
        egui::Color32::from_gray(185),
    );
    if !key.is_empty() {
        p.text(
            rect.center_bottom() - egui::vec2(0.0, 16.0),
            egui::Align2::CENTER_CENTER,
            key,
            egui::FontId::proportional(11.0),
            egui::Color32::from_gray(140),
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

impl TztRigApp {
    pub(crate) fn toggle_capture_panel(&mut self) {
        self.capture_panel.open = !self.capture_panel.open;
        self.capture_panel.frames = 0;
        self.capture_panel.focused_once = false;
    }

    pub(crate) fn render_capture_panel(&mut self, ctx: &egui::Context) {
        if !self.capture_panel.open {
            if self.capture_panel.frames > 0 {
                // One hidden frame closes the window.
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of(ID),
                    egui::ViewportBuilder::default().with_visible(false),
                    |_, _| {},
                );
                self.capture_panel.frames = 0;
            }
            return;
        }
        self.capture_panel.frames += 1;
        ctx.request_repaint_after(Duration::from_millis(250));

        let (replay_on, seconds, keys) = {
            let s = self.current_settings.lock_safe();
            let key = |a| {
                s.shortcuts
                    .get(a)
                    .map(|c| c.to_string())
                    .unwrap_or_default()
            };
            (
                s.capture_replay,
                s.capture_seconds,
                [
                    key(Action::SaveReplay),
                    key(Action::RecordVideo),
                    key(Action::Screenshot),
                    key(Action::CapturePanel),
                ],
            )
        };
        let status = capture_link::get().map(|l| l.status()).unwrap_or_default();
        // Centred near the top of the main screen.
        let screen =
            tzt_rig::geometry::monitor_rect_by_index(0).unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
        let pos = [
            screen[0] + ((screen[2] - SIZE[0]) / 2.0).round(),
            screen[1] + (screen[3] * 0.18).round(),
        ];
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size(SIZE)
            .with_position(pos)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_active(true)
            .with_visible(true);

        let mut close = false;
        let mut toggle_replay = false;
        let mut open_app = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            // Placed in real pixels: a logical position lands on the wrong
            // screen when screens are scaled differently.
            #[cfg(windows)]
            if self.capture_panel.frames <= 3 {
                let k = vctx.pixels_per_point();
                let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                tzt_rig::win_opacity::move_window(
                    hwnd,
                    (screen[0] + (screen[2] - SIZE[0] * k) / 2.0).round() as i32,
                    (screen[1] + screen[3] * 0.18).round() as i32,
                );
            }
            if self.capture_panel.frames == 2 {
                vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let focused = vctx.input(|i| i.viewport().focused).unwrap_or(false);
            if focused {
                self.capture_panel.focused_once = true;
            } else if self.capture_panel.focused_once {
                // Clicked elsewhere (back into the game).
                close = true;
            }
            if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(18, 19, 23))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(58)))
                .inner_margin(egui::Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    let rtl = tzt_rig::windows::ui_kit::rtl();
                    let row = if rtl {
                        egui::Layout::right_to_left(egui::Align::Center)
                    } else {
                        egui::Layout::left_to_right(egui::Align::Center)
                    };
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 24.0), row, |ui| {
                        ui.label(
                            egui::RichText::new("3zT Rig")
                                .size(15.0)
                                .strong()
                                .color(egui::Color32::WHITE),
                        );
                        let state = if let Some((_, since)) = &status.recording {
                            trf("Recording · {}", &[&clock(since.elapsed())])
                        } else if replay_on {
                            tr("Instant replay is on").to_owned()
                        } else {
                            tr("Instant replay is off").to_owned()
                        };
                        ui.label(
                            egui::RichText::new(state)
                                .size(12.0)
                                .color(egui::Color32::from_gray(170)),
                        );
                    });
                    ui.add_space(12.0);
                    let gap = 10.0;
                    let w = ((ui.available_width() - 3.0 * gap) / 4.0).floor();
                    let size = egui::vec2(w, 150.0);
                    let tiles = if rtl {
                        egui::Layout::right_to_left(egui::Align::Min)
                    } else {
                        egui::Layout::left_to_right(egui::Align::Min)
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 150.0),
                        tiles,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            let link = capture_link::get();
                            let green = egui::Color32::from_rgb(52, 199, 89);
                            if tile(
                                ui,
                                size,
                                "Instant replay",
                                if replay_on { tr("On") } else { tr("Off") },
                                "",
                                green,
                                replay_on,
                            ) {
                                toggle_replay = true;
                            }
                            let save_line = if replay_on {
                                trf(
                                    "The last {}",
                                    &[&clock(Duration::from_secs(u64::from(seconds)))],
                                )
                            } else {
                                tr("Turn the replay on first").to_owned()
                            };
                            if tile(
                                ui,
                                size,
                                "Save the replay",
                                &save_line,
                                &keys[0],
                                green,
                                false,
                            ) && replay_on
                            {
                                if let Some(l) = link {
                                    l.request(Request::SaveReplay);
                                }
                                close = true;
                            }
                            let recording = status.recording.is_some();
                            let red = egui::Color32::from_rgb(255, 69, 58);
                            let rec_line = status.recording.as_ref().map_or_else(
                                || tr("Screen and sound").to_owned(),
                                |(_, t)| clock(t.elapsed()),
                            );
                            if tile(
                                ui,
                                size,
                                if recording {
                                    "Stop recording"
                                } else {
                                    "Record"
                                },
                                &rec_line,
                                &keys[1],
                                red,
                                recording,
                            ) {
                                if let Some(l) = link {
                                    l.request(Request::Record);
                                }
                                close = true;
                            }
                            if tile(
                                ui,
                                size,
                                "Screenshot",
                                tr("The whole screen"),
                                &keys[2],
                                egui::Color32::from_rgb(10, 132, 255),
                                false,
                            ) {
                                close = true;
                                if let Some(l) = link {
                                    l.request(Request::Screenshot);
                                }
                            }
                        },
                    );
                    ui.add_space(10.0);
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 18.0), row, |ui| {
                        if ui
                            .link(egui::RichText::new(tr("Open the folder")).size(11.5))
                            .clicked()
                        {
                            let folder = {
                                let s = self.current_settings.lock_safe();
                                capture_link::options(&s, &self.dir).folder
                            };
                            let _ = std::fs::create_dir_all(&folder);
                            capture_link::open_path(&folder);
                            close = true;
                        }
                        if ui
                            .link(egui::RichText::new(tr("Capture settings")).size(11.5))
                            .clicked()
                        {
                            open_app = true;
                            close = true;
                        }
                        if !keys[3].is_empty() {
                            ui.label(
                                egui::RichText::new(trf("{} or Esc closes this", &[&keys[3]]))
                                    .size(11.0)
                                    .color(egui::Color32::from_gray(120)),
                            );
                        }
                    });
                });
        });
        if toggle_replay {
            tzt_rig::windows::settings::set_capture_replay(
                &self.dialogs.settings_win,
                &self.current_settings,
                &self.dir,
                !replay_on,
            );
        }
        if open_app {
            self.open_app(tzt_rig::windows::control::Page::Capture);
        }
        if close {
            self.capture_panel.open = false;
        }
    }
}
