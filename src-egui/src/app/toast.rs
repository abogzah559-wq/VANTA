//! The on-screen notice: a card in the top-right corner of the screen for a
//! moment ("Clip saved · Elden Ring"), where the NVIDIA app shows its own —
//! over games, where Windows' notifications are held back, and kept out of
//! recordings.
//!
//! The card is drawn by the app inside a transparent window a little larger
//! than it, so it can carry a soft shadow and slide in and out smoothly; the
//! window itself never moves while it shows.

use crate::TztRigApp;
use eframe::egui;
use std::time::Duration;
use tzt_rig::capture_link::{self, Notice};

const ID: &str = "notice-toast";
const TITLE: &str = "3zT Rig \u{2014} Notice";
/// The card, and the room around it for its shadow.
const CARD: [f32; 2] = [356.0, 72.0];
const PAD: f32 = 22.0;
const SIZE: [f32; 2] = [CARD[0] + 2.0 * PAD, CARD[1] + 2.0 * PAD];
/// From the screen's corner to the card.
const MARGIN: f32 = 6.0;
/// How long a notice shows, and how long it takes to come and go.
const SHOW: f32 = 3.2;
const IN: f32 = 0.32;
const OUT: f32 = 0.26;

#[derive(Default)]
pub(crate) struct Toast {
    shown: bool,
    excluded: bool,
    /// Where the window was put, in real pixels.
    placed: Option<(i32, i32)>,
    reveal: super::popup::Reveal,
}

/// Eases in fast and settles softly, with the slightest overshoot.
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.20158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// The notice's sign, drawn in its round badge.
fn sign(p: &egui::Painter, c: egui::Pos2, kind: Notice, alpha: f32) {
    let white = egui::Color32::WHITE.gamma_multiply(alpha);
    let st = egui::Stroke::new(2.2, white);
    match kind {
        Notice::Done => {
            p.line_segment([c + egui::vec2(-5.5, 0.5), c + egui::vec2(-1.5, 4.5)], st);
            p.line_segment([c + egui::vec2(-1.5, 4.5), c + egui::vec2(6.0, -4.5)], st);
        }
        Notice::Recording => {
            p.circle_filled(c, 5.0, white);
        }
        Notice::Problem => {
            p.line_segment([c + egui::vec2(0.0, -6.0), c + egui::vec2(0.0, 2.0)], st);
            p.circle_filled(c + egui::vec2(0.0, 6.0), 1.4, white);
        }
    }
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
                self.toast.placed = None;
            }
            return;
        };
        if !self.toast.shown {
            self.toast.reveal.start(self.dcomp_available);
        }
        self.toast.shown = true;
        let dcomp = self.dcomp_available;
        let main_hwnd = self.hwnd;
        let age = at.elapsed().as_secs_f32();
        // Every frame while it moves; a few times a second while it rests.
        if age < IN || age > SHOW - OUT - 0.05 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((SHOW - OUT - age).max(0.0)));
        }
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
            // No DWM frame behind a transparent window (third_party/egui-winit).
            .with_has_shadow(false)
            .with_visible(!self.toast.reveal.hidden());
        let toast = &mut self.toast;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            toast
                .reveal
                .tick(&vctx, TITLE, egui::Vec2::from(SIZE), dcomp, main_hwnd);
            #[cfg(windows)]
            {
                let k = vctx.pixels_per_point();
                // Real pixels: the main screen's top-right corner, always.
                let x = (screen[0] + screen[2] - (SIZE[0] - PAD + MARGIN) * k).round() as i32;
                let y = (screen[1] + (MARGIN - PAD) * k + MARGIN * k).round() as i32;
                if toast.placed != Some((x, y)) {
                    let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                    if hwnd != 0 {
                        tzt_rig::win_opacity::move_window(hwnd, x, y);
                        toast.placed = Some((x, y));
                        if !toast.excluded {
                            toast.excluded = tzt_rig::game_window::exclude_from_capture(hwnd, true);
                        }
                    }
                }
            }
            #[cfg(not(windows))]
            let _ = (screen, &toast);

            // In: slides from the right and settles. Out: slips away.
            let (shift, alpha) = if age < IN {
                let t = ease_out_back(age / IN);
                ((1.0 - t) * 60.0, (age / (IN * 0.6)).min(1.0))
            } else {
                let t = ease_in((age - (SHOW - OUT)) / OUT);
                (t * 40.0, 1.0 - t)
            };
            let alpha = alpha.clamp(0.0, 1.0);
            let card = egui::Rect::from_min_size(
                ui.max_rect().min + egui::vec2(PAD + shift, PAD),
                egui::vec2(CARD[0], CARD[1]),
            );
            let p = ui.painter();
            let radius = 18.0;
            // A soft shadow under the card.
            p.add(
                egui::epaint::Shadow {
                    offset: [0, 8],
                    blur: 24,
                    spread: 0,
                    color: egui::Color32::from_black_alpha((110.0 * alpha) as u8),
                }
                .as_shape(card, radius),
            );
            // The card: deep graphite, lighter at the top, with a hairline
            // edge that catches the light.
            let top = egui::Color32::from_rgb(44, 44, 50);
            let bottom = egui::Color32::from_rgb(28, 28, 32);
            p.rect_filled(card, radius, bottom.gamma_multiply(alpha * 0.97));
            let mut mesh = egui::Mesh::default();
            let inner = card.shrink2(egui::vec2(radius, 1.0));
            let half =
                egui::Rect::from_min_max(inner.min, egui::pos2(inner.max.x, card.center().y));
            mesh.add_colored_rect(half, egui::Color32::TRANSPARENT);
            let n = mesh.vertices.len();
            mesh.vertices[n - 4].color = top.gamma_multiply(alpha * 0.55);
            mesh.vertices[n - 3].color = top.gamma_multiply(alpha * 0.55);
            p.add(mesh);
            p.rect_stroke(
                card,
                radius,
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha((26.0 * alpha) as u8)),
                egui::StrokeKind::Inside,
            );

            // The badge: the notice's colour, with its sign.
            let accent = match kind {
                Notice::Done => egui::Color32::from_rgb(48, 209, 88),
                Notice::Recording => egui::Color32::from_rgb(255, 69, 58),
                Notice::Problem => egui::Color32::from_rgb(255, 159, 10),
            };
            let rtl = tzt_rig::windows::ui_kit::rtl();
            let badge_x = if rtl {
                card.right() - 38.0
            } else {
                card.left() + 38.0
            };
            let badge = egui::pos2(badge_x, card.center().y);
            p.circle_filled(badge, 18.0, accent.gamma_multiply(alpha * 0.22));
            p.circle_filled(badge, 13.0, accent.gamma_multiply(alpha));
            sign(p, badge, kind, alpha);

            let (x, align) = if rtl {
                (card.right() - 68.0, egui::Align2::RIGHT_CENTER)
            } else {
                (card.left() + 68.0, egui::Align2::LEFT_CENTER)
            };
            let white = egui::Color32::from_rgb(245, 245, 247).gamma_multiply(alpha);
            let dim = egui::Color32::from_rgb(160, 160, 168).gamma_multiply(alpha);
            // "3zT Rig" in small letters on the far side, as a system notice.
            let far = if rtl {
                card.left() + 16.0
            } else {
                card.right() - 16.0
            };
            p.text(
                egui::pos2(far, card.top() + 16.0),
                if rtl {
                    egui::Align2::LEFT_CENTER
                } else {
                    egui::Align2::RIGHT_CENTER
                },
                "3zT Rig",
                egui::FontId::proportional(10.5),
                dim.gamma_multiply(0.8),
            );
            if message.is_empty() {
                p.text(
                    egui::pos2(x, card.center().y),
                    align,
                    &title,
                    egui::FontId::proportional(15.5),
                    white,
                );
            } else {
                p.text(
                    egui::pos2(x, card.center().y - 10.0),
                    align,
                    &title,
                    egui::FontId::proportional(15.5),
                    white,
                );
                let max = 36;
                let line: String = if message.chars().count() > max {
                    format!("{}…", message.chars().take(max).collect::<String>())
                } else {
                    message.clone()
                };
                p.text(
                    egui::pos2(x, card.center().y + 12.0),
                    align,
                    line,
                    egui::FontId::proportional(12.5),
                    dim,
                );
            }
        });
    }
}
