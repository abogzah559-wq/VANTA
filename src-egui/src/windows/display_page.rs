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
    /// The guided calibration, while it runs.
    wizard: Option<Wizard>,
    /// Each screen's last calibration (read from its file once).
    outcomes: Option<crate::screen_results::Outcomes>,
}

/// One step of the guided calibration: what it shows and what its slider
/// moves.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// The screen's own brightness (DDC/CI), judged on near-black squares.
    Brightness,
    /// The screen's own contrast (DDC/CI), judged on near-white squares.
    Contrast,
    /// The darkest shades, through the colour curve.
    Black,
    /// The middle tones, through the colour curve.
    Gamma,
    /// Warm or cool whites.
    Warmth,
    /// Green or magenta whites.
    Tint,
    /// HDR: the darkest black the screen shows.
    HdrBlack,
    /// HDR: the brightest a small area gets.
    HdrPeak,
    /// HDR: the brightest the whole screen gets.
    HdrFull,
    /// HDR: how saturated colours look.
    HdrSaturation,
    /// Before and after; keep or not.
    Done,
}

impl Step {
    fn title(self) -> &'static str {
        match self {
            Step::Brightness => "Brightness",
            Step::Contrast => "Contrast",
            Step::Black => "Black level",
            Step::Gamma => "Gamma",
            Step::Warmth => "Warmth",
            Step::Tint => "Tint",
            Step::HdrBlack => "Darkest black",
            Step::HdrPeak => "Peak brightness",
            Step::HdrFull => "Full-screen brightness",
            Step::HdrSaturation => "Colour saturation",
            Step::Done => "Done",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Step::Brightness => "Lower it until every square still shows, the first one only just.",
            Step::Contrast => "Raise it until every square still shows against the white, the first one only just.",
            Step::Black => "Move it until every square shows, the first one only just.",
            Step::Gamma => "From a step back, move it until the patch marked 2.2 melts into the lines around it.",
            Step::Warmth => "Move it until the greys look neutral: neither blue nor orange.",
            Step::Tint => "Move it until the greys look neutral: neither green nor pink.",
            Step::HdrBlack => "Raise it until the squares just appear out of the black, then lower it until they are gone again.",
            Step::HdrPeak => "Raise it until the pattern in the middle can no longer be seen.",
            Step::HdrFull => "Raise it until the pattern in the middle can no longer be seen.",
            Step::HdrSaturation => "Move it until the colours look rich but natural, not glowing.",
            Step::Done => "Compare before and after. Keep it, and it stays on this screen at every sign-in.",
        }
    }
}

/// The guided calibration of one screen.
struct Wizard {
    rect: [i32; 4],
    device: String,
    /// The name the screen gives itself, for the outcome kept at the end.
    name: String,
    monitor_id: String,
    hmonitor: isize,
    steps: Vec<Step>,
    at: usize,
    /// The colour curve as it was, and as it is being set.
    start: ColorAdjust,
    adj: ColorAdjust,
    warmth: f32,
    tint: f32,
    /// The screen's own brightness and contrast: (min, now, max), and as
    /// they were.
    brightness: Option<(u32, u32, u32)>,
    contrast: Option<(u32, u32, u32)>,
    start_ddc: (Option<u32>, Option<u32>),
    /// Showing how it was (the "before" of the last step).
    before: bool,
    /// HDR is on: the HDR steps, and their answers (nits, saturation).
    hdr: Option<dcx::Hdr>,
    hdr_black: f32,
    hdr_peak: f32,
    hdr_full: f32,
    hdr_saturation: f32,
    hdr_window: Option<crate::hdr_cal::Window>,
}

impl Wizard {
    fn new(m: &Monitor, start: ColorAdjust) -> Self {
        let mut steps = Vec::new();
        let hdr = m.hdr.filter(|h| h.supported && h.on);
        if hdr.is_some() {
            // In HDR the colour curve doesn't apply: the HDR tests instead.
            steps.extend([
                Step::HdrBlack,
                Step::HdrPeak,
                Step::HdrFull,
                Step::HdrSaturation,
                Step::Done,
            ]);
        } else {
            if m.brightness.is_some_and(|(a, _, b)| b > a) {
                steps.push(Step::Brightness);
            }
            if m.contrast.is_some_and(|(a, _, b)| b > a) {
                steps.push(Step::Contrast);
            }
            steps.extend([
                Step::Black,
                Step::Gamma,
                Step::Warmth,
                Step::Tint,
                Step::Done,
            ]);
        }
        // Warmth and tint as they come out of the saved gains.
        let warmth = ((start.red - start.blue) / 0.3).clamp(-1.0, 1.0);
        let tint = ((1.0 - start.green) / 0.15).clamp(-1.0, 1.0);
        Self {
            rect: m.rect,
            device: m.device.clone(),
            name: m.name.clone(),
            monitor_id: m.monitor_id.clone(),
            hmonitor: m.hmonitor,
            steps,
            at: 0,
            start,
            adj: start,
            warmth,
            tint,
            brightness: m.brightness,
            contrast: m.contrast,
            start_ddc: (m.brightness.map(|b| b.1), m.contrast.map(|c| c.1)),
            before: false,
            hdr,
            hdr_black: 0.1,
            hdr_peak: 600.0,
            hdr_full: 400.0,
            hdr_saturation: 1.0,
            hdr_window: None,
        }
    }

    fn step(&self) -> Step {
        self.steps[self.at.min(self.steps.len() - 1)]
    }

    /// The gains from warmth and tint.
    fn colour(&mut self) {
        self.adj.red = 1.0 + 0.15 * self.warmth;
        self.adj.blue = 1.0 - 0.15 * self.warmth;
        self.adj.green = 1.0 - 0.15 * self.tint;
    }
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
        let _ = tzt_core::settings::write_whole(
            f,
            serde_json::to_string_pretty(adjust).unwrap_or_default(),
        );
    }
}

/// The screen's settings as they are now.
fn setting_now(st: &State, m: &Monitor) -> crate::screen_results::Setting {
    crate::screen_results::Setting {
        colour: st.adjust.get(&m.monitor_id).copied().unwrap_or_default(),
        brightness: m.brightness.map(|b| b.1),
        contrast: m.contrast.map(|c| c.1),
    }
}

/// Puts a kept setting on the screen: the colour at once (and kept a
/// moment later, like a slider let go), the screen's own brightness and
/// contrast over DDC/CI.
fn put(st: &mut State, m: &Monitor, s: &crate::screen_results::Setting) {
    st.adjust.insert(m.monitor_id.clone(), s.colour);
    let _ = dcx::apply_ramp(&m.device, &s.colour.ramp());
    st.unsaved = Some((m.monitor_id.clone(), Instant::now()));
    let brightness = s
        .brightness
        .filter(|b| m.brightness.is_some_and(|n| n.1 != *b));
    let contrast = s.contrast.filter(|c| m.contrast.is_some_and(|n| n.1 != *c));
    // What the page shows follows at once; the screen takes a moment.
    if let Some(list) = st.monitors.as_mut() {
        for shown in list.iter_mut().filter(|x| x.monitor_id == m.monitor_id) {
            if let (Some(b), Some(n)) = (brightness, shown.brightness.as_mut()) {
                n.1 = b;
            }
            if let (Some(c), Some(n)) = (contrast, shown.contrast.as_mut()) {
                n.1 = c;
            }
        }
    }
    let h = m.hmonitor;
    if brightness.is_some() || contrast.is_some() {
        std::thread::spawn(move || {
            if let Some(b) = brightness {
                let _ = dcx::set_brightness(h, b);
            }
            if let Some(c) = contrast {
                let _ = dcx::set_contrast(h, c);
            }
        });
    }
}

/// Forgets the saved adjustments (the reset of everything).
pub fn forget_all() {
    let mut st = state().lock_safe();
    st.adjust.clear();
    st.unsaved = None;
    st.outcomes = Some(Default::default());
    crate::screen_results::forget_all();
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

    // Debug builds: `TZT_RIG_CALIBRATE=<step>` opens the calibration at that
    // step, for screenshots.
    if cfg!(debug_assertions) {
        if let Some(at) = std::env::var("TZT_RIG_CALIBRATE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let start = st.adjust.get(&m.monitor_id).copied().unwrap_or_default();
                let mut w = Wizard::new(&m, start);
                w.at = at.min(w.steps.len() - 1);
                st.wizard = Some(w);
            });
        }
    }
    // Debug builds: `TZT_RIG_RESULT=after|before` presses that side of the
    // last calibration once the page shows; `after` makes one up (a little
    // more gamma) for a screen that has none.
    if cfg!(debug_assertions) {
        if let Ok(side) = std::env::var("TZT_RIG_RESULT") {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                let now = setting_now(&st, &m);
                let all = st.outcomes.get_or_insert_with(crate::screen_results::load);
                if side == "after" && !all.contains_key(&m.monitor_id) {
                    let mut after = now;
                    after.colour.gamma += 0.08;
                    all.insert(
                        m.monitor_id.clone(),
                        crate::screen_results::Outcome {
                            name: m.name.clone(),
                            date: crate::screen_results::today(),
                            before: now,
                            after,
                        },
                    );
                    crate::screen_results::save(all);
                }
                if let Some(o) = all.get(&m.monitor_id).cloned() {
                    put(
                        &mut st,
                        &m,
                        if side == "after" { &o.after } else { &o.before },
                    );
                }
            });
        }
    }
    // ── Guided calibration ───────────────────────────────────────────
    ui_kit::group(
        ui,
        dc,
        Some("Calibrate this screen"),
        Some("A few full-screen tests, one at a time: move each slider until the picture looks right, and the screen is set from your answers. HDR screens get their own tests."),
        |g| {
            g.row("Start the tests", Some("Takes about a minute"), |ui| {
                if crate::theme::dialog_btn_primary(ui, tr("Start")).clicked() {
                    let start = st.adjust.get(&m.monitor_id).copied().unwrap_or_default();
                    st.wizard = Some(Wizard::new(&m, start));
                }
            });
            // This screen's last calibration: before and after, one press
            // apart. (An HDR calibration is a profile of its own.)
            let outcome = st
                .outcomes
                .get_or_insert_with(crate::screen_results::load)
                .get(&m.monitor_id)
                .cloned();
            if let Some(o) = outcome.filter(|o| o.before != o.after) {
                let now = setting_now(&st, &m);
                let on = crate::screen_results::showing(&o, &now);
                let mut pick = on;
                let sub = format!("{} · {}", o.name, o.date);
                g.row("Last calibration", Some(&sub), |ui| {
                    ui_kit::segmented(
                        ui,
                        dc,
                        &mut pick,
                        &[(Some(false), "Before"), (Some(true), "After")],
                    );
                });
                if pick != on {
                    if let Some(after) = pick {
                        put(&mut st, &m, if after { &o.after } else { &o.before });
                    }
                }
            }
        },
    );
    ui.add_space(14.0);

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

    // The guided calibration, while it runs.
    if st.wizard.is_some() {
        drop(st);
        wizard_window(ui.ctx());
        return;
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
    let gap = 4.0;
    let side = ((r.width() * 0.8) / n as f32 - gap).min(64.0);
    let total = n as f32 * (side + gap) - gap;
    let x0 = r.center().x - total / 2.0;
    for (i, v) in values.iter().enumerate() {
        let sq = Rect::from_min_size(
            pos2(x0 + i as f32 * (side + gap), r.center().y - side / 2.0),
            vec2(side, side),
        );
        p.rect_filled(sq, 0.0, grey(*v));
        let label = if *v > 128 { 255 - *v } else { *v };
        p.text(
            pos2(sq.center().x, sq.bottom() + 16.0),
            egui::Align2::CENTER_CENTER,
            label.to_string(),
            crate::fonts::medium(11.0),
            text,
        );
    }
}

/// The guided calibration on the chosen screen: the test picture (drawn
/// here, or for HDR by its own HDR window), and a card with the step's
/// slider.
fn wizard_window(ctx: &egui::Context) {
    let Some((rect, hdr)) = state()
        .lock_safe()
        .wizard
        .as_ref()
        .map(|w| (w.rect, w.hdr.is_some()))
    else {
        return;
    };
    let ppp = ctx.native_pixels_per_point().unwrap_or(1.0);
    let full_pos = pos2(rect[0] as f32 / ppp, rect[1] as f32 / ppp);
    let full_size = vec2(
        (rect[2] - rect[0]) as f32 / ppp,
        (rect[3] - rect[1]) as f32 / ppp,
    );
    // HDR: this window is only the card, over the HDR picture.
    let (pos, size) = if hdr {
        let card = card_rect(Rect::from_min_size(full_pos, full_size));
        (card.min - vec2(16.0, 16.0), card.size() + vec2(32.0, 32.0))
    } else {
        (full_pos, full_size)
    };
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("vanta-calibration"),
        egui::ViewportBuilder::default()
            .with_title("VANTA calibration")
            .with_position(pos)
            .with_inner_size(size)
            .with_decorations(false)
            .with_always_on_top()
            .with_transparent(hdr)
            .with_taskbar(false),
        |ctx, _| {
            let shared = Arc::clone(state());
            let mut st = shared.lock_safe();
            let Some(mut w) = st.wizard.take() else {
                return;
            };
            let mut finish: Option<bool> = None; // Some(keep)
            if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.viewport().close_requested()) {
                finish = Some(false);
            }
            let step = w.step();
            if w.hdr.is_some() {
                let pic = match step {
                    Step::HdrBlack => crate::hdr_cal::Picture {
                        mode: 0,
                        nits: w.hdr_black,
                        saturation: 1.0,
                    },
                    Step::HdrPeak => crate::hdr_cal::Picture {
                        mode: 1,
                        nits: w.hdr_peak,
                        saturation: 1.0,
                    },
                    Step::HdrFull => crate::hdr_cal::Picture {
                        mode: 2,
                        nits: w.hdr_full,
                        saturation: 1.0,
                    },
                    _ => crate::hdr_cal::Picture {
                        mode: 3,
                        nits: 0.0,
                        saturation: if w.before && step == Step::Done {
                            1.0
                        } else {
                            w.hdr_saturation
                        },
                    },
                };
                match &w.hdr_window {
                    Some(win) => *win.picture.lock_safe() = pic,
                    None => w.hdr_window = Some(crate::hdr_cal::open(w.rect, pic)),
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let card = ui.max_rect().shrink(16.0);
                        card_ui(ui, card, &mut w, &mut finish);
                    });
                keep_on_top(ctx);
            } else {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(Color32::BLACK))
                    .show(ctx, |ui| {
                        let r = ui.max_rect();
                        let up = r.translate(vec2(0.0, -r.height() * 0.12));
                        match step {
                            // Lagom's black level: twenty squares, 1 to 20
                            // above black, each numbered.
                            Step::Brightness | Step::Black => {
                                ui.painter().rect_filled(r, 0.0, Color32::BLACK);
                                steps(
                                    ui.painter(),
                                    up,
                                    (1..=20).collect(),
                                    Color32::from_gray(110),
                                );
                            }
                            // Lagom's white saturation: twenty squares, 20 to
                            // 1 below white.
                            Step::Contrast => {
                                ui.painter().rect_filled(r, 0.0, Color32::WHITE);
                                steps(
                                    ui.painter(),
                                    up,
                                    (235..=254).collect(),
                                    Color32::from_gray(120),
                                );
                            }
                            Step::Gamma => paint_gamma(ui, r),
                            _ => paint_greys(ui, r),
                        }
                        let card = card_rect(r);
                        card_ui_on(ui, card, Some(r), &mut w, &mut finish);
                    });
                // Live: the curve on the graphics card.
                let shown = if w.before && step == Step::Done {
                    w.start
                } else {
                    w.adj
                };
                if Some(shown) != LAST_RAMP.lock_safe().replace(shown) {
                    let _ = dcx::apply_ramp(&w.device, &shown.ramp());
                }
            }
            match finish {
                Some(keep) => {
                    w.hdr_window = None;
                    *LAST_RAMP.lock_safe() = None;
                    if keep && w.hdr.is_some() {
                        if let Some(hdr) = w.hdr {
                            let (id, black, peak, sat) = (
                                w.monitor_id.clone(),
                                f64::from(w.hdr_black),
                                f64::from(w.hdr_peak),
                                f64::from(w.hdr_saturation),
                            );
                            let shared2 = Arc::clone(&shared);
                            std::thread::spawn(move || {
                                let r = crate::hdr_cal::keep(&hdr, &id, black, peak, sat);
                                shared2.lock_safe().message = Some(match r {
                                    Ok(()) => (
                                        tr("Calibrated: the HDR profile is on this screen.")
                                            .to_owned(),
                                        true,
                                        Instant::now(),
                                    ),
                                    Err(e) => (e, false, Instant::now()),
                                });
                            });
                        }
                    } else if keep {
                        // The outcome, by the screen's name: before and after.
                        use crate::screen_results::{Outcome, Setting};
                        let outcome = Outcome {
                            name: w.name.clone(),
                            date: crate::screen_results::today(),
                            before: Setting {
                                colour: w.start,
                                brightness: w.start_ddc.0,
                                contrast: w.start_ddc.1,
                            },
                            after: Setting {
                                colour: w.adj,
                                brightness: w.brightness.map(|b| b.1),
                                contrast: w.contrast.map(|c| c.1),
                            },
                        };
                        let all = st.outcomes.get_or_insert_with(crate::screen_results::load);
                        all.insert(w.monitor_id.clone(), outcome);
                        crate::screen_results::save(all);
                        st.adjust.insert(w.monitor_id.clone(), w.adj);
                        save(&st.adjust);
                        let id = w.monitor_id.clone();
                        let adj = w.adj;
                        let shared2 = Arc::clone(&shared);
                        std::thread::spawn(move || {
                            if let Err(e) = dcx::keep(&id, &adj) {
                                shared2.lock_safe().message = Some((e, false, Instant::now()));
                            }
                        });
                        st.message = Some((
                            tr("Calibrated: kept on this screen.").to_owned(),
                            true,
                            Instant::now(),
                        ));
                    } else if w.hdr.is_none() {
                        // Back as it was: curve, brightness and contrast.
                        let _ = dcx::apply_ramp(&w.device, &w.start.ramp());
                        let (b, c, h) = (w.start_ddc.0, w.start_ddc.1, w.hmonitor);
                        std::thread::spawn(move || {
                            if let Some(b) = b {
                                let _ = dcx::set_brightness(h, b);
                            }
                            if let Some(c) = c {
                                let _ = dcx::set_contrast(h, c);
                            }
                        });
                    }
                    // The page reads the screens again (brightness moved).
                    st.monitors = None;
                    st.read_at = None;
                }
                None => st.wizard = Some(w),
            }
        },
    );
}

/// The curve last put on the screen by the calibration (applied only when
/// it changes).
static LAST_RAMP: Mutex<Option<ColorAdjust>> = Mutex::new(None);

fn card_rect(r: Rect) -> Rect {
    let w = (r.width() * 0.42).clamp(460.0, 640.0);
    Rect::from_center_size(pos2(r.center().x, r.bottom() - 150.0), vec2(w, 220.0))
}

/// Keeps the card above the HDR picture (both stay on top; the card must be
/// the higher one).
fn keep_on_top(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        let hwnd = crate::win_opacity::find_hwnd("VANTA calibration");
        crate::win_opacity::raise_topmost(hwnd);
    }
    ctx.request_repaint_after(Duration::from_millis(500));
}

/// The step's card: title, what to look for, the slider, back and next.
fn card_ui(ui: &mut egui::Ui, card: Rect, w: &mut Wizard, finish: &mut Option<bool>) {
    card_ui_on(ui, card, None, w, finish);
}

/// The step's controls. On a full screen (`screen`), laid out the way the
/// Windows HDR Calibration app does it: the title and what to look for at
/// the top corner, the slider under the picture, back and next at the
/// bottom corner, no card behind.
fn card_ui_on(
    ui: &mut egui::Ui,
    card: Rect,
    screen: Option<Rect>,
    w: &mut Wizard,
    finish: &mut Option<bool>,
) {
    if let Some(full) = screen {
        let p = ui.painter().clone();
        let step = w.step();
        let light = matches!(step, Step::Contrast);
        let (fg, sub) = if light {
            (Color32::from_gray(20), Color32::from_gray(80))
        } else {
            (Color32::from_rgb(240, 241, 245), Color32::from_gray(160))
        };
        let rtl = crate::windows::ui_kit::rtl();
        let (x, align) = if rtl {
            (full.right() - 64.0, egui::Align2::RIGHT_TOP)
        } else {
            (full.left() + 64.0, egui::Align2::LEFT_TOP)
        };
        p.text(
            pos2(x, full.top() + 112.0),
            align,
            format!("{} / {}", w.at + 1, w.steps.len()),
            crate::fonts::medium(13.0),
            sub,
        );
        p.text(
            pos2(x, full.top() + 136.0),
            align,
            tr(step.title()),
            crate::fonts::heading(30.0),
            fg,
        );
        let hint = p.layout(
            tr(step.hint()).to_owned(),
            egui::FontId::proportional(15.0),
            sub,
            (full.width() * 0.4).max(360.0),
        );
        let hx = if rtl { x - hint.size().x } else { x };
        p.galley(pos2(hx, full.top() + 182.0), hint, sub);
        // The slider and the buttons, without a card.
        let strip = Rect::from_center_size(
            pos2(full.center().x, full.bottom() - 150.0),
            vec2((full.width() * 0.42).clamp(460.0, 720.0), 180.0),
        );
        let _ = sub;
        card_controls_at(ui, strip, strip.top() + 40.0, w, finish, fg, light);
        return;
    }
    let p = ui.painter().clone();
    for k in 1..=8 {
        let k = k as f32;
        p.rect_filled(
            card.expand(k * 1.5).translate(vec2(0.0, 3.0)),
            20.0 + k,
            Color32::from_black_alpha((34.0 / k) as u8),
        );
    }
    p.rect_filled(
        card,
        20.0,
        Color32::from_rgba_premultiplied(24, 24, 28, 248),
    );
    p.rect_stroke(
        card,
        20.0,
        Stroke::new(1.0, Color32::from_rgb(58, 58, 66)),
        egui::StrokeKind::Inside,
    );
    let step = w.step();
    let inner = card.shrink2(vec2(26.0, 20.0));
    // Step dots.
    let n = w.steps.len();
    for i in 0..n {
        let c = pos2(
            inner.center().x + (i as f32 - (n - 1) as f32 / 2.0) * 14.0,
            inner.top() + 4.0,
        );
        let on = i == w.at;
        p.circle_filled(
            c,
            if on { 4.0 } else { 3.0 },
            if on {
                Color32::from_rgb(236, 238, 244)
            } else {
                Color32::from_gray(80)
            },
        );
    }
    p.text(
        pos2(inner.center().x, inner.top() + 30.0),
        egui::Align2::CENTER_CENTER,
        tr(step.title()),
        crate::fonts::medium(19.0),
        Color32::from_rgb(240, 241, 245),
    );
    let hint = p.layout(
        tr(step.hint()).to_owned(),
        egui::FontId::proportional(13.0),
        Color32::from_gray(165),
        inner.width(),
    );
    let hint_h = hint.size().y;
    p.galley(
        pos2(inner.center().x - hint.size().x / 2.0, inner.top() + 50.0),
        hint,
        Color32::from_gray(165),
    );
    let slider_y = inner.top() + 62.0 + hint_h + 18.0;
    card_controls_at(
        ui,
        inner,
        slider_y,
        w,
        finish,
        Color32::from_rgb(214, 218, 228),
        false,
    );
}

/// The slider (or before / after) and back / next, in `inner`, the slider's
/// line at `slider_y`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn card_controls_at(
    ui: &mut egui::Ui,
    inner: Rect,
    slider_y: f32,
    w: &mut Wizard,
    finish: &mut Option<bool>,
    fg: Color32,
    light: bool,
) {
    let p = ui.painter().clone();
    let step = w.step();
    let track_bg = if light {
        Color32::from_gray(200)
    } else {
        Color32::from_gray(64)
    };
    let knob = if light { fg } else { Color32::WHITE };
    let track = Rect::from_min_size(
        pos2(inner.left() + 10.0, slider_y - 12.0),
        vec2(inner.width() - 20.0, 24.0),
    );
    // The value the slider moves, as 0…1.
    let (mut t, label) = match step {
        Step::Brightness | Step::Contrast => {
            let v = if step == Step::Brightness {
                w.brightness
            } else {
                w.contrast
            };
            let (a, now, b) = v.unwrap_or((0, 50, 100));
            (
                now.saturating_sub(a) as f32 / b.saturating_sub(a).max(1) as f32,
                format!("{now}"),
            )
        }
        Step::Black => (
            (w.adj.black + 0.15) / 0.3,
            format!("{:+.0}", w.adj.black * 100.0),
        ),
        Step::Gamma => ((w.adj.gamma - 0.7) / 0.7, format!("{:.2}", w.adj.gamma)),
        Step::Warmth => ((w.warmth + 1.0) / 2.0, format!("{:+.0}", w.warmth * 100.0)),
        Step::Tint => ((w.tint + 1.0) / 2.0, format!("{:+.0}", w.tint * 100.0)),
        Step::HdrBlack => (w.hdr_black / 0.5, format!("{:.3} nits", w.hdr_black)),
        Step::HdrPeak => (
            (w.hdr_peak - 100.0) / 1900.0,
            format!("{:.0} nits", w.hdr_peak),
        ),
        Step::HdrFull => (
            (w.hdr_full - 100.0) / 1900.0,
            format!("{:.0} nits", w.hdr_full),
        ),
        Step::HdrSaturation => (
            w.hdr_saturation - 0.5,
            format!("{:.0} %", w.hdr_saturation * 100.0),
        ),
        Step::Done => (0.0, String::new()),
    };
    t = t.clamp(0.0, 1.0);
    if step != Step::Done {
        let id = ui.scope_id().with(("cal", w.at));
        let resp = ui.interact(track, id, egui::Sense::click_and_drag());
        if let Some(pos) = resp.interact_pointer_pos() {
            if resp.dragged() || resp.clicked() {
                t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                apply_t(w, step, t);
            }
        }
        // Arrow keys for fine steps.
        let nudge = ui.ctx().input(|i| {
            if i.key_pressed(egui::Key::ArrowLeft) {
                -1.0
            } else if i.key_pressed(egui::Key::ArrowRight) {
                1.0
            } else {
                0.0
            }
        });
        if nudge != 0.0 {
            let unit = match step {
                Step::Brightness | Step::Contrast => {
                    let v = if step == Step::Brightness {
                        w.brightness
                    } else {
                        w.contrast
                    };
                    let (a, _, b) = v.unwrap_or((0, 50, 100));
                    1.0 / b.saturating_sub(a).max(1) as f32
                }
                _ => 0.01,
            };
            t = (t + nudge * unit).clamp(0.0, 1.0);
            apply_t(w, step, t);
        }
        let line = Rect::from_center_size(track.center(), vec2(track.width(), 4.0));
        p.rect_filled(line, 2.0, track_bg);
        p.rect_filled(
            Rect::from_min_max(
                line.min,
                pos2(line.left() + line.width() * t, line.bottom()),
            ),
            2.0,
            fg,
        );
        p.circle_filled(
            pos2(line.left() + line.width() * t, line.center().y),
            if resp.hovered() || resp.dragged() {
                9.0
            } else {
                8.0
            },
            knob,
        );
        p.text(
            pos2(track.right(), track.top() - 6.0),
            egui::Align2::RIGHT_BOTTOM,
            label,
            crate::fonts::medium(12.0),
            Color32::from_gray(170),
        );
    } else {
        // Before / after.
        let half = Rect::from_center_size(track.center(), vec2(220.0, 30.0));
        let left = Rect::from_min_max(half.min, pos2(half.center().x, half.bottom()));
        let right = Rect::from_min_max(pos2(half.center().x, half.top()), half.max);
        p.rect_filled(half, 15.0, Color32::from_gray(40));
        let on = if w.before { left } else { right };
        p.rect_filled(on.shrink(2.0), 13.0, Color32::from_gray(80));
        for (r, text, before) in [(left, "Before", true), (right, "After", false)] {
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                tr(text),
                crate::fonts::medium(12.5),
                Color32::WHITE,
            );
            if ui
                .interact(r, ui.scope_id().with(("ba", before)), egui::Sense::click())
                .clicked()
            {
                w.before = before;
            }
        }
    }
    // Back (or cancel) and next (or keep).
    let by = inner.bottom() - 16.0;
    let btn = |r: Rect, text: &str, primary: bool, hover: bool| {
        let fill = match (primary, hover) {
            (true, true) => Color32::from_rgb(250, 250, 252),
            (true, false) => Color32::from_rgb(232, 234, 240),
            (false, true) => Color32::from_gray(58),
            (false, false) => Color32::from_gray(44),
        };
        p.rect_filled(r, 16.0, fill);
        p.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            tr(text),
            crate::fonts::medium(13.0),
            if primary {
                Color32::from_rgb(20, 20, 24)
            } else {
                Color32::WHITE
            },
        );
    };
    let next_r = Rect::from_center_size(pos2(inner.right() - 70.0, by), vec2(130.0, 34.0));
    let back_r = Rect::from_center_size(pos2(inner.left() + 70.0, by), vec2(130.0, 34.0));
    let last = step == Step::Done;
    let nr = ui.interact(next_r, ui.scope_id().with("next"), egui::Sense::click());
    btn(
        next_r,
        if last { "Keep" } else { "Next" },
        true,
        nr.hovered(),
    );
    if nr.clicked() || ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
        if last {
            *finish = Some(true);
        } else {
            w.at += 1;
        }
    }
    let br = ui.interact(back_r, ui.scope_id().with("back"), egui::Sense::click());
    btn(
        back_r,
        if w.at == 0 { "Cancel" } else { "Back" },
        false,
        br.hovered(),
    );
    if br.clicked() {
        if w.at == 0 {
            *finish = Some(false);
        } else {
            w.at -= 1;
            w.before = false;
        }
    }
}

/// Moves the step's value to `t` (0…1).
fn apply_t(w: &mut Wizard, step: Step, t: f32) {
    match step {
        Step::Brightness | Step::Contrast => {
            let slot = if step == Step::Brightness {
                &mut w.brightness
            } else {
                &mut w.contrast
            };
            if let Some((a, now, b)) = slot.as_mut() {
                let v = (*a as f32 + t * b.saturating_sub(*a) as f32).round() as u32;
                if v != *now {
                    *now = v;
                    // DDC/CI is slow: the latest value wins, one at a time.
                    *DDC_NEXT.lock_safe() = Some((w.hmonitor, step == Step::Brightness, v));
                    ddc_worker();
                }
            }
        }
        Step::Black => w.adj.black = -0.15 + 0.3 * t,
        Step::Gamma => w.adj.gamma = 0.7 + 0.7 * t,
        Step::Warmth => {
            w.warmth = t * 2.0 - 1.0;
            w.colour();
        }
        Step::Tint => {
            w.tint = t * 2.0 - 1.0;
            w.colour();
        }
        Step::HdrBlack => w.hdr_black = 0.5 * t,
        Step::HdrPeak => w.hdr_peak = 100.0 + 1900.0 * t,
        Step::HdrFull => w.hdr_full = 100.0 + 1900.0 * t,
        Step::HdrSaturation => w.hdr_saturation = 0.5 + t,
        Step::Done => {}
    }
}

/// The next brightness or contrast for the screen: (monitor, brightness?,
/// value).
static DDC_NEXT: Mutex<Option<(isize, bool, u32)>> = Mutex::new(None);

/// One thread sends the latest brightness or contrast, then the next.
fn ddc_worker() {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            let next = DDC_NEXT.lock_safe().take();
            let Some((h, brightness, v)) = next else {
                break;
            };
            if brightness {
                let _ = dcx::set_brightness(h, v);
            } else {
                let _ = dcx::set_contrast(h, v);
            }
        }
        BUSY.store(false, std::sync::atomic::Ordering::Release);
    });
}

/// Lagom's gamma chart: a field of fine black and white lines (50 % light)
/// with solid patches, each the grey that matches it at one gamma; the
/// screen's gamma is where a patch melts into the lines.
fn paint_gamma(ui: &mut egui::Ui, r: Rect) {
    let p = ui.painter();
    let ppp = ui.ctx().pixels_per_point();
    let line = 1.0 / ppp;
    let gammas = [1.6f32, 1.8, 2.0, 2.2, 2.4, 2.6, 2.8];
    let area = Rect::from_center_size(
        r.center() - vec2(0.0, r.height() * 0.12),
        vec2((r.width() * 0.7).min(1100.0), r.height() * 0.34),
    );
    let mut y = area.top();
    let mut on = false;
    while y < area.bottom() {
        p.rect_filled(
            Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), y + line)),
            0.0,
            if on { Color32::WHITE } else { Color32::BLACK },
        );
        on = !on;
        y += line;
    }
    let n = gammas.len() as f32;
    let cell = area.width() / n;
    for (i, g) in gammas.iter().enumerate() {
        let v = (255.0 * 0.5f32.powf(1.0 / g)).round() as u8;
        let c = pos2(area.left() + cell * (i as f32 + 0.5), area.center().y);
        let patch = Rect::from_center_size(c, vec2(cell * 0.5, area.height() * 0.5));
        p.rect_filled(patch, 0.0, grey(v));
        p.text(
            pos2(c.x, area.bottom() + 22.0),
            egui::Align2::CENTER_CENTER,
            format!("{g:.1}"),
            crate::fonts::medium(14.0),
            if (*g - 2.2).abs() < 0.01 {
                Color32::WHITE
            } else {
                Color32::from_gray(130)
            },
        );
    }
}

/// Neutral greys, dark to light, to judge the white balance on.
fn paint_greys(ui: &mut egui::Ui, r: Rect) {
    let p = ui.painter();
    p.rect_filled(r, 0.0, grey(18));
    let area = Rect::from_center_size(
        r.center() - vec2(0.0, r.height() * 0.12),
        vec2(r.width() * 0.6, r.height() * 0.42),
    );
    let n = 9;
    let w = area.width() / n as f32;
    for i in 0..n {
        let v = 40 + i * 215 / (n - 1);
        p.rect_filled(
            Rect::from_min_size(
                pos2(area.left() + i as f32 * w, area.top()),
                vec2(w + 1.0, area.height()),
            ),
            0.0,
            grey(v as u8),
        );
    }
}
