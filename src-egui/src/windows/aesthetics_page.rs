//! The Aesthetics page: how the taskbar, the desktop and Windows look.
//! Every choice is a small picture of itself, and the preview at the top
//! shows them all together before anything is applied — "Apply" puts them
//! in place at once, "Cancel" forgets them.

use crate::aesthetics::{self, For, Looks};
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use crate::windows::ui_kit;
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Stroke};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tzt_core::settings;

#[derive(Default)]
struct State {
    /// What Windows has, as last read.
    have: Option<Looks>,
    read_at: Option<Instant>,
    /// What is chosen, before "Apply".
    want: Option<Looks>,
    /// The taskbar look chosen (applied by the app itself).
    style: Option<String>,
    /// Applied changes that show after Explorer starts again.
    restart: bool,
    /// Which edge the taskbar is on (Windows 10), as last read.
    edge: Option<u8>,
    /// The section shown: taskbar, desktop, windows, extras.
    category: usize,
}

/// The real desktop picture, for the preview (read once on a thread).
type WallSlot = std::sync::Arc<Mutex<Option<Option<(Vec<u8>, u32, u32)>>>>;

fn wallpaper_pixels() -> &'static WallSlot {
    static W: OnceLock<WallSlot> = OnceLock::new();
    W.get_or_init(|| {
        let slot: WallSlot = std::sync::Arc::new(Mutex::new(None));
        let fill = std::sync::Arc::clone(&slot);
        std::thread::spawn(move || {
            let px = tzt_core::desktop_background::current()
                .and_then(|bg| {
                    let id = tzt_core::desktop_background::screens()
                        .into_iter()
                        .next()
                        .map(|s| s.id)
                        .unwrap_or_default();
                    let p = bg.path_for(&id).to_owned();
                    (!p.is_empty()).then_some(p)
                })
                .and_then(|p| crate::gallery::thumbnail(std::path::Path::new(&p), 960));
            *fill.lock_safe() = Some(px);
        });
        slot
    })
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);

/// A wallpaper for the pictures: a deep violet-to-teal sweep.
fn paint_wallpaper(p: &egui::Painter, r: Rect) {
    let mut mesh = egui::Mesh::default();
    let (a, b, c, d) = (
        Color32::from_rgb(52, 34, 110),
        Color32::from_rgb(20, 70, 110),
        Color32::from_rgb(160, 70, 120),
        Color32::from_rgb(24, 120, 130),
    );
    mesh.colored_vertex(r.left_top(), a);
    mesh.colored_vertex(r.right_top(), b);
    mesh.colored_vertex(r.right_bottom(), d);
    mesh.colored_vertex(r.left_bottom(), c);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.with_clip_rect(r).add(mesh);
    // Soft light, as on a real wallpaper.
    p.circle_filled(
        r.center() + vec2(-r.width() * 0.2, -r.height() * 0.15),
        r.height() * 0.45,
        Color32::from_white_alpha(14),
    );
}

/// A taskbar along the bottom of `r`, drawn as `want` and `style` make it.
fn paint_taskbar(p: &egui::Painter, r: Rect, want: &Looks, style: &str, scale: f32) {
    let h = (r.height() * 0.13).clamp(8.0, 30.0 * scale);
    let bar = Rect::from_min_max(pos2(r.left(), r.bottom() - h), r.max);
    let (fill, line) = match style {
        "clear" => (Color32::TRANSPARENT, Color32::TRANSPARENT),
        "blur" => (Color32::from_black_alpha(70), Color32::from_white_alpha(18)),
        "acrylic" => (
            Color32::from_rgba_unmultiplied(40, 30, 80, 150),
            Color32::from_white_alpha(26),
        ),
        _ if want.dark_system => (Color32::from_rgb(30, 30, 34), Color32::from_white_alpha(20)),
        _ => (
            Color32::from_rgb(236, 236, 240),
            Color32::from_black_alpha(20),
        ),
    };
    p.rect_filled(bar, CornerRadius::ZERO, fill);
    p.line_segment([bar.left_top(), bar.right_top()], Stroke::new(1.0, line));
    let glyph = if want.dark_system || style != "normal" {
        Color32::from_gray(235)
    } else {
        Color32::from_gray(40)
    };
    let icon = h * 0.55;
    let labels = want.combine == 2;
    let slot = if labels { icon * 3.4 } else { icon * 1.5 };
    let apps = [
        Color32::from_rgb(10, 132, 255),
        Color32::from_rgb(255, 159, 10),
        Color32::from_rgb(48, 209, 88),
        Color32::from_rgb(255, 69, 58),
    ];
    // Start, search and task view, then the apps.
    let search_w = match want.search {
        2 => icon * 5.0,
        1 | 3 => icon * 1.5,
        _ => 0.0,
    };
    let task_w = if want.task_view { icon * 1.5 } else { 0.0 };
    let total = icon * 1.5 + search_w + task_w + slot * apps.len() as f32;
    let mut x = if want.align == 0 || !aesthetics::For::Eleven.here() {
        bar.left() + icon * 0.6
    } else {
        bar.center().x - total / 2.0
    };
    let cy = bar.center().y;
    // Start: four squares.
    let s = icon / 2.2;
    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        p.rect_filled(
            Rect::from_min_size(
                pos2(x + dx * (s + 1.0), cy - s - 0.5 + dy * (s + 1.0)),
                vec2(s, s),
            ),
            1.0,
            ACCENT,
        );
    }
    x += icon * 1.5;
    if search_w > 0.0 {
        let sr = Rect::from_min_size(
            pos2(x, cy - icon * 0.45),
            vec2(search_w - icon * 0.4, icon * 0.9),
        );
        if want.search == 2 {
            p.rect_filled(sr, icon * 0.45, glyph.gamma_multiply(0.14));
        }
        p.circle_stroke(
            pos2(sr.left() + icon * 0.45, cy),
            icon * 0.22,
            Stroke::new(1.2, glyph),
        );
        x += search_w;
    }
    if task_w > 0.0 {
        p.rect_stroke(
            Rect::from_center_size(pos2(x + icon * 0.5, cy), vec2(icon * 0.8, icon * 0.6)),
            1.5,
            Stroke::new(1.2, glyph),
            egui::StrokeKind::Middle,
        );
        x += task_w;
    }
    for (i, c) in apps.iter().enumerate() {
        let ir = Rect::from_min_size(pos2(x, cy - icon / 2.0), vec2(icon, icon));
        p.rect_filled(ir, icon * 0.22, *c);
        if labels {
            p.rect_filled(
                Rect::from_min_size(
                    pos2(ir.right() + icon * 0.3, cy - 1.5),
                    vec2(slot - icon * 1.8, 3.0),
                ),
                1.5,
                glyph.gamma_multiply(0.6),
            );
        }
        // The running app's line.
        if i < 2 {
            p.rect_filled(
                Rect::from_center_size(
                    pos2(ir.center().x, bar.bottom() - 2.0),
                    vec2(icon * 0.4, 2.0),
                ),
                1.0,
                ACCENT,
            );
        }
        x += slot;
    }
    // The clock.
    let clock = if want.seconds { "12:30:45" } else { "12:30" };
    p.text(
        pos2(bar.right() - icon * 0.6, cy),
        egui::Align2::RIGHT_CENTER,
        clock,
        egui::FontId::proportional((icon * 0.55).max(7.0)),
        glyph,
    );
}

/// A desktop shortcut icon, with or without its arrow.
fn paint_shortcut(p: &egui::Painter, c: egui::Pos2, size: f32, arrow: bool) {
    let r = Rect::from_center_size(c, vec2(size, size));
    p.rect_filled(r, size * 0.22, Color32::from_rgb(10, 132, 255));
    p.circle_filled(r.center(), size * 0.22, Color32::WHITE);
    if arrow {
        let a = Rect::from_min_size(
            pos2(r.left(), r.bottom() - size * 0.4),
            vec2(size * 0.4, size * 0.4),
        );
        p.rect_filled(a, 2.0, Color32::WHITE);
        let st = Stroke::new(1.6, Color32::from_rgb(10, 132, 255));
        p.line_segment(
            [
                a.left_bottom() + vec2(3.0, -3.0),
                a.right_top() + vec2(-3.0, 3.0),
            ],
            st,
        );
        p.line_segment(
            [
                a.right_top() + vec2(-3.0, 3.0),
                a.right_top() + vec2(-3.0, size * 0.18),
            ],
            st,
        );
        p.line_segment(
            [
                a.right_top() + vec2(-3.0, 3.0),
                a.right_top() + vec2(-size * 0.2, 3.0),
            ],
            st,
        );
    }
}

/// A window in light or dark, see-through or not, its title bar tinted or
/// not.
fn paint_window(p: &egui::Painter, r: Rect, dark: bool, see_through: bool, accent: bool) {
    let body = if dark {
        Color32::from_rgb(32, 32, 36)
    } else {
        Color32::from_rgb(246, 246, 248)
    };
    let body = if see_through {
        body.gamma_multiply(0.86)
    } else {
        body
    };
    p.rect_filled(
        r.translate(vec2(0.0, 3.0)),
        8.0,
        Color32::from_black_alpha(50),
    );
    p.rect_filled(r, 8.0, body);
    let title = Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * 0.18));
    if accent {
        p.rect_filled(
            title,
            CornerRadius {
                nw: 8,
                ne: 8,
                sw: 0,
                se: 0,
            },
            ACCENT,
        );
    }
    let ink = if dark || accent {
        Color32::from_gray(230)
    } else {
        Color32::from_gray(40)
    };
    for (i, w) in [0.5f32, 0.8, 0.65].iter().enumerate() {
        let y = title.bottom() + r.height() * (0.18 + 0.18 * i as f32);
        let ink = if dark {
            Color32::from_gray(200)
        } else {
            Color32::from_gray(60)
        };
        p.rect_filled(
            Rect::from_min_size(pos2(r.left() + 10.0, y), vec2((r.width() - 20.0) * w, 4.0)),
            2.0,
            ink.gamma_multiply(0.6),
        );
    }
    for i in 0..3 {
        p.circle_filled(
            pos2(r.right() - 10.0 - i as f32 * 10.0, title.center().y),
            2.2,
            ink.gamma_multiply(0.8),
        );
    }
}

/// The whole preview: wallpaper, a window, a shortcut and the taskbar.
fn paint_preview(
    p: &egui::Painter,
    r: Rect,
    want: &Looks,
    style: &str,
    wall: Option<&egui::TextureHandle>,
) {
    // A soft shadow under it, then the screen itself.
    for (k, a) in [(14.0, 10u8), (8.0, 16), (3.0, 24)] {
        p.rect_filled(
            r.expand(k).translate(vec2(0.0, k * 0.5)),
            18.0 + k,
            Color32::from_black_alpha(a),
        );
    }
    p.rect_filled(r.expand(1.0), 15.0, Color32::from_white_alpha(26));
    let clip = p.with_clip_rect(r);
    match wall {
        Some(t) => {
            let sz = t.size_vec2();
            let k = (r.width() / sz.x).max(r.height() / sz.y);
            let show = vec2(r.width() / (sz.x * k), r.height() / (sz.y * k));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), show);
            clip.image(t.id(), r, uv, Color32::WHITE);
        }
        None => paint_wallpaper(&clip, r),
    }
    if want.desktop_icons {
        for i in 0..2 {
            let at = pos2(r.left() + 34.0, r.top() + 34.0 + i as f32 * 58.0);
            paint_shortcut(&clip, at, 34.0, want.arrows);
        }
    }
    let win = Rect::from_center_size(
        r.center() + vec2(r.width() * 0.08, -r.height() * 0.06),
        vec2(r.width() * 0.46, r.height() * 0.5),
    );
    paint_window(
        &clip,
        win,
        want.dark_apps,
        want.transparency,
        want.accent_titles,
    );
    paint_taskbar(&clip, r, want, style, 1.0);
}

/// The options one under the other: each a row with its name and a small
/// preview under the name; the chosen one is marked.
fn tiles<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    key: &str,
    value: &mut T,
    options: &[(T, &str)],
    paint: impl Fn(&egui::Painter, Rect, &T),
) {
    let pic = vec2(176.0, 64.0);
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for (i, (v, name)) in options.iter().enumerate() {
            let chosen = *value == *v;
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(vec2(w, pic.y + 46.0), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover = ui
                .ctx()
                .animate_bool_with_time(resp.id.with(i), resp.hovered(), 0.12);
            let p = ui.painter();
            let bg = if chosen {
                dc.inset
            } else {
                dc.card.lerp_to_gamma(dc.inset, hover)
            };
            p.rect_filled(rect, 12.0, bg);
            if chosen {
                p.rect_stroke(
                    rect,
                    12.0,
                    Stroke::new(1.5, ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
            let rtl = ui_kit::rtl();
            let pad = 14.0;
            // The round mark, then the name.
            let mark_x = if rtl {
                rect.right() - pad - 9.0
            } else {
                rect.left() + pad + 9.0
            };
            let c = pos2(mark_x, rect.top() + 21.0);
            if chosen {
                p.circle_filled(c, 9.0, ACCENT);
                let st = Stroke::new(2.0, Color32::WHITE);
                p.line_segment([c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.0)], st);
                p.line_segment([c + vec2(-1.0, 3.0), c + vec2(4.5, -3.5)], st);
            } else {
                p.circle_stroke(c, 8.5, Stroke::new(1.5, dc.muted));
            }
            let (text_pos, align) = if rtl {
                (pos2(c.x - 18.0, c.y), egui::Align2::RIGHT_CENTER)
            } else {
                (pos2(c.x + 18.0, c.y), egui::Align2::LEFT_CENTER)
            };
            p.text(
                text_pos,
                align,
                tr(name),
                crate::fonts::medium(13.5),
                if chosen { dc.title } else { dc.muted },
            );
            // The small preview under the name.
            let px = if rtl { text_pos.x - pic.x } else { text_pos.x };
            let r = Rect::from_min_size(pos2(px, rect.top() + 36.0), pic);
            p.rect_filled(r, 8.0, dc.card);
            paint(&p.with_clip_rect(r.shrink(1.0)), r.shrink(1.0), v);
            p.rect_stroke(
                r,
                8.0,
                Stroke::new(1.0, dc.card_border),
                egui::StrokeKind::Inside,
            );
            if resp.clicked() {
                *value = v.clone();
            }
        }
    });
}

/// The options as a list of rows, the way System Settings shows choices:
/// each row with its mark and name, and a real picture of Windows with that
/// option on at its far end (sharp, at the screen's own pixels).
pub(super) fn picture_options<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    key: &str,
    value: &mut T,
    options: &[(T, &str, &str)],
) -> Option<T> {
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    // The option the pointer rests on, when it isn't the chosen one (it
    // can be tried live, see `live_preview`).
    let mut over = None;
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = options.len();
        for (i, (v, name, picture)) in options.iter().enumerate() {
            let tex = super::previews::texture(&ctx, picture);
            let w = ui.available_width();
            // The picture at its own pixels, smaller only if it must be.
            let (pw, ph) = tex.as_ref().map_or((0.0, 0.0), |t| {
                let sz = t.size_vec2() / ppp;
                let room = (w * 0.62).max(120.0);
                let k = (room / sz.x).min(1.0);
                (sz.x * k, sz.y * k)
            });
            let row_h = (ph + 20.0).max(52.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = *value == *v;
            let hover = ui
                .ctx()
                .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let p = ui.painter();
            if hover > 0.0 {
                p.rect_filled(
                    rect.shrink2(vec2(4.0, 2.0)),
                    8.0,
                    Color32::from_white_alpha((10.0 * hover) as u8),
                );
            }
            if i + 1 < n {
                p.line_segment(
                    [
                        pos2(rect.left() + 16.0, rect.bottom() - 0.5),
                        pos2(rect.right() - 16.0, rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, dc.card_border),
                );
            }
            let rtl = ui_kit::rtl();
            let mark_x = if rtl {
                rect.right() - 26.0
            } else {
                rect.left() + 26.0
            };
            let c = pos2(mark_x, rect.center().y);
            if chosen {
                p.circle_filled(c, 9.0, ACCENT);
                p.circle_filled(c, 3.5, Color32::WHITE);
            } else {
                p.circle_stroke(c, 8.5, Stroke::new(1.5, dc.muted));
            }
            let (tx, align) = if rtl {
                (mark_x - 20.0, egui::Align2::RIGHT_CENTER)
            } else {
                (mark_x + 20.0, egui::Align2::LEFT_CENTER)
            };
            p.text(
                pos2(tx, rect.center().y),
                align,
                tr(name),
                crate::fonts::medium(14.0),
                if chosen { dc.title } else { dc.muted },
            );
            if let Some(t) = tex {
                let px = if rtl {
                    rect.left() + 16.0
                } else {
                    rect.right() - 16.0 - pw
                };
                let r = Rect::from_min_size(pos2(px, rect.center().y - ph / 2.0), vec2(pw, ph));
                egui::Image::new(&t).corner_radius(6).paint_at(ui, r);
                ui.painter().rect_stroke(
                    r.expand(1.0),
                    7.0,
                    Stroke::new(
                        if chosen { 2.0 } else { 1.0 },
                        if chosen { ACCENT } else { dc.card_border },
                    ),
                    egui::StrokeKind::Outside,
                );
            }
            if resp.hovered() && !chosen {
                over = Some(v.clone());
            }
            if resp.clicked() {
                *value = v.clone();
            }
        }
    });
    over
}

/// A titled block on the page holding tiles.
fn block(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    block_of(ui, dc, title, sub, false, add);
}

/// A [`block`] of something VANTA's engine draws inside Windows: it shows
/// only while VANTA runs, and its title says so.
pub(super) fn live_block(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    block_of(ui, dc, title, sub, true, add);
}

fn block_of(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    needs_vanta: bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui_kit::card_frame(dc).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(ui_kit::text_layout(), |ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 22.0),
                ui_kit::row_layout(),
                |ui| {
                    ui.label(
                        egui::RichText::new(tr(title))
                            .font(crate::fonts::medium(15.0))
                            .color(dc.title),
                    );
                    if needs_vanta {
                        ui.add_space(8.0);
                        ui_kit::needs_vanta_badge(ui, dc);
                    }
                },
            );
            if !sub.is_empty() {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(tr(sub)).size(12.5).color(dc.muted));
            }
        });
        ui.add_space(12.0);
        add(ui);
        ui.add_space(4.0);
    });
    ui.add_space(16.0);
}

/// Opens the page at one of its sections the next time it shows (0 Taskbar,
/// 1 Desktop, 2 Windows and colours, 3 Handy extras): a search result.
pub fn open_section(section: usize) {
    state().lock_safe().category = section;
}

pub fn page(ui: &mut egui::Ui, dc: &DialogColors, draft: &mut settings::Settings) {
    ui_kit::page_header(
        ui,
        dc,
        "Aesthetics",
        "How the taskbar, the desktop and Windows look. Pick, see it in the preview, then apply.",
    );
    let win11 = For::Eleven.here();
    let mut st = state().lock_safe();
    if st
        .read_at
        .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        && st.want == st.have
    {
        let looks = aesthetics::read();
        st.read_at = Some(Instant::now());
        if st.want.is_none() || st.want == st.have {
            st.want = Some(looks.clone());
        }
        st.have = Some(looks);
        if st.edge.is_none() {
            st.edge = crate::tweaks::taskbar_edge();
        }
    }
    let have = st.have.clone().unwrap_or_default();
    let mut want = st.want.clone().unwrap_or_else(|| have.clone());
    let mut style = st
        .style
        .clone()
        .unwrap_or_else(|| draft.taskbar_style.clone());
    drop(st);

    // ── The preview (Windows 10: drawn; Windows 11 has real pictures
    // beside every option instead) ─────────────────────────────────────
    if !crate::tweaks::is_windows_11() {
        let w = ui.available_width();
        let (rect, _) =
            ui.allocate_exact_size(vec2(w, (w * 0.34).min(260.0)), egui::Sense::hover());
        let wall_tex = {
            let ctx = ui.ctx().clone();
            let id = egui::Id::unique("aesthetics-wallpaper");
            match ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
                Some(t) => Some(t),
                None => {
                    let got = wallpaper_pixels().lock_safe().clone();
                    match got {
                        Some(Some((px, w, h))) => {
                            let t = ctx.load_texture(
                                "aesthetics-wallpaper",
                                egui::ColorImage::from_rgba_unmultiplied(
                                    [w as usize, h as usize],
                                    &px,
                                ),
                                egui::TextureOptions::LINEAR,
                            );
                            ctx.data_mut(|d| d.insert_temp(id, t.clone()));
                            Some(t)
                        }
                        Some(None) => None,
                        None => {
                            ctx.request_repaint_after(Duration::from_millis(150));
                            None
                        }
                    }
                }
            }
        };
        paint_preview(ui.painter(), rect, &want, &style, wall_tex.as_ref());
    }
    ui.add_space(22.0);

    ui_kit::conflict_notes(ui, dc);

    // ── The sections, as a segmented bar with a sliding highlight ────
    let cats = ["Taskbar", "Desktop", "Windows and colours", "Handy extras"];
    // A development build can open at a section: TZT_RIG_SECTION=0..3.
    if cfg!(debug_assertions) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Some(n) = std::env::var("TZT_RIG_SECTION")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
            {
                state().lock_safe().category = n;
            }
        });
    }
    let mut cat = state().lock_safe().category.min(cats.len() - 1);
    {
        let w = ui.available_width().min(640.0);
        let (bar, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 40.0), egui::Sense::hover());
        let bar = Rect::from_center_size(bar.center(), vec2(w, 40.0));
        let p = ui.painter();
        p.rect_filled(bar, 12.0, dc.inset);
        let seg = w / cats.len() as f32;
        let rtl = ui_kit::rtl();
        let slot = |i: usize| {
            let k = if rtl { cats.len() - 1 - i } else { i };
            Rect::from_min_size(
                pos2(bar.left() + k as f32 * seg, bar.top()),
                vec2(seg, 40.0),
            )
        };
        let x = ui.ctx().animate_value_with_time(
            egui::Id::unique("aesthetics-cat"),
            slot(cat).left(),
            0.22,
        );
        let pill = Rect::from_min_size(pos2(x, bar.top()), vec2(seg, 40.0)).shrink(3.0);
        p.rect_filled(pill, 9.0, dc.card);
        p.rect_stroke(
            pill,
            9.0,
            Stroke::new(1.0, Color32::from_white_alpha(22)),
            egui::StrokeKind::Inside,
        );
        for (i, name) in cats.iter().enumerate() {
            let r = slot(i);
            let resp = ui
                .interact(r, ui.scope_id().with(("cat", i)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                tr(name),
                crate::fonts::medium(13.0),
                if i == cat { dc.title } else { dc.muted },
            );
            if resp.clicked() {
                cat = i;
                state().lock_safe().category = i;
            }
        }
    }
    ui.add_space(20.0);
    // Another section fades in and rises into place.
    ui_kit::motion::enter(ui, egui::Id::unique("aesthetics-section-in"), cat as u64);

    if cat == 0 {
        // ── Taskbar ───────────────────────────────────────────────────────
        // Windows 11: not offered until the taskbar engine is reliable.
        if !win11 {
            block(
                ui,
                dc,
                "Taskbar look",
                "Clear shows the desktop through it; blur and acrylic frost it",
                |ui| {
                    let base = want.clone();
                    tiles(
                        ui,
                        dc,
                        "style",
                        &mut style,
                        &[
                            ("normal".to_owned(), "Normal"),
                            ("clear".to_owned(), "Clear"),
                            ("blur".to_owned(), "Blur"),
                            ("acrylic".to_owned(), "Acrylic"),
                        ],
                        |p, r, s| {
                            paint_wallpaper(p, r);
                            paint_taskbar(p, r, &base, s, 0.7);
                        },
                    );
                },
            );
        }
        if win11 {
            live_block(
                ui,
                dc,
                "Kits",
                "A taskbar theme, a clock and a look for your apps, together with one click",
                |ui| super::kits_ui::cards(ui, dc),
            );
            shell_mods_ui(ui, dc);
        }
        if win11 {
            block(ui, dc, "Taskbar alignment", "", |ui| {
                picture_options(
                    ui,
                    dc,
                    "align",
                    &mut want.align,
                    &[(0u32, "Left", "align-0"), (1, "Centre", "align-1")],
                );
            });
        }
        block(
            ui,
            dc,
            "Taskbar buttons",
            "Combined into one icon, or each window with its name",
            |ui| {
                picture_options(
                    ui,
                    dc,
                    "combine",
                    &mut want.combine,
                    &[
                        (0u32, "Always combine", "combine-0"),
                        (1, "When it fills up", "combine-1"),
                        (2, "Never: show names", "combine-2"),
                    ],
                );
            },
        );
        if win11 {
            block(ui, dc, "Search on the taskbar", "", |ui| {
                picture_options(
                    ui,
                    dc,
                    "search",
                    &mut want.search,
                    &[
                        (0u32, "Hidden", "search-0"),
                        (1, "Icon", "search-1"),
                        (3, "Icon and label", "search-3"),
                        (2, "Search box", "search-2"),
                    ],
                );
            });
        }
        if win11 {
            block(ui, dc, "Task view button", "", |ui| {
                picture_options(
                    ui,
                    dc,
                    "taskview",
                    &mut want.task_view,
                    &[
                        (true, "Shown", "taskview-1"),
                        (false, "Hidden", "taskview-0"),
                    ],
                );
            });
            block(ui, dc, "Seconds on the clock", "", |ui| {
                picture_options(
                    ui,
                    dc,
                    "seconds",
                    &mut want.seconds,
                    &[
                        (false, "Hours and minutes", "seconds-0"),
                        (true, "With seconds", "seconds-1"),
                    ],
                );
            });
        }
        ui_kit::group(ui, dc, Some("More for the taskbar"), None, |g| {
            if !win11 {
                g.row("Task view button", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut want.task_view);
                });
            }
            g.row(
                "Hide the taskbar by itself",
                Some("It slides away and comes back when the pointer reaches the edge"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut want.auto_hide);
                },
            );
            if !win11 {
                g.row("Seconds on the clock", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut want.seconds);
                });
            }
            if !win11 {
                g.row("Small taskbar", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut want.small_icons);
                });
                let st_edge = state().lock_safe().edge;
                g.row(
                "Taskbar position",
                Some(
                    "Which edge of the screen the taskbar sits on (Explorer restarts for a moment)",
                ),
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
        });
    }

    if cat == 1 {
        // ── Desktop ───────────────────────────────────────────────────────
        block(
            ui,
            dc,
            "Shortcut arrows",
            "The small arrow Windows puts on every shortcut on the desktop",
            |ui| {
                tiles(
                    ui,
                    dc,
                    "arrows",
                    &mut want.arrows,
                    &[(true, "With arrows"), (false, "Without arrows")],
                    |p, r, v| {
                        paint_wallpaper(p, r);
                        for i in 0..3 {
                            paint_shortcut(
                                p,
                                pos2(
                                    r.left() + r.width() * (0.25 + 0.25 * i as f32),
                                    r.center().y,
                                ),
                                r.height() * 0.32,
                                *v,
                            );
                        }
                    },
                );
            },
        );
        ui_kit::group(ui, dc, Some("Desktop"), None, |g| {
            g.row("Icons on the desktop", None, |ui| {
                ui_kit::toggle(ui, dc, &mut want.desktop_icons);
            });
            g.row(
                "Double-click hides the icons",
                Some("Double-click an empty spot of the desktop to clear it, and again to bring the icons back (while VANTA runs)"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.tweak_desktop_double);
                },
            );
        });
    }

    if cat == 2 {
        // ── Windows ───────────────────────────────────────────────────────
        block(ui, dc, "Apps", "Light or dark windows", |ui| {
            let base = want.clone();
            tiles(
                ui,
                dc,
                "apps",
                &mut want.dark_apps,
                &[(false, "Light"), (true, "Dark")],
                |p, r, v| {
                    paint_wallpaper(p, r);
                    paint_window(
                        p,
                        r.shrink2(vec2(r.width() * 0.16, r.height() * 0.16)),
                        *v,
                        base.transparency,
                        base.accent_titles,
                    );
                },
            );
        });
        block(ui, dc, "Taskbar and Start", "Light or dark", |ui| {
            picture_options(
                ui,
                dc,
                "system",
                &mut want.dark_system,
                &[(false, "Light", "system-1"), (true, "Dark", "system-0")],
            );
        });
        block(
            ui,
            dc,
            "Transparency effects",
            "Start, the taskbar and some windows let a little of the desktop through",
            |ui| {
                picture_options(
                    ui,
                    dc,
                    "transparency",
                    &mut want.transparency,
                    &[
                        (true, "On", "transparency-1"),
                        (false, "Off", "transparency-0"),
                    ],
                );
            },
        );
        super::accent_ui::group(ui, dc);
        ui.add_space(14.0);
        ui_kit::group(ui, dc, Some("Windows"), None, |g| {
            g.row("Accent colour on title bars", None, |ui| {
                ui_kit::toggle(ui, dc, &mut want.accent_titles);
            });
        });
        if win11 {
            ui.add_space(16.0);
            super::window_look_ui::blocks(ui, dc);
        }
    }

    if cat == 3 {
        dock_group(ui, dc);
        ui.add_space(14.0);
        // ── Behaviour (done by the app itself) ───────────────────────────
        ui_kit::group(
        ui,
        dc,
        Some("Handy extras"),
        Some("Done by VANTA while it runs; nothing in Windows is changed, and turning them off is instant."),
        |g| {
            g.row("Volume on the taskbar", Some("Scroll the mouse wheel over the taskbar to turn the volume up or down"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.tweak_volume_wheel);
            });
            g.row("Middle click closes the app", Some("Click a running app on the taskbar with the wheel to close its window, instead of opening another one"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.tweak_middle_close);
            });
            g.row("Taskbar hides for full windows", Some("The taskbar stays in view and slides away only while a window fills the screen"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.tweak_hide_filled);
            });
            g.row("Alt + drag moves windows", Some("Hold Alt and drag anywhere in a window to move it"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.tweak_alt_drag);
            });
            g.row("Ctrl + Shift + wheel: see-through windows", Some("Over a window, makes it more or less see-through"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.tweak_wheel_opacity);
            });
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
    }

    // ── Apply ─────────────────────────────────────────────────────────
    let changed = want != have || style != draft.taskbar_style;
    let mut st = state().lock_safe();
    st.want = Some(want.clone());
    st.style = Some(style.clone());
    if changed || st.restart {
        let count = usize::from(want.align != have.align)
            + usize::from(want.combine != have.combine)
            + usize::from(want.search != have.search)
            + usize::from(want.task_view != have.task_view)
            + usize::from(want.auto_hide != have.auto_hide)
            + usize::from(want.small_icons != have.small_icons)
            + usize::from(want.seconds != have.seconds)
            + usize::from(want.arrows != have.arrows)
            + usize::from(want.desktop_icons != have.desktop_icons)
            + usize::from(want.dark_apps != have.dark_apps)
            + usize::from(want.dark_system != have.dark_system)
            + usize::from(want.transparency != have.transparency)
            + usize::from(want.accent_titles != have.accent_titles)
            + usize::from(style != draft.taskbar_style);
        egui::Frame::NONE
            .fill(dc.card)
            .stroke(Stroke::new(1.0, ACCENT))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui_kit::row(ui, |ui| {
                    if changed {
                        ui.label(
                            egui::RichText::new(trf("Changes to apply: {}", &[&count]))
                                .font(crate::fonts::medium(14.0))
                                .color(dc.title),
                        );
                        if theme::dialog_btn_primary(ui, tr("Apply")).clicked() {
                            if let Some(dir) = crate::windows::aesthetics_page::data_dir() {
                                crate::system_reset::remember_looks(&dir);
                            }
                            st.restart |= aesthetics::apply(&have, &want);
                            draft.taskbar_style.clone_from(&style);
                            st.have = Some(want.clone());
                            st.read_at = None;
                        }
                        if theme::dialog_btn_secondary(ui, tr("Cancel"), dc).clicked() {
                            st.want = Some(have.clone());
                            st.style = Some(draft.taskbar_style.clone());
                        }
                    } else {
                        ui.label(
                            egui::RichText::new(tr(
                                "Shortcut arrows go once Explorer starts again.",
                            ))
                            .color(dc.title),
                        );
                        if theme::dialog_btn_primary(ui, tr("Restart Explorer")).clicked() {
                            std::thread::spawn(tzt_core::tweaks::restart_explorer);
                            st.restart = false;
                        }
                        if theme::dialog_btn_secondary(ui, tr("Later"), dc).clicked() {
                            st.restart = false;
                        }
                    }
                });
            });
    }
}

/// The Windows 11 taskbar themes and add-ons (VANTA's engine in Explorer):
/// applied as soon as they are picked.
fn shell_mods_ui(ui: &mut egui::Ui, dc: &DialogColors) {
    use crate::shell_mods;
    // What is chosen, read again after a "Reset everything".
    static MODS: Mutex<Option<(u32, shell_mods::Mods)>> = Mutex::new(None);
    let epoch = shell_mods::epoch();
    let mut m = {
        let mut kept = MODS.lock_safe();
        if kept.as_ref().is_none_or(|(e, _)| *e != epoch) {
            *kept = Some((epoch, shell_mods::load()));
        }
        kept.as_ref().map(|(_, m)| m.clone()).unwrap_or_default()
    };
    let before = m.clone();
    // The option the pointer rests on, as the add-ons would be with it.
    let mut over: Option<shell_mods::Mods> = None;
    // The engine's two guards: a Windows build it wasn't tried on, and the
    // breaker that stops it when Explorer keeps dying with it.
    let blocked = crate::shell_guard::allowed().err();
    // What the engine found nothing to change for, on this Windows.
    let broken = shell_mods::broken(&m);
    match blocked {
        Some(crate::shell_guard::Blocked::Tripped) => {
            if guard_note(
                ui,
                dc,
                ui_kit::C_WARN,
                tr("Taskbar add-ons were stopped to protect Windows. Explorer closed twice right after they were loaded. Your choices are kept."),
                Some("Try again"),
            ) {
                shell_mods::retry();
            }
        }
        Some(crate::shell_guard::Blocked::UntestedBuild(build)) => {
            // A try that Explorer did not survive says so; either way the
            // user may try, under the breaker.
            let (text, button) = if crate::shell_guard::own_risk_failed() {
                (
                    "These looks were tried on this version of Windows (build {}) and Explorer closed twice right after they loaded, so they are off again. Your choices are kept.",
                    "Try again",
                )
            } else {
                (
                    "These looks haven't been tried on this version of Windows (build {}) yet, so they are off. You can try them at your own risk: if Explorer closes twice right after they load, VANTA turns them off again by itself.",
                    "Try on this Windows",
                )
            };
            if guard_note(ui, dc, ui_kit::C_WARN, &trf(text, &[&build]), Some(button)) {
                shell_mods::try_at_own_risk();
            }
        }
        _ => {}
    }
    if blocked.is_none()
        && crate::shell_guard::at_own_risk()
        && guard_note(
            ui,
            dc,
            ui_kit::C_WARN,
            &trf(
                "These looks are being tried on a version of Windows they weren't made for (build {}). If the taskbar misbehaves, stop the try.",
                &[&crate::shell_guard::build()],
            ),
            Some("Stop the try"),
        )
    {
        shell_mods::stop_trying();
    }
    ui.add_enabled_ui(blocked.is_none(), |ui| {
        live_block(
            ui,
            dc,
            "Taskbar theme",
            "Restyles Windows' own taskbar, live",
            |ui| {
                let pictures: Vec<String> = shell_mods::TASKBAR_THEMES
                    .iter()
                    .map(|(id, _)| format!("theme-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::TASKBAR_THEMES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "shell-theme", &mut m.taskbar_theme, &options)
                {
                    over = Some(shell_mods::Mods {
                        taskbar_theme: v,
                        ..m.clone()
                    });
                }
            if broken.theme {
                no_effect(ui, NO_EFFECT);
            }
            },
        );
        live_block(ui, dc, "Start button", "", |ui| {
            if let Some(v) = picture_options(
                ui,
                dc,
                "shell-start",
                &mut m.hide_start,
                &[
                    (false, "Shown", "start-shown"),
                    (true, "Hidden", "start-hidden"),
                ],
            ) {
                over = Some(shell_mods::Mods {
                    hide_start: v,
                    ..m.clone()
                });
            }
            if broken.start {
                no_effect(ui, NO_EFFECT);
            }
        });
        live_block(ui, dc, "Icon size", "The apps' icons on the taskbar", |ui| {
            let options: Vec<(String, &str, String)> = shell_mods::ICON_SIZES
                .iter()
                .map(|(id, name)| ((*id).to_owned(), *name, format!("icons-{id}")))
                .collect();
            let options: Vec<(String, &str, &str)> = options
                .iter()
                .map(|(id, name, pic)| (id.clone(), *name, pic.as_str()))
                .collect();
            if let Some(v) = picture_options(ui, dc, "shell-icons", &mut m.icon_size, &options) {
                over = Some(shell_mods::Mods {
                    icon_size: v,
                    ..m.clone()
                });
            }
            if broken.icons && !m.icon_size.is_empty() {
                no_effect(ui, NO_EFFECT);
            }
        });
        live_block(ui, dc, "Space between icons", "", |ui| {
            let options: Vec<(String, &str, String)> = shell_mods::SPACINGS
                .iter()
                .map(|(id, name)| ((*id).to_owned(), *name, format!("spacing-{id}")))
                .collect();
            let options: Vec<(String, &str, &str)> = options
                .iter()
                .map(|(id, name, pic)| (id.clone(), *name, pic.as_str()))
                .collect();
            if let Some(v) = picture_options(ui, dc, "shell-spacing", &mut m.spacing, &options) {
                over = Some(shell_mods::Mods {
                    spacing: v,
                    ..m.clone()
                });
            }
            if broken.icons && !m.spacing.is_empty() {
                no_effect(ui, NO_EFFECT);
            }
        });
        live_block(
            ui,
            dc,
            "Icons grow under the pointer",
            "As on a dock: the app under the pointer lifts a little",
            |ui| {
                if let Some(v) = picture_options(
                    ui,
                    dc,
                    "shell-dock",
                    &mut m.dock_hover,
                    &[(false, "Off", "dock-0"), (true, "On", "dock-1")],
                ) {
                    over = Some(shell_mods::Mods {
                        dock_hover: v,
                        ..m.clone()
                    });
                }
                if broken.icons && m.dock_hover {
                    no_effect(ui, NO_EFFECT);
                }
            },
        );
        live_block(
            ui,
            dc,
            "Start menu",
            "What the menu is laid on, from see-through to solid black",
            |ui| {
                let pictures: Vec<String> = shell_mods::START_THEMES
                    .iter()
                    .map(|(id, _)| format!("startmenu-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::START_THEMES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "start-theme", &mut m.start_theme, &options)
                {
                    over = Some(shell_mods::Mods {
                        start_theme: v,
                        ..m.clone()
                    });
                }
                if !m.start_theme.is_empty()
                    && crate::shell_hosts::stopped(crate::shell_hosts::Host::Start)
                {
                    no_effect(
                        ui,
                        "The Start menu closed twice with this look on, so it is left as Windows draws it until VANTA starts again.",
                    );
                }
            },
        );
        live_block(
            ui,
            dc,
            "Quick settings",
            "The panel that opens from the network and sound icons",
            |ui| {
                let pictures: Vec<String> = shell_mods::PANEL_THEMES
                    .iter()
                    .map(|(id, _)| format!("panel-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::PANEL_THEMES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "panel-theme", &mut m.panel_theme, &options)
                {
                    over = Some(shell_mods::Mods {
                        panel_theme: v,
                        ..m.clone()
                    });
                }
                if !m.panel_theme.is_empty()
                    && crate::shell_hosts::stopped(crate::shell_hosts::Host::Panel)
                {
                    no_effect(
                        ui,
                        "Quick settings closed twice with this look on, so it is left as Windows draws it until VANTA starts again.",
                    );
                }
            },
        );
        live_block(
            ui,
            dc,
            "File Explorer",
            "The tabs, the address bar and the buttons under it, as one surface",
            |ui| {
                let pictures: Vec<String> = shell_mods::FILES_THEMES
                    .iter()
                    .map(|(id, _)| format!("files-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::FILES_THEMES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "files-theme", &mut m.files_theme, &options)
                {
                    over = Some(shell_mods::Mods {
                        files_theme: v,
                        ..m.clone()
                    });
                }
            },
        );
        live_block(
            ui,
            dc,
            "Settings app",
            "What the pages of Windows' Settings are laid on",
            |ui| {
                let pictures: Vec<String> = shell_mods::SETTINGS_THEMES
                    .iter()
                    .map(|(id, _)| format!("settings-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::SETTINGS_THEMES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "settings-theme", &mut m.settings_theme, &options)
                {
                    over = Some(shell_mods::Mods {
                        settings_theme: v,
                        ..m.clone()
                    });
                }
                if !m.settings_theme.is_empty()
                    && crate::shell_hosts::stopped(crate::shell_hosts::Host::Settings)
                {
                    no_effect(
                        ui,
                        "Settings closed twice right after this look went on, so it is left as Windows draws it until VANTA starts again.",
                    );
                }
            },
        );
        // The clock and the date.
        live_block(
            ui,
            dc,
            "Clock and date",
            "The clock's look and colours on the taskbar",
            |ui| {
                // VANTA's own clock, drawn over Windows' one; off, the
                // looks below restyle Windows' clock instead.
                if super::clock_ui::switch(ui, dc) {
                    super::clock_ui::options(ui, dc);
                    return;
                }
                let pictures: Vec<String> = shell_mods::CLOCK_STYLES
                    .iter()
                    .map(|(id, _)| format!("clock-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::CLOCK_STYLES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "clock-style", &mut m.clock_style, &options)
                {
                    over = Some(shell_mods::Mods {
                        clock_style: v,
                        ..m.clone()
                    });
                }
                ui.add_space(6.0);
                colour_row(ui, dc, "Time colour", &mut m.time_color);
                colour_row(ui, dc, "Date colour", &mut m.date_color);
                if broken.clock {
                    no_effect(ui, NO_EFFECT);
                }
            },
        );
        // The weather.
        live_block(
            ui,
            dc,
            "Weather",
            "The weather beside the apps on the taskbar",
            |ui| {
                let pictures: Vec<String> = shell_mods::WEATHER_STYLES
                    .iter()
                    .map(|(id, _)| format!("weather-{id}"))
                    .collect();
                let options: Vec<(String, &str, &str)> = shell_mods::WEATHER_STYLES
                    .iter()
                    .zip(&pictures)
                    .map(|((id, name), pic)| ((*id).to_owned(), *name, pic.as_str()))
                    .collect();
                if let Some(v) =
                    picture_options(ui, dc, "weather-style", &mut m.weather_style, &options)
                {
                    over = Some(shell_mods::Mods {
                        weather_style: v,
                        ..m.clone()
                    });
                }
                if broken.weather {
                    no_effect(
                        ui,
                        "This choice changes nothing right now: the weather isn't on the taskbar, or this version of Windows draws it differently.",
                    );
                }
            },
        );
    });
    if m != before {
        shell_mods::set(&m);
        *MODS.lock_safe() = Some((epoch, m));
    } else if blocked.is_none() {
        // A development build can be started as if the pointer rested on a
        // taskbar theme for its first seconds, to watch it come and go.
        if cfg!(debug_assertions) {
            static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let started = *STARTED.get_or_init(Instant::now);
            if let (true, Ok(theme)) = (
                started.elapsed() < Duration::from_secs(14),
                std::env::var("TZT_RIG_HOVER_THEME"),
            ) {
                over = Some(shell_mods::Mods {
                    taskbar_theme: theme,
                    ..m.clone()
                });
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        }
        // Resting on an option tries it on the real taskbar; leaving it
        // puts the chosen one back.
        let id = egui::Id::unique("live-shell-mods");
        if let Some(change) = super::live_preview::settle(ui.ctx(), id, over) {
            shell_mods::preview(change.as_ref());
        }
        shell_mods::preview_alive();
    }
}

const NO_EFFECT: &str = "This choice doesn't work on this version of Windows.";

/// A line under an option that is chosen but changes nothing here.
fn no_effect(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 20.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(16.0);
            let (rect, _) = ui.allocate_exact_size(vec2(10.0, 12.0), egui::Sense::hover());
            ui.painter()
                .circle_filled(rect.center(), 4.0, ui_kit::C_WARN);
            ui.label(
                egui::RichText::new(tr(text))
                    .size(12.5)
                    .color(ui_kit::C_WARN),
            );
        },
    );
}

/// A note about the taskbar engine, with a button when there is something
/// to do about it. True when the button was pressed.
fn guard_note(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    color: Color32,
    text: &str,
    button: Option<&str>,
) -> bool {
    let mut pressed = false;
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.28)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(12.5).color(dc.text)).wrap(),
                );
            });
            if let Some(label) = button {
                ui.add_space(10.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ui_kit::CONTROL_H),
                    ui_kit::end_layout(),
                    |ui| {
                        pressed = theme::dialog_btn_primary(ui, tr(label)).clicked();
                    },
                );
            }
        });
    ui.add_space(16.0);
    pressed
}
/// A name and the colours to pick from, as round swatches (Windows' own
/// first, shown as a ring).
fn colour_row(ui: &mut egui::Ui, dc: &DialogColors, name: &str, value: &mut String) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 44.0), egui::Sense::hover());
    let rtl = ui_kit::rtl();
    let p = ui.painter().clone();
    let (tx, align) = if rtl {
        (rect.right() - 18.0, egui::Align2::RIGHT_CENTER)
    } else {
        (rect.left() + 18.0, egui::Align2::LEFT_CENTER)
    };
    p.text(
        pos2(tx, rect.center().y),
        align,
        tr(name),
        crate::fonts::medium(13.5),
        dc.title,
    );
    let n = crate::shell_mods::COLOURS.len();
    for (i, (hex, label)) in crate::shell_mods::COLOURS.iter().enumerate() {
        let off = (n - 1 - i) as f32 * 30.0 + 26.0;
        let x = if rtl {
            rect.left() + off
        } else {
            rect.right() - off
        };
        let c = pos2(x, rect.center().y);
        let r = Rect::from_center_size(c, vec2(26.0, 26.0));
        let resp = ui
            .interact(r, ui.scope_id().with((name, i)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr(label));
        let chosen = *value == *hex;
        if hex.is_empty() {
            p.circle_stroke(c, 9.0, Stroke::new(1.5, dc.muted));
            p.line_segment(
                [c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)],
                Stroke::new(1.5, dc.muted),
            );
        } else {
            let col = u32::from_str_radix(&hex[3..], 16).unwrap_or(0xFFFFFF);
            p.circle_filled(
                c,
                9.0,
                Color32::from_rgb((col >> 16) as u8, (col >> 8) as u8, col as u8),
            );
        }
        if chosen {
            p.circle_stroke(c, 12.5, Stroke::new(2.0, ACCENT));
        } else if resp.hovered() {
            p.circle_stroke(c, 12.5, Stroke::new(1.0, dc.muted));
        }
        if resp.clicked() {
            value.clone_from(&(*hex).to_owned());
        }
    }
}

/// The app's data folder (where the looks from before VANTA are kept).
pub fn data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("com.vanta.app"))
}

/// VANTA Dock: on or off, and how it looks. On, it runs on its own and
/// starts with Windows, so it stays with VANTA closed.
fn dock_group(ui: &mut egui::Ui, dc: &DialogColors) {
    use crate::dock_link;
    let id = egui::Id::unique("aesthetics-dock");
    let (mut on, mut s) = ui.ctx().data_mut(|d| {
        d.get_temp::<(bool, dock_link::DockSettings)>(id)
            .unwrap_or_else(|| (dock_link::enabled(), dock_link::read_settings()))
    });
    let before = (on, s.clone());
    ui_kit::group(
        ui,
        dc,
        Some("Dock"),
        Some("A row of your programs along the bottom of the screen. Drop a program on it to pin it; right-click an icon for more. It keeps working with VANTA closed."),
        |g| {
            g.row("Show the dock", Some("Starts with Windows while it's on"), |ui| {
                ui_kit::toggle(ui, dc, &mut on);
            });
            if on {
                g.row("Icon size", None, |ui| {
                    let mut v = s.size.round() as i32;
                    if ui_kit::slider_range(ui, dc, &mut v, 32..=72, 2, " px").changed() {
                        s.size = v as f32;
                    }
                });
                g.row("Grow under the pointer", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.magnify);
                });
                g.row("Hide until the pointer reaches the bottom", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.autohide);
                });
                g.row("Hide during full-screen games and videos", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.hide_fullscreen);
                });
            }
        },
    );
    if before.1 != s {
        // Pins may have changed in the dock since this page read them.
        let mut now = dock_link::read_settings();
        now.size = s.size;
        now.magnify = s.magnify;
        now.autohide = s.autohide;
        now.hide_fullscreen = s.hide_fullscreen;
        dock_link::write_settings(&now);
        s = now;
    }
    if before.0 != on && !dock_link::set_enabled(on) {
        on = dock_link::enabled();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, (on, s)));
}
