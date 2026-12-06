//! "Add a Store app": the apps installed from the Store, in a sheet. One
//! click puts a shortcut to an app on the desktop, where it takes looks
//! like the rest. Nothing is read until the sheet is opened.

use crate::desktop_icons::App;
use crate::i18n::tr;
use crate::store_apps::{self, Packaged};
use crate::theme::{self, DialogColors};
use crate::windows::apps_editor::{self, SHEET_W, UV};
use crate::windows::ui_kit::{self, Icon};
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Sense, Stroke};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

const PAD: f32 = 20.0;
const ROW_H: f32 = 56.0;
/// Pixels a row's icon is made at (drawn at 36 points).
const ICON: u32 = 72;

enum Msg {
    List(Vec<Packaged>),
    Icon(usize, image::RgbaImage),
    End,
}

pub struct Store {
    /// Set once the sheet should slide away.
    pub closing: bool,
    rx: mpsc::Receiver<Msg>,
    /// Tells the reading to stop (the sheet was closed).
    stop: Arc<AtomicBool>,
    /// `None` until Windows has answered.
    rows: Option<Vec<Packaged>>,
    finished: bool,
    query: String,
    /// The apps given a shortcut while the sheet is open.
    added: Vec<String>,
    /// The app Windows refused a shortcut for.
    refused: Option<String>,
    textures: HashMap<usize, egui::TextureHandle>,
}

impl Drop for Store {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Opens the sheet and starts reading the Store apps and their icons.
pub fn start(ctx: &egui::Context) -> Store {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (stop2, ctx2) = (stop.clone(), ctx.clone());
    let _ = std::thread::Builder::new()
        .name("store-apps".into())
        .spawn(move || {
            let apps = store_apps::list();
            let _ = tx.send(Msg::List(apps.clone()));
            ctx2.request_repaint();
            for (i, app) in apps.iter().enumerate() {
                if stop2.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(icon) = store_apps::icon(&app.id) {
                    let small = image::imageops::resize(
                        &icon,
                        ICON,
                        ICON,
                        image::imageops::FilterType::Triangle,
                    );
                    if tx.send(Msg::Icon(i, small)).is_err() {
                        return;
                    }
                    ctx2.request_repaint();
                }
            }
            let _ = tx.send(Msg::End);
            ctx2.request_repaint();
        });
    Store {
        closing: false,
        rx,
        stop,
        rows: None,
        finished: false,
        query: String::new(),
        added: Vec::new(),
        refused: None,
        textures: HashMap::new(),
    }
}

/// Whether `name` holds every word of `query` (no matter the case).
fn matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| name.contains(w))
}

/// The sheet. `t` is how far it is in; `pane` the part of the window it
/// lies over. True when a shortcut was put on the desktop (the page reads
/// the apps again).
pub fn show(
    ctx: &egui::Context,
    dc: &DialogColors,
    s: &mut Store,
    apps: &[App],
    pane: Rect,
    t: f32,
) -> bool {
    while let Ok(msg) = s.rx.try_recv() {
        match msg {
            Msg::List(rows) => s.rows = Some(rows),
            Msg::Icon(i, img) => {
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    img.as_raw(),
                );
                let tex =
                    ctx.load_texture(format!("store-app:{i}"), ci, egui::TextureOptions::LINEAR);
                s.textures.insert(i, tex);
            }
            Msg::End => s.finished = true,
        }
    }
    let (mut close, mut added) = (false, false);
    apps_editor::sheet_area(ctx, dc, "apps-store", pane, t, &mut close, |ui| {
        added = sheet(ui, dc, s, apps);
    });
    s.closing |= close;
    added
}

fn sheet(ui: &mut egui::Ui, dc: &DialogColors, s: &mut Store, apps: &[App]) -> bool {
    let w = SHEET_W - PAD * 2.0;
    let full = ui.max_rect();
    let foot_h = 64.0;
    let body = Rect::from_min_max(full.min, pos2(full.max.x, full.max.y - foot_h));
    let foot = Rect::from_min_max(pos2(full.min.x, full.max.y - foot_h), full.max);
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body.shrink2(vec2(PAD, 0.0)))
            .layout(ui_kit::text_layout()),
    );
    let ui_b = &mut body_ui;
    ui_b.add_space(16.0);
    ui_kit::row(ui_b, |ui| {
        ui.label(
            egui::RichText::new(tr("Store apps"))
                .font(crate::fonts::medium(17.0))
                .color(dc.title),
        );
        ui.with_layout(ui_kit::end_layout(), |ui| {
            if ui_kit::icon_button(ui, dc, Icon::Close, tr("Close")).clicked() {
                s.closing = true;
            }
        });
    });
    ui_b.add_space(6.0);
    let note = |ui: &mut egui::Ui, text: &str| {
        ui.add(egui::Label::new(egui::RichText::new(text).size(12.5).color(dc.muted)).wrap());
    };
    note(
        ui_b,
        tr("A Store app is not a file on the desktop. Add it and VANTA puts a shortcut to it there, which takes looks like your other apps."),
    );
    ui_b.add_space(4.0);
    note(
        ui_b,
        tr("Its tile in the Start menu and its button on the taskbar keep the app's own icon: Windows does not let those be changed."),
    );
    ui_b.add_space(12.0);
    egui::Frame::new()
        .fill(dc.inset)
        .stroke(Stroke::new(1.0, dc.card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui_b, |ui| {
            ui.set_width(w - 26.0);
            ui.add(
                egui::TextEdit::singleline(&mut s.query)
                    .frame(egui::Frame::NONE)
                    .hint_text(tr("Search your Store apps"))
                    .text_color(dc.text)
                    .desired_width(f32::INFINITY),
            );
        });
    ui_b.add_space(10.0);

    let mut did_add = false;
    let Some(rows) = s.rows.clone() else {
        ui_kit::row(ui_b, |ui| {
            ui.spinner();
            ui.label(
                egui::RichText::new(tr("Reading your apps…"))
                    .size(12.5)
                    .color(dc.muted),
            );
        });
        return footer(ui, dc, s, foot, false);
    };
    let shown: Vec<usize> = (0..rows.len())
        .filter(|&i| matches(&rows[i].name, &s.query))
        .collect();
    if rows.is_empty() {
        note(ui_b, tr("No Store apps were found on this PC."));
    } else if shown.is_empty() {
        note(ui_b, tr("No Store app has that name."));
    }
    if let Some(name) = &s.refused {
        note(
            ui_b,
            &crate::i18n::trf("Windows did not let a shortcut to {} be made.", &[name]),
        );
        ui_b.add_space(6.0);
    }
    let rtl = ui_kit::rtl();
    egui::ScrollArea::vertical()
        .id_salt("apps-store-body")
        .auto_shrink([false, false])
        .show(ui_b, |ui| {
            ui.set_width(w);
            for (n, &i) in shown.iter().enumerate() {
                let app = &rows[i];
                let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let p = ui.painter().clone();
                if n > 0 {
                    p.line_segment(
                        [rect.left_top(), rect.right_top()],
                        Stroke::new(1.0, dc.card_border),
                    );
                }
                let side = |d: f32| {
                    if rtl {
                        rect.right() - d
                    } else {
                        rect.left() + d
                    }
                };
                let spot =
                    Rect::from_center_size(pos2(side(18.0), rect.center().y), vec2(36.0, 36.0));
                match s.textures.get(&i) {
                    Some(tex) => {
                        p.image(tex.id(), spot, UV, Color32::WHITE);
                    }
                    None => {
                        p.rect_filled(spot.shrink(2.0), CornerRadius::same(9), dc.inner);
                    }
                }
                let file = store_apps::file_name(&app.name);
                let there = s.added.contains(&app.id)
                    || apps.iter().any(|a| {
                        !a.on_taskbar && !a.on_start && a.name.eq_ignore_ascii_case(&file)
                    });
                let font = crate::fonts::medium(13.5);
                let room = w - 52.0 - 118.0;
                let mut name = app.name.clone();
                while name.chars().count() > 3
                    && p.layout_no_wrap(name.clone(), font.clone(), dc.title)
                        .size()
                        .x
                        > room
                {
                    name = name
                        .chars()
                        .take(name.chars().count().saturating_sub(2))
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                        + "…";
                }
                p.text(
                    pos2(side(48.0), rect.center().y),
                    if rtl {
                        egui::Align2::RIGHT_CENTER
                    } else {
                        egui::Align2::LEFT_CENTER
                    },
                    name,
                    font,
                    dc.title,
                );
                let far = if rtl {
                    Rect::from_min_size(pos2(rect.left(), rect.top()), vec2(112.0, ROW_H))
                } else {
                    Rect::from_min_size(pos2(rect.right() - 112.0, rect.top()), vec2(112.0, ROW_H))
                };
                if there {
                    p.text(
                        pos2(
                            if rtl {
                                far.left() + 2.0
                            } else {
                                far.right() - 2.0
                            },
                            rect.center().y,
                        ),
                        if rtl {
                            egui::Align2::LEFT_CENTER
                        } else {
                            egui::Align2::RIGHT_CENTER
                        },
                        tr("On the desktop"),
                        egui::FontId::proportional(12.5),
                        dc.muted,
                    );
                } else {
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("store-add", i))
                            .max_rect(far.shrink2(vec2(0.0, 12.0)))
                            .layout(ui_kit::end_layout()),
                    );
                    if theme::dialog_btn_secondary(&mut child, tr("Add"), dc).clicked() {
                        match store_apps::add(app) {
                            Some(_) => {
                                s.added.push(app.id.clone());
                                s.refused = None;
                                did_add = true;
                            }
                            None => s.refused = Some(app.name.clone()),
                        }
                    }
                }
            }
            ui.add_space(12.0);
        });
    footer(ui, dc, s, foot, did_add)
}

fn footer(ui: &mut egui::Ui, dc: &DialogColors, s: &mut Store, foot: Rect, added: bool) -> bool {
    ui.painter().line_segment(
        [foot.left_top(), foot.right_top()],
        Stroke::new(1.0, dc.card_border),
    );
    let mut foot_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(foot.shrink2(vec2(PAD, 14.0)))
            .layout(ui_kit::row_layout()),
    );
    foot_ui.with_layout(ui_kit::end_layout(), |ui| {
        if theme::dialog_btn_primary(ui, tr("Done")).clicked() {
            s.closing = true;
        }
    });
    added
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn the_search_takes_words_in_any_order_and_case() {
        assert!(matches("Microsoft Store", ""));
        assert!(matches("Microsoft Store", "store"));
        assert!(matches("Microsoft Store", "STORE micro"));
        assert!(!matches("Microsoft Store", "xbox"));
        assert!(!matches("Microsoft Store", "store xbox"));
    }
}
