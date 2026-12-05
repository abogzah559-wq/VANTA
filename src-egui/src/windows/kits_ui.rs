//! Kits in Aesthetics: a card for each, with the taskbar theme's own
//! picture and the kit's clock on it; a click puts the kit on.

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
const CARD_H: f32 = 132.0;
const PICTURE_H: f32 = 76.0;
const GAP: f32 = 12.0;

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
    let theme = crate::shell_mods::TASKBAR_THEMES
        .iter()
        .find(|(id, _)| *id == kit.theme)
        .map_or("Windows", |(_, name)| name);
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
    let per_row = if width >= 660.0 { 3 } else { 2 };
    let card_w = ((width - GAP * (per_row as f32 - 1.0)) / per_row as f32).floor();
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
            ui.allocate_exact_size(vec2(ui.available_width(), CARD_H), egui::Sense::hover());
        for (i, (kit, own)) in row.iter().enumerate() {
            let offset = 16.0 + i as f32 * (card_w + GAP);
            let x = if rtl {
                strip.right() - offset - card_w
            } else {
                strip.left() + offset
            };
            let rect = Rect::from_min_size(pos2(x, strip.top()), vec2(card_w, CARD_H));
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
            // The taskbar theme's own picture, with the kit's clock on it.
            let picture = Rect::from_min_size(rect.min, vec2(card_w, PICTURE_H)).shrink(6.0);
            p.rect_filled(picture, 8.0, Color32::from_rgb(20, 20, 24));
            if let Some(t) = super::previews::texture(ui.ctx(), &format!("theme-{}", kit.theme)) {
                let size = t.size_vec2();
                // Filled edge to edge, the middle kept.
                let (img, frame) = (size.x / size.y.max(1.0), picture.width() / picture.height());
                let uv = if img > frame {
                    let w = frame / img;
                    Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
                } else {
                    let h = img / frame;
                    Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
                };
                egui::Image::new(&t)
                    .uv(uv)
                    .corner_radius(8)
                    .paint_at(ui, picture);
            }
            if kit.clock_on {
                if let Some((t, _)) = super::clock_ui::clock_picture_in(
                    ui.ctx(),
                    &format!("kit-{}-{own}", kit.name),
                    &kit.clock,
                ) {
                    let size = t.size_vec2() / ui.ctx().pixels_per_point();
                    let k = ((picture.width() - 16.0) / size.x)
                        .min((picture.height() - 8.0) / size.y)
                        .min(1.0);
                    // A soft dark plate keeps the clock readable on any
                    // theme's picture.
                    // At the end of the taskbar the clock lives at.
                    let shown = size * k;
                    let x = if rtl {
                        picture.left() + 10.0
                    } else {
                        picture.right() - 10.0 - shown.x
                    };
                    let at =
                        Rect::from_min_size(pos2(x, picture.center().y - shown.y / 2.0), shown);
                    p.rect_filled(
                        at.expand2(vec2(4.0, 0.0)),
                        10.0,
                        Color32::from_black_alpha(150),
                    );
                    p.with_clip_rect(picture).image(
                        t.id(),
                        at,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            }
            let (tx, align) = if rtl {
                (rect.right() - 14.0, egui::Align2::RIGHT_CENTER)
            } else {
                (rect.left() + 14.0, egui::Align2::LEFT_CENTER)
            };
            p.text(
                pos2(tx, rect.top() + PICTURE_H + 16.0),
                align,
                tr(&kit.name),
                crate::fonts::medium(14.0),
                dc.title,
            );
            p.text(
                pos2(tx, rect.top() + PICTURE_H + 37.0),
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
                let c = pos2(far, rect.top() + PICTURE_H + 26.0);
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
                    crate::shell_mods::preview(Some(&crate::shell_mods::Mods {
                        taskbar_theme: kit.theme.clone(),
                        ..crate::shell_mods::load()
                    }));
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
            ui.add_space(10.0);
            let note = if kits::busy() {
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
