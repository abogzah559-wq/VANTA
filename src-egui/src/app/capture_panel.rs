//! The capture panel (Alt+X by default), laid out like the NVIDIA app's
//! overlay: a tall panel that slides in from the side of the screen, with
//! the gallery of the latest captures, recording, the instant replay, a
//! screenshot, the microphone and the performance overlay. Esc, the
//! shortcut again, or a click back in the game closes it.

use crate::TztRigApp;
use eframe::egui;
use std::time::{Duration, Instant};
use tzt_core::shortcut::Action;
use tzt_rig::capture_link::{self, Request};
use tzt_rig::gallery;
use tzt_rig::i18n::{tr, trf};
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::windows::capture_page::clock;

const ID: &str = "capture-panel";
const TITLE: &str = "3zT Rig \u{2014} Capture";
const WIDTH: f32 = 400.0;
const BG: egui::Color32 = egui::Color32::from_rgb(20, 20, 23);
const LINE: egui::Color32 = egui::Color32::from_rgb(44, 44, 50);
const SUB: egui::Color32 = egui::Color32::from_rgb(150, 150, 158);

/// Panel state.
#[derive(Default)]
pub(crate) struct CapturePanel {
    pub open: bool,
    /// Frames shown: focus is only checked once the window had it.
    frames: u32,
    focused_once: bool,
    opened_at: Option<Instant>,
    gallery: gallery::Shared,
    /// The gallery's pictures as textures, matched to their files.
    pictures: Vec<(std::path::PathBuf, Option<egui::TextureHandle>)>,
}

/// The panel's line icons, drawn so they match at every size.
#[derive(Clone, Copy)]
enum Icon {
    Gallery,
    Record,
    Replay,
    Camera,
    Mic,
    Stats,
    Gear,
    Close,
    Play,
    Stop,
    Save,
    Chevron,
}

fn icon(p: &egui::Painter, c: egui::Pos2, r: f32, which: Icon, color: egui::Color32) {
    let st = egui::Stroke::new(1.6, color);
    let at = |x: f32, y: f32| c + egui::vec2(x * r, y * r);
    let rect = |w: f32, h: f32| egui::Rect::from_center_size(c, egui::vec2(w * r, h * r));
    match which {
        Icon::Gallery => {
            p.rect_stroke(rect(1.8, 1.4), 2.0, st, egui::StrokeKind::Middle);
            p.line_segment([at(-0.9, 0.35), at(-0.3, -0.15)], st);
            p.line_segment([at(-0.3, -0.15), at(0.2, 0.3)], st);
            p.line_segment([at(0.05, 0.15), at(0.45, -0.2)], st);
            p.line_segment([at(0.45, -0.2), at(0.9, 0.3)], st);
        }
        Icon::Record => {
            p.circle_stroke(c, 0.9 * r, st);
            p.circle_filled(c, 0.38 * r, color);
        }
        Icon::Replay => {
            let pts: Vec<_> = (0..=20)
                .map(|i| {
                    let a = -2.4 + 4.6 * i as f32 / 20.0;
                    at(0.85 * a.cos(), 0.85 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            p.line_segment([at(-0.62, -0.6), at(-0.62, -0.15)], st);
            p.line_segment([at(-0.62, -0.6), at(-0.2, -0.62)], st);
            p.line_segment([c, at(0.0, -0.45)], st);
            p.line_segment([c, at(0.3, 0.15)], st);
        }
        Icon::Camera => {
            p.rect_stroke(
                rect(1.8, 1.25).translate(egui::vec2(0.0, 0.1 * r)),
                2.0,
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([at(-0.35, -0.53), at(-0.2, -0.75)], st);
            p.line_segment([at(-0.2, -0.75), at(0.2, -0.75)], st);
            p.line_segment([at(0.2, -0.75), at(0.35, -0.53)], st);
            p.circle_stroke(at(0.0, 0.1), 0.38 * r, st);
        }
        Icon::Mic => {
            p.rect_stroke(
                egui::Rect::from_center_size(at(0.0, -0.25), egui::vec2(0.6 * r, 1.0 * r)),
                (0.3 * r) as u8,
                st,
                egui::StrokeKind::Middle,
            );
            let pts: Vec<_> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.0;
                    at(-0.6 * a.cos(), 0.1 + 0.5 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            p.line_segment([at(0.0, 0.6), at(0.0, 0.9)], st);
        }
        Icon::Stats => {
            for (i, h) in [0.6f32, 1.2, 0.9].iter().enumerate() {
                let x = -0.55 + 0.55 * i as f32;
                p.line_segment([at(x, 0.8), at(x, 0.8 - h)], egui::Stroke::new(2.2, color));
            }
        }
        Icon::Gear => {
            p.circle_stroke(c, 0.5 * r, st);
            p.circle_stroke(c, 0.18 * r, st);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                p.line_segment(
                    [
                        at(0.5 * a.cos(), 0.5 * a.sin()),
                        at(0.8 * a.cos(), 0.8 * a.sin()),
                    ],
                    egui::Stroke::new(2.0, color),
                );
            }
        }
        Icon::Close => {
            p.line_segment([at(-0.6, -0.6), at(0.6, 0.6)], st);
            p.line_segment([at(0.6, -0.6), at(-0.6, 0.6)], st);
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![at(-0.45, -0.7), at(0.7, 0.0), at(-0.45, 0.7)],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(rect(1.1, 1.1), 2.0, color);
        }
        Icon::Save => {
            p.rect_stroke(rect(1.6, 1.6), 2.0, st, egui::StrokeKind::Middle);
            p.rect_filled(
                egui::Rect::from_center_size(at(0.0, 0.35), egui::vec2(0.9 * r, 0.6 * r)),
                1.0,
                color,
            );
            p.rect_stroke(
                egui::Rect::from_center_size(at(0.05, -0.45), egui::vec2(0.8 * r, 0.5 * r)),
                1.0,
                st,
                egui::StrokeKind::Middle,
            );
        }
        Icon::Chevron => {
            let d = if tzt_rig::windows::ui_kit::rtl() {
                -1.0
            } else {
                1.0
            };
            p.line_segment([at(-0.25 * d, -0.55), at(0.3 * d, 0.0)], st);
            p.line_segment([at(0.3 * d, 0.0), at(-0.25 * d, 0.55)], st);
        }
    }
}

/// One row: icon, title, a line under it, and what is on its end. The
/// whole row is the button.
fn row(
    ui: &mut egui::Ui,
    which: Icon,
    title: &str,
    line: &str,
    end: Icon,
    end_color: egui::Color32,
) -> egui::Response {
    let rtl = tzt_rig::windows::ui_kit::rtl();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 62.0), egui::Sense::click());
    let hover = ui.ctx().animate_bool(resp.id, resp.hovered());
    let p = ui.painter();
    if hover > 0.0 {
        p.rect_filled(
            rect,
            0.0,
            egui::Color32::from_white_alpha((14.0 * hover) as u8),
        );
    }
    let side = |x: f32| {
        if rtl {
            rect.right() - x
        } else {
            rect.left() + x
        }
    };
    let far = |x: f32| {
        if rtl {
            rect.left() + x
        } else {
            rect.right() - x
        }
    };
    let white = egui::Color32::from_gray(236);
    icon(
        p,
        egui::pos2(side(30.0), rect.center().y),
        10.0,
        which,
        white,
    );
    let align = if rtl {
        egui::Align2::RIGHT_CENTER
    } else {
        egui::Align2::LEFT_CENTER
    };
    p.text(
        egui::pos2(side(58.0), rect.center().y - 10.0),
        align,
        tr(title),
        egui::FontId::proportional(15.0),
        white,
    );
    p.text(
        egui::pos2(side(58.0), rect.center().y + 11.0),
        align,
        line,
        egui::FontId::proportional(12.0),
        SUB,
    );
    icon(
        p,
        egui::pos2(far(28.0), rect.center().y),
        8.0,
        end,
        end_color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl TztRigApp {
    pub(crate) fn toggle_capture_panel(&mut self) {
        let p = &mut self.capture_panel;
        p.open = !p.open;
        p.frames = 0;
        p.focused_once = false;
        p.opened_at = Some(Instant::now());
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
        let (folder, mic_on, mic_key, stats_key) = {
            let s = self.current_settings.lock_safe();
            let k = |a| {
                s.shortcuts
                    .get(a)
                    .map(|c| c.to_string())
                    .unwrap_or_default()
            };
            (
                capture_link::options(&s, &self.dir).folder,
                s.capture_mic,
                k(Action::Microphone),
                k(Action::Overlay),
            )
        };
        if self.capture_panel.frames == 1 {
            gallery::refresh(folder.clone(), 8, &self.capture_panel.gallery, ctx.clone());
            self.capture_panel.pictures.clear();
        }
        // The whole height of the main screen, at its edge.
        let screen =
            tzt_rig::geometry::monitor_rect_by_index(0).unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
        let rtl = tzt_rig::windows::ui_kit::rtl();
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([WIDTH, 800.0])
            .with_position([screen[0], screen[1]])
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_active(true)
            .with_visible(true);

        let mut close = false;
        let mut toggle_replay = false;
        let mut toggle_mic = false;
        let mut toggle_stats = false;
        let mut open_app = false;
        let panel = &mut self.capture_panel;
        let slide = panel
            .opened_at
            .map_or(1.0, |t| (t.elapsed().as_secs_f32() / 0.18).min(1.0));
        let slide = 1.0 - (1.0 - slide).powi(3);
        if slide < 1.0 {
            ctx.request_repaint();
        }
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            // Real pixels: the full height of the main screen, at its edge.
            #[cfg(windows)]
            if panel.frames <= 3 {
                let k = vctx.pixels_per_point();
                let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                let w = (WIDTH * k).round() as i32;
                let x = if rtl {
                    (screen[0] + screen[2]) as i32 - w
                } else {
                    screen[0] as i32
                };
                tzt_rig::win_opacity::move_window(hwnd, x, screen[1] as i32);
                if panel.frames == 1 {
                    vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        WIDTH,
                        screen[3] / k,
                    )));
                    tzt_rig::game_window::exclude_from_capture(hwnd, true);
                }
            }
            if panel.frames == 2 {
                vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let focused = vctx.input(|i| i.viewport().focused).unwrap_or(false);
            if focused {
                panel.focused_once = true;
            } else if panel.focused_once {
                close = true;
            }
            if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
            let full = ui.max_rect();
            let shift = (1.0 - slide) * WIDTH * if rtl { 1.0 } else { -1.0 };
            let rect = full.translate(egui::vec2(shift, 0.0));
            ui.painter()
                .rect_filled(rect, 0.0, BG.gamma_multiply(slide.max(0.3)));
            let edge_x = if rtl {
                rect.left() + 0.5
            } else {
                rect.right() - 0.5
            };
            ui.painter().line_segment(
                [
                    egui::pos2(edge_x, rect.top()),
                    egui::pos2(edge_x, rect.bottom()),
                ],
                egui::Stroke::new(1.0, LINE),
            );
            let mut content = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            let ui = &mut content;
            ui.spacing_mut().item_spacing.y = 0.0;

            // ── Header ──────────────────────────────────────────────
            let (head, _) =
                ui.allocate_exact_size(egui::vec2(rect.width(), 60.0), egui::Sense::hover());
            let p = ui.painter().clone();
            let side = |r: egui::Rect, x: f32| if rtl { r.right() - x } else { r.left() + x };
            let far = |r: egui::Rect, x: f32| if rtl { r.left() + x } else { r.right() - x };
            p.text(
                egui::pos2(side(head, 22.0), head.center().y),
                if rtl {
                    egui::Align2::RIGHT_CENTER
                } else {
                    egui::Align2::LEFT_CENTER
                },
                "3zT Rig",
                egui::FontId::proportional(18.0),
                egui::Color32::WHITE,
            );
            let close_rect = egui::Rect::from_center_size(
                egui::pos2(far(head, 26.0), head.center().y),
                egui::vec2(32.0, 32.0),
            );
            let gear_rect = close_rect.translate(egui::vec2(if rtl { 40.0 } else { -40.0 }, 0.0));
            let close_r = ui.interact(
                close_rect,
                ui.scope_id().with("close"),
                egui::Sense::click(),
            );
            let gear_r = ui.interact(gear_rect, ui.scope_id().with("gear"), egui::Sense::click());
            for (r, resp, which) in [
                (close_rect, &close_r, Icon::Close),
                (gear_rect, &gear_r, Icon::Gear),
            ] {
                if resp.hovered() {
                    p.rect_filled(r, 6.0, egui::Color32::from_white_alpha(18));
                }
                icon(&p, r.center(), 8.0, which, egui::Color32::from_gray(220));
            }
            if close_r.on_hover_text(tr("Close")).clicked() {
                close = true;
            }
            if gear_r.on_hover_text(tr("Capture settings")).clicked() {
                open_app = true;
                close = true;
            }
            p.line_segment(
                [
                    egui::pos2(rect.left(), head.bottom()),
                    egui::pos2(rect.right(), head.bottom()),
                ],
                egui::Stroke::new(1.0, LINE),
            );

            // ── Gallery ─────────────────────────────────────────────
            let count = panel
                .gallery
                .lock_safe()
                .as_ref()
                .map(|g| g.len())
                .unwrap_or(0);
            if row(
                ui,
                Icon::Gallery,
                "Gallery",
                &trf("{} latest", &[&count]),
                Icon::Chevron,
                SUB,
            )
            .clicked()
            {
                let _ = std::fs::create_dir_all(&folder);
                capture_link::open_path(&folder);
                close = true;
            }
            let items = panel.gallery.lock_safe().clone();
            let (strip, _) =
                ui.allocate_exact_size(egui::vec2(rect.width(), 92.0), egui::Sense::hover());
            match items {
                None => {
                    ui.put(
                        egui::Rect::from_center_size(strip.center(), egui::vec2(24.0, 24.0)),
                        egui::Spinner::new(),
                    );
                }
                Some(items) if items.is_empty() => {
                    ui.painter().text(
                        strip.center(),
                        egui::Align2::CENTER_CENTER,
                        tr("Nothing saved yet"),
                        egui::FontId::proportional(12.5),
                        SUB,
                    );
                }
                Some(items) => {
                    if panel.pictures.len() != items.len() {
                        panel.pictures = items
                            .iter()
                            .enumerate()
                            .map(|(n, it)| {
                                let tex = it.picture.as_ref().map(|(px, w, h)| {
                                    vctx.load_texture(
                                        format!("gallery-{n}"),
                                        egui::ColorImage::from_rgba_unmultiplied(
                                            [*w as usize, *h as usize],
                                            px,
                                        ),
                                        egui::TextureOptions::LINEAR,
                                    )
                                });
                                (it.path.clone(), tex)
                            })
                            .collect();
                    }
                    let tw = 112.0;
                    let th = 66.0;
                    for (n, (it, (_, tex))) in items.iter().zip(&panel.pictures).take(3).enumerate()
                    {
                        let x = side(strip, 22.0 + n as f32 * (tw + 10.0));
                        let x0 = if rtl { x - tw } else { x };
                        let r = egui::Rect::from_min_size(
                            egui::pos2(x0, strip.top() + 6.0),
                            egui::vec2(tw, th),
                        );
                        let resp =
                            ui.interact(r, ui.scope_id().with(("g", n)), egui::Sense::click());
                        let p = ui.painter();
                        p.rect_filled(r, 6.0, egui::Color32::from_gray(34));
                        if let Some(t) = tex {
                            // Cover the tile, keeping the picture's shape.
                            let sz = t.size_vec2();
                            let k = (tw / sz.x).max(th / sz.y);
                            let show = egui::vec2(tw / (sz.x * k), th / (sz.y * k));
                            let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), show);
                            egui::Image::new(t).uv(uv).corner_radius(6).paint_at(ui, r);
                        }
                        if it.video {
                            let c = r.center();
                            ui.painter().circle_filled(
                                c,
                                13.0,
                                egui::Color32::from_black_alpha(150),
                            );
                            icon(
                                ui.painter(),
                                c + egui::vec2(1.5, 0.0),
                                6.0,
                                Icon::Play,
                                egui::Color32::WHITE,
                            );
                        }
                        let time = chrono::DateTime::<chrono::Local>::from(it.modified)
                            .format("%H:%M")
                            .to_string();
                        let label = egui::pos2(r.left() + 6.0, r.top() + 6.0);
                        let g = ui.painter().layout_no_wrap(
                            time,
                            egui::FontId::proportional(10.5),
                            egui::Color32::WHITE,
                        );
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                label - egui::vec2(3.0, 1.0),
                                g.size() + egui::vec2(6.0, 2.0),
                            ),
                            3.0,
                            egui::Color32::from_black_alpha(160),
                        );
                        ui.painter().galley(label, g, egui::Color32::WHITE);
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                r,
                                6.0,
                                egui::Stroke::new(1.5, egui::Color32::from_gray(200)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            capture_link::open_path(&it.path);
                            close = true;
                        }
                    }
                }
            }
            let line = |ui: &mut egui::Ui| {
                let y = ui.cursor().top();
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() + 18.0, y),
                        egui::pos2(rect.right() - 18.0, y),
                    ],
                    egui::Stroke::new(1.0, LINE),
                );
                ui.add_space(6.0);
            };
            line(ui);

            // ── Record ──────────────────────────────────────────────
            let link = capture_link::get();
            let red = egui::Color32::from_rgb(255, 69, 58);
            let rec_line = match &status.recording {
                Some((_, t)) => trf("{} · Stop · {}", &[&keys[1], &clock(t.elapsed())]),
                None => trf("{} · Start", &[&keys[1]]),
            };
            let recording = status.recording.is_some();
            if row(
                ui,
                Icon::Record,
                if recording { "Recording" } else { "Record" },
                rec_line.trim_start_matches(" · "),
                if recording { Icon::Stop } else { Icon::Play },
                if recording { red } else { egui::Color32::WHITE },
            )
            .clicked()
            {
                if let Some(l) = link {
                    l.request(Request::Record);
                }
                close = true;
            }

            // ── Instant replay ──────────────────────────────────────
            let replay_line = if replay_on {
                trf(
                    "{} · Save the last {}",
                    &[&keys[0], &clock(Duration::from_secs(u64::from(seconds)))],
                )
            } else {
                tr("Off · click to turn it on").to_owned()
            };
            let r = row(
                ui,
                Icon::Replay,
                "Instant replay",
                replay_line.trim_start_matches(" · "),
                if replay_on { Icon::Save } else { Icon::Chevron },
                egui::Color32::WHITE,
            );
            if r.clicked() {
                if replay_on {
                    if let Some(l) = link {
                        l.request(Request::SaveReplay);
                    }
                    close = true;
                } else {
                    toggle_replay = true;
                }
            }
            r.context_menu(|ui| {
                if ui
                    .button(tr(if replay_on { "Turn off" } else { "Turn on" }))
                    .clicked()
                {
                    toggle_replay = true;
                    ui.close();
                }
            });

            // ── Screenshot ──────────────────────────────────────────
            if row(
                ui,
                Icon::Camera,
                "Screenshot",
                trf("{} · Save a screenshot", &[&keys[2]]).trim_start_matches(" · "),
                Icon::Camera,
                egui::Color32::WHITE,
            )
            .clicked()
            {
                close = true;
                if let Some(l) = link {
                    l.request(Request::Screenshot);
                }
            }
            line(ui);

            // ── Microphone ──────────────────────────────────────────
            let mic_line = trf(
                "{} · {}",
                &[
                    &mic_key,
                    &tr(if mic_on {
                        "In recordings"
                    } else {
                        "Not recorded"
                    }),
                ],
            );
            if row(
                ui,
                Icon::Mic,
                "Microphone",
                mic_line.trim_start_matches(" · "),
                Icon::Chevron,
                if mic_on {
                    egui::Color32::from_rgb(52, 199, 89)
                } else {
                    SUB
                },
            )
            .clicked()
            {
                toggle_mic = true;
            }

            // ── At the bottom: the performance overlay ───────────────
            let left = rect.bottom() - ui.cursor().top() - 70.0;
            if left > 0.0 {
                ui.add_space(left);
            }
            line(ui);
            if row(
                ui,
                Icon::Stats,
                "Performance overlay",
                trf("{} · Show or hide", &[&stats_key]).trim_start_matches(" · "),
                Icon::Chevron,
                SUB,
            )
            .clicked()
            {
                toggle_stats = true;
            }
        });
        if toggle_mic {
            tzt_rig::windows::settings::set_capture_mic(
                &self.dialogs.settings_win,
                &self.current_settings,
                &self.dir,
                !mic_on,
            );
        }
        if toggle_stats {
            self.toggle_overlay_mode();
        }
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
