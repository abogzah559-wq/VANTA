//! "Suggest for all apps": a shape from the icon library is looked up for
//! each app by its name, and the matches are laid out in a sheet to go
//! through. Nothing is chosen until the user says so, and nothing reaches
//! the desktop until "Apply".

use crate::desktop_icons::{App, Choice, Saved};
use crate::glyph_icon::{self, Glyph};
use crate::i18n::{tr, trf};
use crate::iconify::{self, Failed};
use crate::theme::{self, DialogColors};
use crate::windows::apps_editor::{self, SHEET_W, UV};
use crate::windows::ui_kit::{self, Icon};
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

const PAD: f32 = 20.0;
const ROW_H: f32 = 60.0;
/// Pixels the two icons of a row are made at (drawn at 40 points).
const ICON: u32 = 80;

enum Msg {
    /// A shape for the app with this key.
    Found(String, Glyph, String),
    /// One more app looked up.
    Step,
    Failed(Failed),
    End,
}

struct Row {
    key: String,
    glyph: Glyph,
    svg: String,
    /// The user wants this one.
    on: bool,
}

pub struct Suggest {
    /// Set once the sheet should slide away.
    pub closing: bool,
    rx: mpsc::Receiver<Msg>,
    /// Tells the lookup to stop (the sheet was closed).
    stop: Arc<AtomicBool>,
    total: usize,
    done: usize,
    finished: bool,
    failed: Option<Failed>,
    rows: Vec<Row>,
    textures: HashMap<String, egui::TextureHandle>,
}

impl Drop for Suggest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Starts looking up a shape for every app that still wears the look for
/// all (an app the user already dressed is left alone).
pub fn start(apps: &[App], saved: &Saved, ctx: &egui::Context) -> Suggest {
    let mut seen = Vec::new();
    let jobs: Vec<(String, String, App)> = apps
        .iter()
        .filter(|a| !a.locked && (!a.on_taskbar || saved.taskbar))
        .filter(|a| matches!(saved.apps.get(&a.key), None | Some(Choice::Follow)))
        .filter(|a| {
            // The same app on the desktop and the taskbar is asked once.
            let name = a.name.to_lowercase();
            let new = !seen.contains(&name);
            seen.push(name);
            new
        })
        .map(|a| {
            (
                a.key.clone(),
                a.name.clone(),
                App {
                    key: a.key.clone(),
                    name: a.name.clone(),
                    locked: a.locked,
                    on_taskbar: a.on_taskbar,
                    icon: a.icon.clone(),
                },
            )
        })
        .collect();
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let total = jobs.len();
    let (ctx, halt) = (ctx.clone(), stop.clone());
    let _ = std::thread::Builder::new()
        .name("icon-suggest".into())
        .spawn(move || {
            for (key, name, app) in jobs {
                if halt.load(Ordering::Relaxed) {
                    return;
                }
                match iconify::suggest(&name) {
                    Ok(Some(hit)) => {
                        if let Ok(svg) = iconify::svg(&hit.id) {
                            let glyph = apps_editor::first_glyph(&hit, &app);
                            let _ = tx.send(Msg::Found(key, glyph, svg));
                        }
                    }
                    Ok(None) => {}
                    Err(why) => {
                        // Without the library there is no point going on.
                        let _ = tx.send(Msg::Failed(why));
                        ctx.request_repaint();
                        return;
                    }
                }
                let _ = tx.send(Msg::Step);
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::End);
            ctx.request_repaint();
        });
    Suggest {
        closing: false,
        rx,
        stop,
        total,
        done: 0,
        finished: false,
        failed: None,
        rows: Vec::new(),
        textures: HashMap::new(),
    }
}

fn texture(
    s: &mut Suggest,
    ctx: &egui::Context,
    key: String,
    make: impl FnOnce() -> Option<image::RgbaImage>,
) -> Option<egui::TextureId> {
    if let Some(t) = s.textures.get(&key) {
        return Some(t.id());
    }
    let img = make()?;
    let ci = egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    let t = ctx.load_texture(
        format!("app-suggest:{key}"),
        ci,
        egui::TextureOptions::LINEAR,
    );
    let id = t.id();
    s.textures.insert(key, t);
    Some(id)
}

/// The sheet. `t` is how far it is in; `pane` the part of the window it
/// lies over.
pub fn show(
    ctx: &egui::Context,
    dc: &DialogColors,
    s: &mut Suggest,
    apps: &[App],
    saved: &mut Saved,
    pane: Rect,
    t: f32,
) {
    while let Ok(msg) = s.rx.try_recv() {
        match msg {
            Msg::Found(key, glyph, svg) => s.rows.push(Row {
                key,
                glyph,
                svg,
                on: true,
            }),
            Msg::Step => s.done += 1,
            Msg::Failed(why) => {
                s.failed = Some(why);
                s.finished = true;
            }
            Msg::End => s.finished = true,
        }
    }
    let mut close = false;
    apps_editor::sheet_area(ctx, dc, "apps-suggest", pane, t, &mut close, |ui| {
        sheet(ui, dc, s, apps, saved);
    });
    s.closing |= close;
}

fn sheet(ui: &mut egui::Ui, dc: &DialogColors, s: &mut Suggest, apps: &[App], saved: &mut Saved) {
    let ctx = ui.ctx().clone();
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
            egui::RichText::new(tr("Suggestions"))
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
    match (s.failed, s.finished) {
        (Some(_), _) if s.rows.is_empty() => note(
            ui_b,
            tr("The icon library can't be reached right now. Try again when you are online."),
        ),
        (_, false) => {
            ui_kit::row(ui_b, |ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(trf("Looking: {} of {} apps", &[&s.done, &s.total]))
                        .size(12.5)
                        .color(dc.muted),
                );
            });
        }
        (_, true) if s.rows.is_empty() => note(
            ui_b,
            tr("No shape in the library matches your apps' names. You can still search for each app yourself."),
        ),
        (_, true) => note(
            ui_b,
            tr("A shape was found for these apps. Switch off any you don't want; the others keep their icons."),
        ),
    }
    ui_b.add_space(12.0);

    let dark = saved.dark();
    let rtl = ui_kit::rtl();
    egui::ScrollArea::vertical()
        .id_salt("apps-suggest-body")
        .auto_shrink([false, false])
        .show(ui_b, |ui| {
            ui.set_width(w);
            for i in 0..s.rows.len() {
                let Some(app) = apps.iter().find(|a| a.key == s.rows[i].key) else {
                    continue;
                };
                let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let p = ui.painter().clone();
                if i > 0 {
                    p.line_segment(
                        [rect.left_top(), rect.right_top()],
                        Stroke::new(1.0, dc.card_border),
                    );
                }
                // From the reading side: its icon now, an arrow, the shape.
                let side = |n: f32| {
                    if rtl {
                        rect.right() - n
                    } else {
                        rect.left() + n
                    }
                };
                let spot = |x: f32, size: f32| {
                    Rect::from_center_size(pos2(x, rect.center().y), vec2(size, size))
                };
                let on = s.rows[i].on;
                let tint = if on {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(90)
                };
                let icon = app.icon.clone();
                if let Some(id) = texture(s, &ctx, format!("own|{}", app.key), || {
                    Some(image::imageops::resize(
                        &icon,
                        ICON,
                        ICON,
                        image::imageops::FilterType::Triangle,
                    ))
                }) {
                    p.image(
                        id,
                        spot(side(20.0), 40.0),
                        UV,
                        Color32::from_white_alpha(150),
                    );
                }
                p.text(
                    pos2(side(54.0), rect.center().y),
                    egui::Align2::CENTER_CENTER,
                    if rtl { "‹" } else { "›" },
                    egui::FontId::proportional(18.0),
                    dc.muted,
                );
                let (glyph, svg) = (s.rows[i].glyph.clone(), s.rows[i].svg.clone());
                if let Some(id) = texture(
                    s,
                    &ctx,
                    format!("new|{}|{}|{dark}", app.key, glyph.stamp()),
                    || glyph_icon::picture(&svg, &glyph, dark, ICON),
                ) {
                    p.image(id, spot(side(88.0), 40.0), UV, tint);
                }
                let font = crate::fonts::medium(13.5);
                let room = w - 120.0 - 56.0;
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
                    pos2(side(120.0), rect.center().y),
                    if rtl {
                        egui::Align2::RIGHT_CENTER
                    } else {
                        egui::Align2::LEFT_CENTER
                    },
                    name,
                    font,
                    if on { dc.title } else { dc.muted },
                );
                let far = if rtl {
                    rect.left() + 20.0
                } else {
                    rect.right() - 20.0
                };
                let mut child =
                    ui.new_child(egui::UiBuilder::new().id_salt(("suggest-on", i)).max_rect(
                        Rect::from_center_size(pos2(far, rect.center().y), vec2(40.0, 24.0)),
                    ));
                ui_kit::toggle(&mut child, dc, &mut s.rows[i].on);
            }
            ui.add_space(12.0);
        });
    if !s.finished {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    // ── Use them, or not ─────────────────────────────────────────────────
    ui.painter().line_segment(
        [foot.left_top(), foot.right_top()],
        Stroke::new(1.0, dc.card_border),
    );
    let mut foot_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(foot.shrink2(vec2(PAD, 14.0)))
            .layout(ui_kit::row_layout()),
    );
    if theme::dialog_btn_secondary(&mut foot_ui, tr("Cancel"), dc).clicked() {
        s.closing = true;
    }
    let wanted = s.rows.iter().filter(|r| r.on).count();
    foot_ui.with_layout(ui_kit::end_layout(), |ui| {
        let label = trf("Use {} shapes", &[&wanted]);
        let take = ui
            .add_enabled_ui(wanted > 0, |ui| theme::dialog_btn_primary(ui, &label))
            .inner;
        if take.clicked() {
            for row in s.rows.iter().filter(|r| r.on) {
                let Some(app) = apps.iter().find(|a| a.key == row.key) else {
                    continue;
                };
                // The same app on the taskbar wears it too.
                for twin in apps
                    .iter()
                    .filter(|a| !a.locked && a.name.eq_ignore_ascii_case(&app.name))
                {
                    saved
                        .apps
                        .insert(twin.key.clone(), Choice::Glyph(row.glyph.clone()));
                }
            }
            s.closing = true;
        }
    });
}
