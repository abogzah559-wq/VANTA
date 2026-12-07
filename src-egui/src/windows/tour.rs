//! The welcome tour: a few short screens the first time VANTA is opened
//! on a PC (pick a look, pick a colour, the keys worth knowing, done). It
//! shows in the app's window in place of the pages, can be skipped at any
//! step, and can be seen again from General. Every screen fills the
//! window: a heading, something live to look at, and the same foot.

use super::control::Page;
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

/// Where the last screen can lead: a page, what it is called and what is there.
const STARTS: &[(Page, &str, &str)] = &[
    (
        Page::Overlay,
        "Performance overlay",
        "Numbers over your games",
    ),
    (
        Page::Capture,
        "Capture",
        "Clips, recordings and screenshots",
    ),
    (
        Page::Aesthetics,
        "Aesthetics",
        "The taskbar, the desktop and Windows",
    ),
];

/// The foot's height: Skip, Back and Next stay there on every screen.
const FOOT: f32 = 64.0;

/// Draws the tour over the whole window. A page comes back when the last
/// screen sent the user to one.
pub fn show(ui: &mut egui::Ui, dc: &DialogColors) -> Option<Page> {
    let all = steps(crate::tweaks::is_windows_11());
    let at = (*AT.lock_safe())?;
    let at = at.min(all.len() - 1);
    let step = all[at];
    let last = at + 1 == all.len();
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
    let full = ui.max_rect();
    let w = full.width().min(820.0);
    let col = egui::Rect::from_min_size(
        pos2((full.center().x - w / 2.0).round(), full.top()),
        vec2(w, full.height()),
    );
    let foot = egui::Rect::from_min_max(pos2(col.left(), col.bottom() - FOOT), col.max);
    let body = egui::Rect::from_min_max(col.min, pos2(col.right(), foot.top()));
    let mut go = None;

    // Each screen fades in and rises into place.
    let t = ui_kit::motion::entered(ui.ctx(), egui::Id::unique("tour_in"), at as u64);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.set_opacity(t);
        ui.add_space(14.0 + (1.0 - t) * ui_kit::motion::RISE);
        dots(ui, dc, at, all.len());
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(tr(title))
                    .font(crate::fonts::medium(26.0))
                    .color(dc.title),
            );
            ui.add_space(6.0);
            ui.label(RichText::new(tr(sub)).size(13.5).color(dc.muted));
        });
        ui.add_space(20.0);
        // A screen shorter than the window sits a little above its middle
        // (its height is known from the frame before).
        let room = ui.available_height();
        let height_id = egui::Id::unique("tour_height").with(at);
        let known: f32 = ui.ctx().data(|d| d.get_temp(height_id)).unwrap_or(room);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Room at the sides for the scroll bar, the same on both.
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .show(ui, |ui| {
                        ui.add_space(((room - known) * 0.38).max(0.0));
                        let top = ui.cursor().top();
                        match step {
                            Step::Look => super::kits_ui::cards(ui, dc),
                            Step::Colour => {
                                super::accent_ui::group(ui, dc);
                                ui.add_space(16.0);
                                colour_preview(ui, dc);
                            }
                            Step::Keys => keys(ui, dc),
                            Step::Done => {
                                tray_picture(ui, dc);
                                ui.add_space(20.0);
                                go = starts(ui, dc);
                            }
                        }
                        ui.add_space(12.0);
                        let height = ui.cursor().top() - top;
                        ui.ctx().data_mut(|d| d.insert_temp(height_id, height));
                    });
            });
    });

    // The foot: Skip at the reading side, Back and Next at the other.
    ui.painter().line_segment(
        [foot.left_top(), foot.right_top()],
        egui::Stroke::new(1.0, dc.card_border),
    );
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(foot.shrink2(vec2(14.0, 0.0))),
        |ui| {
            ui.add_space((FOOT - 28.0) / 2.0);
            ui_kit::row(ui, |ui| {
                if !last && crate::theme::dialog_btn_text(ui, tr("Skip"), dc).clicked() {
                    finish();
                }
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    let next = if last { "Done" } else { "Next" };
                    if crate::theme::dialog_btn_primary(ui, tr(next)).clicked() || enter {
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
        },
    );
    if go.is_some() {
        finish();
    }
    go
}

/// The keys screen: what each does, and its keys as caps.
fn keys(ui: &mut egui::Ui, dc: &DialogColors) {
    let keys = crate::hotkey::current();
    ui_kit::group(ui, dc, None, None, |g| {
        for (action, what) in KEYS {
            let chord = keys.get(*action).map(|c| c.to_string());
            g.row(what, None, |ui| match &chord {
                Some(chord) => caps(ui, dc, chord),
                None => {
                    ui.label(RichText::new(tr("Off")).size(12.5).color(dc.muted));
                }
            });
        }
    });
}

/// A shortcut as key caps, always read left to right (Ctrl, Alt, M).
fn caps(ui: &mut egui::Ui, dc: &DialogColors, chord: &str) {
    let font = egui::FontId::proportional(12.0);
    let parts: Vec<_> = chord
        .split('+')
        .map(|p| {
            ui.painter()
                .layout_no_wrap(p.trim().to_owned(), font.clone(), dc.title)
        })
        .collect();
    let (pad, gap, h) = (9.0, 5.0, 24.0);
    let width: f32 = parts
        .iter()
        .map(|g| (g.size().x + pad * 2.0).max(h))
        .sum::<f32>()
        + gap * (parts.len().saturating_sub(1)) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let mut x = rect.left();
    for g in parts {
        let w = (g.size().x + pad * 2.0).max(h);
        let cap = egui::Rect::from_min_size(pos2(x, rect.top()), vec2(w, h));
        ui.painter().rect_filled(cap, 6.0, dc.inset);
        ui.painter().rect_stroke(
            cap,
            6.0,
            egui::Stroke::new(1.0, dc.card_border),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(
            pos2(
                cap.center().x - g.size().x / 2.0,
                cap.center().y - g.size().y / 2.0,
            ),
            g,
            dc.title,
        );
        x += w + gap;
    }
}

/// The accent colour as Windows wears it: a small window with a chosen
/// row, a switch, a button and a link, over a taskbar with a running app.
/// It follows the colour chosen above as soon as Windows has taken it.
fn colour_preview(ui: &mut egui::Ui, dc: &DialogColors) {
    let [r, g, b] = crate::accent::showing();
    let ease = |salt: &str, v: u8| {
        ui.ctx().animate_value_with_time(
            egui::Id::unique("tour_accent").with(salt),
            f32::from(v),
            ui_kit::motion::SMOOTH,
        ) as u8
    };
    let accent = egui::Color32::from_rgb(ease("r", r), ease("g", g), ease("b", b));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 232.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12.0, dc.card);
    p.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0, dc.card_border),
        egui::StrokeKind::Inside,
    );
    let bar = |x: f32, y: f32, w: f32, c: egui::Color32| {
        p.rect_filled(egui::Rect::from_min_size(pos2(x, y), vec2(w, 6.0)), 3.0, c);
    };
    let faint = dc.muted.gamma_multiply(0.45);

    // The window.
    let win = egui::Rect::from_center_size(
        pos2(rect.center().x, rect.top() + 96.0),
        vec2((rect.width() - 80.0).min(520.0), 148.0),
    );
    p.rect_filled(win, 10.0, dc.inner);
    p.rect_stroke(
        win,
        10.0,
        egui::Stroke::new(1.0, dc.card_border),
        egui::StrokeKind::Inside,
    );
    bar(win.left() + 16.0, win.top() + 14.0, 90.0, dc.muted);
    // A list: the second row is the chosen one.
    let list_w = win.width() * 0.42;
    for i in 0..3 {
        let row = egui::Rect::from_min_size(
            pos2(win.left() + 12.0, win.top() + 36.0 + i as f32 * 32.0),
            vec2(list_w, 26.0),
        );
        if i == 1 {
            p.rect_filled(row, 6.0, accent.gamma_multiply(0.22));
            p.rect_filled(
                egui::Rect::from_min_size(row.left_center() - vec2(0.0, 7.0), vec2(3.0, 14.0)),
                1.5,
                accent,
            );
        }
        bar(
            row.left() + 14.0,
            row.center().y - 3.0,
            list_w * (0.5 + 0.12 * i as f32),
            if i == 1 { dc.title } else { faint },
        );
    }
    // Beside it: a switch that is on, a link and a button.
    let side = win.left() + 12.0 + list_w + 28.0;
    bar(side, win.top() + 46.0, 110.0, faint);
    let sw =
        egui::Rect::from_min_size(pos2(win.right() - 58.0, win.top() + 38.0), vec2(40.0, 22.0));
    p.rect_filled(sw, 11.0, accent);
    p.circle_filled(
        pos2(sw.right() - 11.0, sw.center().y),
        8.0,
        egui::Color32::WHITE,
    );
    bar(side, win.top() + 80.0, 150.0, faint);
    bar(side, win.top() + 96.0, 64.0, accent);
    let btn = egui::Rect::from_min_size(
        pos2(win.right() - 108.0, win.bottom() - 40.0),
        vec2(92.0, 26.0),
    );
    p.rect_filled(btn, 7.0, accent);
    bar(
        btn.center().x - 22.0,
        btn.center().y - 3.0,
        44.0,
        egui::Color32::WHITE,
    );

    // The taskbar: a few apps, the one running underlined.
    let task = egui::Rect::from_min_max(
        pos2(rect.left() + 1.0, rect.bottom() - 38.0),
        pos2(rect.right() - 1.0, rect.bottom() - 1.0),
    );
    p.rect_filled(
        task,
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: 11,
            se: 11,
        },
        dc.inset,
    );
    for i in 0..5 {
        let c = pos2(
            rect.center().x + (i as f32 - 2.0) * 34.0,
            task.center().y - 1.0,
        );
        let icon = egui::Rect::from_center_size(c, vec2(20.0, 20.0));
        p.rect_filled(icon, 5.0, if i == 0 { accent } else { faint });
        if i == 2 {
            p.rect_filled(
                egui::Rect::from_center_size(pos2(c.x, task.bottom() - 4.0), vec2(14.0, 3.0)),
                1.5,
                accent,
            );
        }
    }
}

/// Where VANTA lives: the end of a taskbar with its icon lit beside the clock.
fn tray_picture(ui: &mut egui::Ui, dc: &DialogColors) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12.0, dc.card);
    p.rect_stroke(
        rect,
        12.0,
        egui::Stroke::new(1.0, dc.card_border),
        egui::StrokeKind::Inside,
    );
    let task = egui::Rect::from_center_size(
        rect.center(),
        vec2(360.0_f32.min(rect.width() - 40.0), 48.0),
    );
    p.rect_filled(task, 12.0, dc.inset);
    p.rect_stroke(
        task,
        12.0,
        egui::Stroke::new(1.0, dc.card_border),
        egui::StrokeKind::Inside,
    );
    let y = task.center().y;
    let faint = dc.muted.gamma_multiply(0.5);
    // The little arrow that opens the hidden icons.
    let a = pos2(task.left() + 28.0, y);
    let stroke = egui::Stroke::new(1.6, dc.muted);
    p.line_segment([a + vec2(-5.0, 2.5), a + vec2(0.0, -2.5)], stroke);
    p.line_segment([a + vec2(0.0, -2.5), a + vec2(5.0, 2.5)], stroke);
    for i in 0..3 {
        p.circle_filled(pos2(task.left() + 62.0 + i as f32 * 30.0, y), 8.0, faint);
    }
    // VANTA's own, ringed so the eye lands on it.
    let me = pos2(task.left() + 62.0 + 3.0 * 30.0 + 8.0, y);
    let pulse = (ui.input(|i| i.time) * 2.2).sin() as f32 * 0.5 + 0.5;
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(50));
    p.circle_stroke(
        me,
        17.0 + pulse * 3.0,
        egui::Stroke::new(1.5, dc.toggle_on.gamma_multiply(0.55 - pulse * 0.4)),
    );
    p.circle_filled(me, 12.0, dc.toggle_on);
    p.text(
        me,
        egui::Align2::CENTER_CENTER,
        "V",
        crate::fonts::medium(13.0),
        egui::Color32::WHITE,
    );
    // The clock.
    p.text(
        pos2(task.right() - 22.0, y - 7.0),
        egui::Align2::RIGHT_CENTER,
        "12:30",
        egui::FontId::proportional(12.5),
        dc.title,
    );
    p.rect_filled(
        egui::Rect::from_min_size(pos2(task.right() - 70.0, y + 6.0), vec2(48.0, 5.0)),
        2.5,
        faint,
    );
}

/// Three places to begin, side by side. A click ends the tour there.
fn starts(ui: &mut egui::Ui, dc: &DialogColors) -> Option<Page> {
    ui_kit::row(ui, |ui| {
        ui.label(
            RichText::new(tr("Where to start"))
                .size(12.5)
                .color(dc.label),
        );
    });
    ui.add_space(8.0);
    let gap = 12.0;
    let count = STARTS.len() as f32;
    let w = ((ui.available_width() - gap * (count - 1.0)) / count).floor();
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::hover());
    let rtl = ui_kit::rtl();
    let mut go = None;
    for (i, (page, name, what)) in STARTS.iter().enumerate() {
        let col = if rtl { STARTS.len() - 1 - i } else { i };
        let rect = egui::Rect::from_min_size(
            pos2(strip.left() + col as f32 * (w + gap), strip.top()),
            vec2(w, strip.height()),
        );
        let resp = ui
            .interact(rect, egui::Id::unique("tour_start").with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(name)));
        let lit = ui.ctx().animate_bool_with_time(
            resp.id,
            resp.hovered() || resp.has_focus(),
            ui_kit::motion::QUICK,
        );
        ui.painter()
            .rect_filled(rect, 12.0, dc.card.lerp_to_gamma(dc.inner, lit));
        ui.painter().rect_stroke(
            rect,
            12.0,
            egui::Stroke::new(1.0, dc.card_border.lerp_to_gamma(dc.toggle_on, lit * 0.7)),
            egui::StrokeKind::Inside,
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(16.0, 16.0)))
                .layout(ui_kit::text_layout()),
        );
        child.style_mut().interaction.selectable_labels = false;
        child.label(RichText::new(tr(name)).size(14.5).strong().color(dc.title));
        child.add_space(4.0);
        child.add(egui::Label::new(RichText::new(tr(what)).size(12.5).color(dc.muted)).wrap());
        if resp.clicked() {
            go = Some(*page);
        }
    }
    go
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
