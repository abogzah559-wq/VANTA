//! Kits in Aesthetics: a large card for each, with a drawing of a desktop
//! wearing the kit (its taskbar, and its clock in the clock's own place at
//! the taskbar's end), its name and a few words on it; a click puts the kit
//! on. The user's own are saved to a file and read from one.

use super::ui_kit;
use crate::i18n::tr;
use crate::kits::{self, Kit};
use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use eframe::egui;
use egui::{pos2, vec2, Color32, Rect, Stroke};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);
const TEXT_H: f32 = 76.0;
const GAP: f32 = 12.0;
/// How wide the screen drawn on a card is, in the taskbar's own units: the
/// narrower, the larger the taskbar comes out.
const SCREEN: f32 = 660.0;

/// What the last saving or reading of a file came to, shown for a moment.
static TOLD: Mutex<Option<(Instant, &'static str)>> = Mutex::new(None);

fn tell(what: &'static str) {
    *TOLD.lock_safe() = Some((Instant::now(), what));
}

/// A file name for a kit: its name, without what a file name can't hold.
fn file_name(kit: &Kit) -> String {
    let name: String = kit
        .name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let name = name.trim();
    let name = if name.is_empty() { "kit" } else { name };
    format!("{name}.{}", kits::EXTENSION)
}

fn dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter(tr("VANTA kit"), &[kits::EXTENSION])
}

/// Asks where, and saves the kit there.
fn export(kit: Kit, ctx: egui::Context) {
    std::thread::spawn(move || {
        if let Some(to) = dialog().set_file_name(file_name(&kit)).save_file() {
            tell(match kits::export(&kit, &to) {
                Ok(()) => "Kit saved to a file.",
                Err(_) => "The file couldn't be written.",
            });
            ctx.request_repaint();
        }
    });
}

/// Asks which file, and keeps the kit in it among the user's own.
fn import(ctx: egui::Context) {
    std::thread::spawn(move || {
        if let Some(from) = dialog().pick_file() {
            tell(match kits::import(&from) {
                Some(_) => "Kit added. Click it to put it on.",
                None => "That file isn't a kit you don't have yet.",
            });
            ctx.request_repaint();
        }
    });
}

/// What is on now, read again twice a second at most (it is three files).
fn on_now() -> Kit {
    static KEPT: Mutex<Option<(Instant, Kit)>> = Mutex::new(None);
    let mut kept = KEPT.lock_safe();
    match kept.as_ref() {
        Some((at, kit)) if at.elapsed() < Duration::from_millis(500) => kit.clone(),
        _ => {
            let kit = kits::now("");
            *kept = Some((Instant::now(), kit.clone()));
            kit
        }
    }
}

/// A line saying what a kit is made of.
fn made_of(kit: &Kit) -> String {
    let theme = if kit.theme == crate::taskbar_look::CUSTOM {
        "Custom"
    } else {
        crate::shell_mods::TASKBAR_THEMES
            .iter()
            .find(|(id, _)| *id == kit.theme)
            .map_or("Windows", |(_, name)| name)
    };
    let icons = if kit.icons_auto {
        "Auto"
    } else {
        kit.icons.mode.name()
    };
    let clock = if kit.clock_on {
        kit.clock.style.name()
    } else {
        "Windows"
    };
    [theme, clock, icons]
        .map(|part| tr(part).to_owned())
        .join(" · ")
}

/// The kits, and the button that saves what is on now as one.
pub fn cards(ui: &mut egui::Ui, dc: &DialogColors) {
    let now = on_now();
    let made = kits::built_in();
    let mine = kits::mine();
    let all: Vec<(&Kit, bool)> = made
        .iter()
        .map(|k| (k, false))
        .chain(mine.iter().map(|k| (k, true)))
        .collect();
    let width = ui.available_width() - 32.0;
    let per_row = if width >= 520.0 { 2 } else { 1 };
    let card_w = ((width - GAP * (per_row as f32 - 1.0)) / per_row as f32).floor();
    let picture_h = (card_w * 0.4).round();
    let card_h = picture_h + TEXT_H;
    let mut save: Option<Kit> = None;
    let rtl = ui_kit::rtl();
    let mut put_on: Option<Kit> = None;
    // A development build can be started with a kit to put on, to look at
    // the result.
    if cfg!(debug_assertions) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Ok(name) = std::env::var("TZT_RIG_KIT") {
                put_on = all
                    .iter()
                    .find(|(k, _)| k.name == name)
                    .map(|(k, _)| (*k).clone());
            }
        });
    }
    let mut remove: Option<String> = None;
    // The kit the pointer rests on: its taskbar and clock are tried live.
    let mut over: Option<Kit> = None;
    ui.spacing_mut().item_spacing.y = GAP;
    for row in all.chunks(per_row) {
        let (strip, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), card_h), egui::Sense::hover());
        for (i, (kit, own)) in row.iter().enumerate() {
            let offset = 16.0 + i as f32 * (card_w + GAP);
            let x = if rtl {
                strip.right() - offset - card_w
            } else {
                strip.left() + offset
            };
            let rect = Rect::from_min_size(pos2(x, strip.top()), vec2(card_w, card_h));
            let id = ui.scope_id().with(("kit", &kit.name, *own));
            let resp = ui
                .interact(rect, id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = kits::same(&now, kit);
            let hover = ui
                .ctx()
                .animate_bool_with_time(id.with("hover"), resp.hovered(), 0.18);
            let ring = ui
                .ctx()
                .animate_bool_with_time(id.with("ring"), chosen, 0.18);
            let p = ui.painter().clone();
            p.rect_filled(rect, 12.0, dc.card.lerp_to_gamma(dc.inset, hover));
            // A desktop wearing the kit: its taskbar, and its clock where
            // a clock stands, so it lies on nothing else.
            let picture = Rect::from_min_size(rect.min, vec2(card_w, picture_h)).shrink(8.0);
            if ui.is_rect_visible(picture) {
                let around = dc.card.lerp_to_gamma(dc.inset, hover);
                let mut desk = super::preview_draw::Desk {
                    zoom: picture.width() / SCREEN,
                    open: super::preview_draw::Open::Nothing,
                    bar: kit.look(),
                    desktop_icons: false,
                    // Only what a kit changes: the less else on the bar, the
                    // larger it can be drawn.
                    search: 0,
                    task_view: false,
                    weather: false,
                    ..Default::default()
                };
                let clock = kit
                    .clock_on
                    .then(|| {
                        super::clock_ui::clock_picture_at_right(
                            ui.ctx(),
                            &format!("kit-{}-{own}", kit.name),
                            &kit.clock,
                        )
                    })
                    .flatten();
                if let Some((t, _)) = &clock {
                    desk.own_clock = t.size_vec2().x / ui.ctx().pixels_per_point();
                }
                let inside = p.with_clip_rect(picture.intersect(p.clip_rect()));
                super::preview_draw::scene(&inside, picture, &desk);
                if let Some((t, _)) = &clock {
                    inside.image(
                        t.id(),
                        super::preview_draw::own_clock_slot(picture, &desk),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                super::preview_draw::round_off(
                    &p,
                    picture,
                    8.0,
                    around,
                    Stroke::new(1.0, Color32::from_white_alpha(20)),
                );
            }
            let (tx, align) = if rtl {
                (rect.right() - 14.0, egui::Align2::RIGHT_CENTER)
            } else {
                (rect.left() + 14.0, egui::Align2::LEFT_CENTER)
            };
            let text_top = rect.top() + picture_h;
            p.text(
                pos2(tx, text_top + 12.0),
                align,
                tr(&kit.name),
                crate::fonts::medium(15.0),
                dc.title,
            );
            // The user's own say what they are made of; VANTA's say what
            // they are like, and what they are made of beneath.
            let about = if kit.about.is_empty() {
                tr("Saved from this PC").to_owned()
            } else {
                tr(&kit.about).to_owned()
            };
            p.text(
                pos2(tx, text_top + 34.0),
                align,
                about,
                egui::FontId::proportional(12.5),
                dc.text,
            );
            p.text(
                pos2(tx, text_top + 54.0),
                align,
                made_of(kit),
                egui::FontId::proportional(11.5),
                dc.muted,
            );
            p.rect_stroke(
                rect,
                12.0,
                Stroke::new(1.0 + ring, dc.card_border.lerp_to_gamma(ACCENT, ring)),
                egui::StrokeKind::Inside,
            );
            // The user's own kits can be forgotten.
            let mut removed = false;
            if *own {
                let far = if rtl {
                    rect.left() + 20.0
                } else {
                    rect.right() - 20.0
                };
                let c = pos2(far, text_top + 14.0);
                // Beside the cross: this kit as a file.
                let e = pos2(if rtl { c.x + 28.0 } else { c.x - 28.0 }, c.y);
                let e_resp = ui
                    .interact(
                        Rect::from_center_size(e, vec2(24.0, 24.0)),
                        id.with("export"),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr("Save this kit as a file"));
                let colour = if e_resp.hovered() { dc.title } else { dc.muted };
                if e_resp.hovered() {
                    p.circle_filled(e, 11.0, Color32::from_white_alpha(16));
                }
                let st = Stroke::new(1.5, colour);
                p.line_segment([e + vec2(0.0, 2.0), e + vec2(0.0, -5.0)], st);
                p.line_segment([e + vec2(-3.0, -2.0), e + vec2(0.0, -5.0)], st);
                p.line_segment([e + vec2(3.0, -2.0), e + vec2(0.0, -5.0)], st);
                p.line_segment([e + vec2(-5.0, 1.0), e + vec2(-5.0, 5.0)], st);
                p.line_segment([e + vec2(-5.0, 5.0), e + vec2(5.0, 5.0)], st);
                p.line_segment([e + vec2(5.0, 5.0), e + vec2(5.0, 1.0)], st);
                if e_resp.clicked() {
                    save = Some((*kit).clone());
                    removed = true;
                }
                let cross = Rect::from_center_size(c, vec2(24.0, 24.0));
                let x_resp = ui
                    .interact(cross, id.with("remove"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr("Remove this kit"));
                let colour = if x_resp.hovered() { dc.title } else { dc.muted };
                if x_resp.hovered() {
                    p.circle_filled(c, 11.0, Color32::from_white_alpha(16));
                }
                let st = Stroke::new(1.5, colour);
                p.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], st);
                p.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], st);
                if x_resp.clicked() {
                    remove = Some(kit.name.clone());
                    removed = true;
                }
            }
            if resp.hovered() && !chosen {
                over = Some((*kit).clone());
            }
            if resp.clicked() && !removed && !chosen {
                put_on = Some((*kit).clone());
            }
        }
    }
    if put_on.is_none() {
        let id = egui::Id::unique("live-kit");
        if let Some(change) = super::live_preview::settle(ui.ctx(), id, over) {
            match &change {
                Some(kit) => {
                    let tried = kits::on_mods(kit, crate::shell_mods::load());
                    crate::shell_mods::preview(Some(&tried));
                    // The clock only where it is on both now and in the
                    // kit: turning it on makes room on the taskbar, which
                    // isn't a thing to try in passing.
                    let both = kit.clock_on && now.clock_on;
                    crate::taskbar_clock::preview_show(both.then_some(&kit.clock));
                }
                None => {
                    crate::shell_mods::preview(None);
                    crate::taskbar_clock::preview_show(None);
                }
            }
        }
        crate::shell_mods::preview_alive();
        crate::taskbar_clock::preview_alive();
    }
    if let Some(name) = remove {
        kits::remove_mine(&name);
    }
    if let Some(kit) = save {
        export(kit, ui.ctx().clone());
    }
    if let Some(kit) = put_on {
        let ctx = ui.ctx().clone();
        kits::put_on(&kit, move || {
            super::apps_page::reread();
            ctx.request_repaint();
        });
    }
    ui.add_space(4.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 32.0),
        ui_kit::row_layout(),
        |ui| {
            ui.add_space(16.0);
            let known = all.iter().any(|(k, _)| kits::same(&now, k));
            let room = mine.len() < kits::MINE_MAX;
            if known || !room {
                crate::theme::dialog_btn_secondary_disabled(ui, tr("Save my kit"), dc);
            } else if crate::theme::dialog_btn_secondary(ui, tr("Save my kit"), dc).clicked() {
                kits::save_mine(tr("My kit"));
            }
            ui.add_space(8.0);
            if !room {
                crate::theme::dialog_btn_secondary_disabled(ui, tr("Import a kit…"), dc);
            } else if crate::theme::dialog_btn_secondary(ui, tr("Import a kit…"), dc).clicked() {
                import(ui.ctx().clone());
            }
            ui.add_space(10.0);
            let told = TOLD
                .lock_safe()
                .filter(|(at, _)| at.elapsed() < Duration::from_secs(5))
                .map(|(_, what)| what);
            let note = if let Some(what) = told {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
                what
            } else if kits::busy() {
                ui.ctx().request_repaint_after(Duration::from_millis(300));
                "Making the apps' icons…"
            } else if !room && !known {
                "Remove one of your kits to save another."
            } else if known {
                ""
            } else {
                "What is on now isn't one of the kits."
            };
            if !note.is_empty() {
                ui.label(egui::RichText::new(tr(note)).size(12.5).color(dc.muted));
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kits_file_is_named_after_it_safely() {
        let kit = |name: &str| Kit {
            name: name.into(),
            ..Kit::default()
        };
        assert_eq!(file_name(&kit("My kit 2")), "My kit 2.vantakit");
        assert_eq!(file_name(&kit(r"..\..\a:b*?")), "ab.vantakit");
        assert_eq!(file_name(&kit("///")), "kit.vantakit");
        assert_eq!(file_name(&kit("طقمي")), "طقمي.vantakit");
    }

    #[test]
    fn every_kit_says_what_it_is_made_of() {
        for kit in kits::built_in() {
            assert_eq!(made_of(&kit).matches('·').count(), 2, "{}", kit.name);
        }
    }
}
