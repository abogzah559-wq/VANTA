//! "Screen light and colour": each screen's brightness and contrast (kept by
//! the screen), its colour (kept by Windows in a colour profile), HDR, and
//! test patterns to set them by eye. Changes show while the slider moves.

use crate::display_control::{self as dcx, ColorAdjust, Monitor};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use crate::windows::ui_kit;
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Stroke};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    monitors: Option<Vec<Monitor>>,
    loading: bool,
    read_at: Option<Instant>,
    selected: usize,
    adjust: BTreeMap<String, ColorAdjust>,
    loaded: bool,
    /// A colour change applied on screen, to be kept once the hand stops.
    unsaved: Option<(String, Instant)>,
    /// A brightness or contrast value waiting to reach the screen (DDC/CI
    /// is slow: one at a time, the latest wins).
    ddc_pending: Option<(isize, bool, u32)>,
    ddc_busy: bool,
    message: Option<(String, bool, Instant)>,
    /// The test pattern shown full screen: on which screen, which pattern.
    test: Option<(usize, usize)>,
}

fn state() -> &'static Arc<Mutex<State>> {
    static S: OnceLock<Arc<Mutex<State>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn file() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("screen-colours.json"))
}

fn load(st: &mut State) {
    if st.loaded {
        return;
    }
    st.loaded = true;
    if let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) {
        st.adjust = serde_json::from_str(&text).unwrap_or_default();
    }
}

fn save(adjust: &BTreeMap<String, ColorAdjust>) {
    if let Some(f) = file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_string_pretty(adjust).unwrap_or_default());
    }
}

/// Forgets the saved adjustments (the reset of everything).
pub fn forget_all() {
    let mut st = state().lock_safe();
    st.adjust.clear();
    st.unsaved = None;
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

fn refresh(st: &mut State) {
    if st.loading {
        return;
    }
    st.loading = true;
    let shared = Arc::clone(state());
    std::thread::spawn(move || {
        let list = dcx::monitors();
        let mut st = shared.lock_safe();
        st.monitors = Some(list);
        st.loading = false;
        st.read_at = Some(Instant::now());
    });
}

/// A titled card holding free content (like `ui_kit::group`).
fn section(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    header: &str,
    footer: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui_kit::row(ui, |ui| {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(tr(header))
                .font(crate::fonts::medium(13.5))
                .color(dc.muted),
        );
    });
    ui.add_space(6.0);
    ui_kit::card_frame(dc).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(4.0);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| ui_kit::footnote(ui, dc, tr(footer)));
    ui.add_space(24.0);
}

const PATTERNS: [&str; 5] = [
    "Black level",
    "White level",
    "Gamma",
    "Grey balance",
    "Colours",
];

/// A slider row: the name on one side, the value and the slider on the
/// other. True while the value changed this frame; `.1` when the hand let
/// go.
fn slider_row(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    shown: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> (bool, bool) {
    let mut out = (false, false);
    ui_kit::row(ui, |ui| {
        ui.add_sized(
            [150.0, 26.0],
            egui::Label::new(
                egui::RichText::new(tr(title))
                    .font(crate::fonts::medium(13.5))
                    .color(dc.title),
            ),
        );
        ui.with_layout(ui_kit::end_layout(), |ui| {
            ui.add_sized(
                [52.0, 20.0],
                egui::Label::new(egui::RichText::new(shown).size(12.0).color(dc.muted)),
            );
            ui.spacing_mut().slider_width = (ui.available_width() - 12.0).clamp(120.0, 420.0);
            let r = ui.add(
                egui::Slider::new(value, range)
                    .show_value(false)
                    .trailing_fill(true),
            );
            out = (
                r.changed(),
                r.drag_stopped() || (r.changed() && !r.dragged()),
            );
        });
    });
    ui.add_space(6.0);
    out
}

/// The screens drawn as they stand on the desk, to pick one.
fn screen_picker(ui: &mut egui::Ui, dc: &DialogColors, list: &[Monitor], selected: &mut usize) {
    let (l, t, r, b) = list.iter().fold(
        (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
        |(l, t, r, b), m| {
            (
                l.min(m.rect[0]),
                t.min(m.rect[1]),
                r.max(m.rect[2]),
                b.max(m.rect[3]),
            )
        },
    );
    let span = vec2((r - l).max(1) as f32, (b - t).max(1) as f32);
    let w = ui.available_width();
    let h = 150.0;
    let (area, _) = ui.allocate_exact_size(vec2(w, h), egui::Sense::hover());
    let scale = ((w - 40.0) / span.x).min((h - 30.0) / span.y);
    let origin = area.center() - span * scale / 2.0;
    for (i, m) in list.iter().enumerate() {
        let rect = Rect::from_min_max(
            origin + vec2((m.rect[0] - l) as f32, (m.rect[1] - t) as f32) * scale,
            origin + vec2((m.rect[2] - l) as f32, (m.rect[3] - t) as f32) * scale,
        )
        .shrink(3.0);
        let resp = ui
            .interact(
                rect,
                ui.scope_id().with(("screen", i)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let chosen = *selected == i;
        let hover = ui
            .ctx()
            .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        let p = ui.painter();
        let fill = if chosen {
            dc.tab_active.gamma_multiply(0.28)
        } else {
            dc.inset.lerp_to_gamma(dc.inner, hover)
        };
        p.rect_filled(rect, CornerRadius::same(8), fill);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            if chosen {
                Stroke::new(2.0, dc.tab_active)
            } else {
                Stroke::new(1.0, dc.card_border)
            },
            egui::StrokeKind::Inside,
        );
        p.text(
            rect.center() - vec2(0.0, 7.0),
            egui::Align2::CENTER_CENTER,
            format!("{}", i + 1),
            crate::fonts::heading(20.0),
            if chosen { dc.title } else { dc.muted },
        );
        p.text(
            rect.center() + vec2(0.0, 14.0),
            egui::Align2::CENTER_CENTER,
            &m.name,
            crate::fonts::medium(11.0),
            dc.muted,
        );
        if resp.clicked() {
            *selected = i;
        }
    }
}

pub fn page(ui: &mut egui::Ui, dc: &DialogColors) {
    ui_kit::page_header(
        ui,
        dc,
        "Screen light and colour",
        "Each screen's brightness, contrast and colour, HDR, and test patterns to judge them. Changes show while you move the slider and stay after VANTA is closed.",
    );
    let shared = Arc::clone(state());
    let mut st = shared.lock_safe();
    load(&mut st);
    if st.monitors.is_none()
        || st
            .read_at
            .is_some_and(|t| t.elapsed() > Duration::from_secs(20))
    {
        refresh(&mut st);
    }
    let Some(list) = st.monitors.clone() else {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new(tr("Asking the screens…")).color(dc.muted));
        });
        ui.ctx().request_repaint_after(Duration::from_millis(200));
        return;
    };
    if list.is_empty() {
        ui.label(egui::RichText::new(tr("No screen answered.")).color(dc.muted));
        return;
    }
    if st.selected >= list.len() {
        st.selected = 0;
    }
    let mut selected = st.selected;
    screen_picker(ui, dc, &list, &mut selected);
    st.selected = selected;
    let m = list[selected].clone();
    ui.add_space(10.0);

    // ── Light (DDC/CI) ───────────────────────────────────────────────
    section(
        ui,
        dc,
        "Screen light",
        "Sent to the screen itself (DDC/CI): it keeps them even without VANTA. If nothing moves, turn on DDC/CI in the screen's own menu.",
        |ui| {
            ui.add_space(10.0);
            for (title, now, is_brightness) in [
                ("Brightness", m.brightness, true),
                ("Contrast", m.contrast, false),
            ] {
                match now {
                    Some((min, cur, max)) if max > min => {
                        let mut v = cur as f32;
                        let (changed, _) = slider_row(
                            ui,
                            dc,
                            title,
                            &format!("{}", v.round()),
                            &mut v,
                            min as f32..=max as f32,
                        );
                        if changed {
                            let v = v.round() as u32;
                            if let Some(ms) = st.monitors.as_mut() {
                                let slot = if is_brightness {
                                    &mut ms[selected].brightness
                                } else {
                                    &mut ms[selected].contrast
                                };
                                *slot = Some((min, v, max));
                            }
                            st.ddc_pending = Some((m.hmonitor, is_brightness, v));
                        }
                    }
                    _ => {
                        ui_kit::row(ui, |ui| {
                            ui.label(
                                egui::RichText::new(tr(title))
                                    .font(crate::fonts::medium(13.5))
                                    .color(dc.title),
                            );
                            ui.with_layout(ui_kit::end_layout(), |ui| {
                                ui.label(
                                    egui::RichText::new(tr("This screen doesn't answer"))
                                        .size(12.0)
                                        .color(dc.muted),
                                );
                            });
                        });
                        ui.add_space(8.0);
                    }
                }
            }
            ui.add_space(4.0);
        },
    );
    // DDC/CI writes, one at a time.
    if !st.ddc_busy {
        if let Some((hmon, brightness, v)) = st.ddc_pending.take() {
            st.ddc_busy = true;
            let shared = Arc::clone(state());
            std::thread::spawn(move || {
                if brightness {
                    let _ = dcx::set_brightness(hmon, v);
                } else {
                    let _ = dcx::set_contrast(hmon, v);
                }
                shared.lock_safe().ddc_busy = false;
            });
        }
    }
    if st.ddc_busy || st.ddc_pending.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(60));
    }

    // ── Colour (calibration curve) ───────────────────────────────────
    let key = m.monitor_id.clone();
    let mut adj = st.adjust.get(&key).copied().unwrap_or_default();
    let before = adj;
    let mut released = false;
    section(
        ui,
        dc,
        "Colour",
        "Applied by the graphics card for this screen only, and kept by Windows in a colour profile it loads at every sign-in.",
        |ui| {
            ui.add_space(10.0);
            let pct = |v: f32| format!("{:.0} %", v * 100.0);
            let mut rows: [(&str, &mut f32, std::ops::RangeInclusive<f32>, String); 5] = [
                ("Red", &mut adj.red, 0.5..=1.5, String::new()),
                ("Green", &mut adj.green, 0.5..=1.5, String::new()),
                ("Blue", &mut adj.blue, 0.5..=1.5, String::new()),
                ("Gamma", &mut adj.gamma, 0.6..=1.6, String::new()),
                ("Black level", &mut adj.black, -0.2..=0.2, String::new()),
            ];
            for (i, (title, v, range, shown)) in rows.iter_mut().enumerate() {
                *shown = match i {
                    3 => format!("{:.2}", **v),
                    4 => {
                        let n = (**v * 100.0).round();
                        if n == 0.0 {
                            "0".into()
                        } else {
                            format!("{n:+.0}")
                        }
                    }
                    _ => pct(**v),
                };
                let (_, done) = slider_row(ui, dc, title, shown, v, range.clone());
                released |= done;
            }
            ui_kit::row(ui, |ui| {
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if crate::theme::dialog_btn_secondary(ui, tr("Back to plain"), dc).clicked() {
                        adj = ColorAdjust::default();
                        released = true;
                    }
                });
            });
            ui.add_space(8.0);
        },
    );
    if adj != before {
        st.adjust.insert(key.clone(), adj);
        // On the screen at once, while the slider moves.
        let _ = dcx::apply_ramp(&m.device, &adj.ramp());
        st.unsaved = Some((key.clone(), Instant::now()));
    }
    // Kept (profile written) when the hand lets go, or a moment after.
    let due = st
        .unsaved
        .as_ref()
        .is_some_and(|(_, at)| released || at.elapsed() > Duration::from_millis(900));
    if due {
        if let Some((id, _)) = st.unsaved.take() {
            let adj = st.adjust.get(&id).copied().unwrap_or_default();
            save(&st.adjust);
            let shared = Arc::clone(state());
            std::thread::spawn(move || {
                let r = dcx::keep(&id, &adj);
                if let Err(e) = r {
                    shared.lock_safe().message = Some((e, false, Instant::now()));
                }
            });
        }
    } else if st.unsaved.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(150));
    }

    // ── HDR ──────────────────────────────────────────────────────────
    if let Some(hdr) = m.hdr.filter(|h| h.supported) {
        ui_kit::group(
            ui,
            dc,
            Some("HDR"),
            Some("Windows' own HDR switch for this screen. Colour changes above don't apply while HDR is on."),
            |g| {
                g.row("HDR on this screen", None, |ui| {
                    let mut on = hdr.on;
                    if ui_kit::toggle(ui, dc, &mut on).changed() {
                        let shared = Arc::clone(state());
                        std::thread::spawn(move || {
                            let ok = dcx::set_hdr(&hdr, on);
                            let mut st = shared.lock_safe();
                            if !ok {
                                st.message = Some((
                                    tr("Windows didn't change HDR on this screen").to_owned(),
                                    false,
                                    Instant::now(),
                                ));
                            }
                            st.read_at = None;
                            st.monitors = None;
                        });
                    }
                });
            },
        );
    }

    // ── Test patterns ────────────────────────────────────────────────
    section(
        ui,
        dc,
        "Test patterns",
        "Full screen on this screen. Click or press → for the next one, Esc to close.",
        |ui| {
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for (i, name) in PATTERNS.iter().enumerate() {
                    if ui_kit::chip(ui, dc, tr(name), false).clicked() {
                        st.test = Some((selected, i));
                    }
                }
            });
            ui.add_space(10.0);
        },
    );
    if let Some((msg, good, at)) = st.message.clone() {
        if at.elapsed() < Duration::from_secs(6) {
            ui.label(egui::RichText::new(msg).size(12.0).color(if good {
                ui_kit::C_GOOD
            } else {
                ui_kit::C_BAD
            }));
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    // The test window, while open.
    if let Some((screen, pattern)) = st.test {
        let rect = list
            .get(screen)
            .map(|m| m.rect)
            .unwrap_or([0, 0, 1920, 1080]);
        drop(st);
        test_window(ui.ctx(), rect, pattern);
    }
}

/// The full-screen test pattern on the chosen screen.
fn test_window(ctx: &egui::Context, rect: [i32; 4], pattern: usize) {
    let ppp = ctx.native_pixels_per_point().unwrap_or(1.0);
    let pos = pos2(rect[0] as f32 / ppp, rect[1] as f32 / ppp);
    let size = vec2(
        (rect[2] - rect[0]) as f32 / ppp,
        (rect[3] - rect[1]) as f32 / ppp,
    );
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("vanta-test-pattern"),
        egui::ViewportBuilder::default()
            .with_title("VANTA test pattern")
            .with_position(pos)
            .with_inner_size(size)
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false),
        |ctx, _| {
            let (next, close) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowRight)
                        || i.key_pressed(egui::Key::Space)
                        || i.pointer.primary_clicked(),
                    i.key_pressed(egui::Key::Escape) || i.viewport().close_requested(),
                )
            });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(Color32::BLACK))
                .show(ctx, |ui| {
                    paint_pattern(ui, ui.max_rect(), pattern);
                });
            let mut st = state().lock_safe();
            if close {
                st.test = None;
            } else if next {
                if let Some((s, p)) = st.test {
                    st.test = Some((s, (p + 1) % PATTERNS.len()));
                }
            }
        },
    );
}

fn grey(v: u8) -> Color32 {
    Color32::from_rgb(v, v, v)
}

fn paint_pattern(ui: &mut egui::Ui, r: Rect, pattern: usize) {
    let p = ui.painter();
    let label = |p: &egui::Painter, text: &str, color: Color32| {
        p.text(
            pos2(r.center().x, r.bottom() - 40.0),
            egui::Align2::CENTER_CENTER,
            tr(text),
            crate::fonts::medium(15.0),
            color,
        );
    };
    match pattern {
        // Black level: squares just above black; the more you can tell
        // apart from the background, the better the black level.
        0 => {
            p.rect_filled(r, 0.0, Color32::BLACK);
            steps(
                p,
                r,
                (0..16).map(|i| (i * 2) as u8).collect(),
                Color32::from_gray(90),
            );
            label(
                p,
                "Black level: you should just make out the second square",
                Color32::from_gray(110),
            );
        }
        // White level: squares just under white.
        1 => {
            p.rect_filled(r, 0.0, Color32::WHITE);
            steps(
                p,
                r,
                (0..16).map(|i| (255 - 30 + i * 2) as u8).collect(),
                Color32::from_gray(140),
            );
            label(
                p,
                "White level: every square should still stand apart",
                Color32::from_gray(90),
            );
        }
        // Gamma: fine black-and-white lines average to the middle grey; at
        // gamma 2.2 the centre patch melts into them seen from a step back.
        2 => {
            let ppp = ui.ctx().pixels_per_point();
            let line = 1.0 / ppp;
            let mut y = r.top();
            let mut on = false;
            while y < r.bottom() {
                if on {
                    p.rect_filled(
                        Rect::from_min_max(pos2(r.left(), y), pos2(r.right(), y + line)),
                        0.0,
                        Color32::WHITE,
                    );
                }
                on = !on;
                y += line;
            }
            let patch =
                Rect::from_center_size(r.center(), vec2(r.width() * 0.22, r.height() * 0.3));
            p.rect_filled(patch, 0.0, grey(186));
            label(
                p,
                "Gamma: from a step back, the middle should melt into the lines",
                Color32::from_gray(200),
            );
        }
        // Grey balance: a ramp that should stay neutral all the way.
        3 => {
            let n = 32;
            let w = r.width() / n as f32;
            for i in 0..n {
                let v = (i * 255 / (n - 1)) as u8;
                p.rect_filled(
                    Rect::from_min_size(
                        pos2(r.left() + i as f32 * w, r.top()),
                        vec2(w + 1.0, r.height()),
                    ),
                    0.0,
                    grey(v),
                );
            }
            label(
                p,
                "Grey balance: no band should look tinted",
                Color32::from_rgb(255, 80, 80),
            );
        }
        // Colours: saturated bars and their ramps.
        _ => {
            let bars = [
                Color32::WHITE,
                Color32::from_rgb(255, 255, 0),
                Color32::from_rgb(0, 255, 255),
                Color32::from_rgb(0, 255, 0),
                Color32::from_rgb(255, 0, 255),
                Color32::from_rgb(255, 0, 0),
                Color32::from_rgb(0, 0, 255),
            ];
            let top = Rect::from_min_max(r.min, pos2(r.right(), r.top() + r.height() * 0.55));
            let w = top.width() / bars.len() as f32;
            for (i, c) in bars.iter().enumerate() {
                p.rect_filled(
                    Rect::from_min_size(
                        pos2(top.left() + i as f32 * w, top.top()),
                        vec2(w + 1.0, top.height()),
                    ),
                    0.0,
                    *c,
                );
            }
            let rows = [(255, 0, 0), (0, 255, 0), (0, 0, 255)];
            let h = (r.bottom() - top.bottom() - 80.0) / 3.0;
            for (k, (cr, cg, cb)) in rows.iter().enumerate() {
                let y = top.bottom() + 10.0 + k as f32 * h;
                let n = 64;
                let sw = r.width() / n as f32;
                for i in 0..n {
                    let t = i as f32 / (n - 1) as f32;
                    let c = Color32::from_rgb(
                        (*cr as f32 * t) as u8,
                        (*cg as f32 * t) as u8,
                        (*cb as f32 * t) as u8,
                    );
                    p.rect_filled(
                        Rect::from_min_size(
                            pos2(r.left() + i as f32 * sw, y),
                            vec2(sw + 1.0, h - 6.0),
                        ),
                        0.0,
                        c,
                    );
                }
            }
            label(
                p,
                "Colours: each ramp should climb smoothly with no steps",
                Color32::from_gray(200),
            );
        }
    }
    p.text(
        pos2(r.center().x, r.bottom() - 16.0),
        egui::Align2::CENTER_CENTER,
        tr("Click or → for the next · Esc to close"),
        crate::fonts::medium(11.5),
        Color32::from_gray(128),
    );
}

/// A row of squares in `values` across the middle, numbered.
fn steps(p: &egui::Painter, r: Rect, values: Vec<u8>, text: Color32) {
    let n = values.len();
    let gap = 10.0;
    let side = ((r.width() - 120.0) / n as f32 - gap).min(110.0);
    let total = n as f32 * (side + gap) - gap;
    let x0 = r.center().x - total / 2.0;
    for (i, v) in values.iter().enumerate() {
        let sq = Rect::from_min_size(
            pos2(x0 + i as f32 * (side + gap), r.center().y - side / 2.0),
            vec2(side, side),
        );
        p.rect_filled(sq, 4.0, grey(*v));
        p.text(
            pos2(sq.center().x, sq.bottom() + 16.0),
            egui::Align2::CENTER_CENTER,
            v.to_string(),
            crate::fonts::medium(11.0),
            text,
        );
    }
}
