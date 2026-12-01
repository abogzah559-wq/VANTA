//! The on-screen notice: a small card in the top corner of the screen for a
//! moment ("Clip saved · Elden Ring"), the way the NVIDIA app shows them —
//! over games, where Windows' own notifications are held back, and kept
//! out of recordings.

use crate::TztRigApp;
use eframe::egui;
use std::time::Duration;
use tzt_rig::capture_link::{self, Notice};

const ID: &str = "notice-toast";
const TITLE: &str = "3zT Rig \u{2014} Notice";
const SIZE: [f32; 2] = [340.0, 68.0];
/// Room between the card and the screen's corner.
const MARGIN: f32 = 24.0;

#[derive(Default)]
pub(crate) struct Toast {
    shown: bool,
    excluded: bool,
}

impl TztRigApp {
    pub(crate) fn render_toast(&mut self, ctx: &egui::Context) {
        let notices = capture_link::notices();
        let Some((title, message, kind, at)) = notices.last().cloned() else {
            if self.toast.shown {
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of(ID),
                    egui::ViewportBuilder::default().with_visible(false),
                    |_, _| {},
                );
                self.toast.shown = false;
                self.toast.excluded = false;
            }
            return;
        };
        self.toast.shown = true;
        ctx.request_repaint_after(Duration::from_millis(60));
        let screen =
            tzt_rig::geometry::monitor_rect_by_index(0).unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size(SIZE)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_active(false)
            .with_mouse_passthrough(true)
            .with_transparent(true)
            .with_visible(true);
        let excluded = &mut self.toast.excluded;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            #[cfg(windows)]
            {
                let k = vctx.pixels_per_point();
                let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                // Real pixels, in the main screen's top corner (the left
                // one when the app reads right to left).
                let x = if tzt_rig::windows::ui_kit::rtl() {
                    screen[0] + MARGIN * k
                } else {
                    screen[0] + screen[2] - (SIZE[0] + MARGIN) * k
                };
                tzt_rig::win_opacity::move_window(
                    hwnd,
                    x.round() as i32,
                    (screen[1] + MARGIN * k).round() as i32,
                );
                if !*excluded {
                    *excluded = tzt_rig::game_window::exclude_from_capture(hwnd, true);
                }
            }
            #[cfg(not(windows))]
            let _ = (screen, &excluded);
            // In and out with a short fade.
            let age = at.elapsed().as_secs_f32();
            let alpha = (age / 0.15)
                .min(1.0)
                .min(((3.2 - age) / 0.3).clamp(0.0, 1.0));
            let accent = match kind {
                Notice::Done => egui::Color32::from_rgb(52, 199, 89),
                Notice::Recording => egui::Color32::from_rgb(255, 69, 58),
                Notice::Problem => egui::Color32::from_rgb(255, 159, 10),
            };
            // Slides in from the side as it fades.
            let rect = ui
                .max_rect()
                .translate(egui::vec2((1.0 - alpha) * 24.0, 0.0));
            let p = ui.painter();
            p.rect_filled(
                rect,
                12.0,
                egui::Color32::from_rgb(22, 22, 26).gamma_multiply(alpha),
            );
            p.rect_stroke(
                rect.shrink(0.5),
                12.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(56).gamma_multiply(alpha)),
                egui::StrokeKind::Inside,
            );
            let rtl = tzt_rig::windows::ui_kit::rtl();
            let dot_x = if rtl {
                rect.right() - 26.0
            } else {
                rect.left() + 26.0
            };
            p.circle_filled(
                egui::pos2(dot_x, rect.center().y),
                9.0,
                accent.gamma_multiply(alpha),
            );
            let (x, align) = if rtl {
                (rect.right() - 46.0, egui::Align2::RIGHT_CENTER)
            } else {
                (rect.left() + 46.0, egui::Align2::LEFT_CENTER)
            };
            let white = egui::Color32::WHITE.gamma_multiply(alpha);
            let dim = egui::Color32::from_gray(170).gamma_multiply(alpha);
            if message.is_empty() {
                p.text(
                    egui::pos2(x, rect.center().y),
                    align,
                    &title,
                    egui::FontId::proportional(15.0),
                    white,
                );
            } else {
                p.text(
                    egui::pos2(x, rect.center().y - 10.0),
                    align,
                    &title,
                    egui::FontId::proportional(15.0),
                    white,
                );
                let max = 34;
                let line: String = if message.chars().count() > max {
                    format!("{}…", message.chars().take(max).collect::<String>())
                } else {
                    message.clone()
                };
                p.text(
                    egui::pos2(x, rect.center().y + 11.0),
                    align,
                    line,
                    egui::FontId::proportional(12.0),
                    dim,
                );
            }
        });
    }
}
