//! The Apps page: how the apps' icons look on the desktop. One look for
//! every app (Original, Dark, Clear, Smoked, Tinted with its colour), shown
//! on the user's own apps; any app can take its own look, a shape from the
//! icon library or a picture the user chose (`apps_editor`). Nothing
//! changes on the desktop until "Apply".

use crate::desktop_icons::{self, App, Choice, Saved};
use crate::i18n::tr;
use crate::icon_looks::{self, Look, Mode};
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use crate::windows::apps_editor::{self, Editor};
use crate::windows::apps_store::{self, Store};
use crate::windows::apps_suggest::{self, Suggest};
use crate::windows::ui_kit;
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex, OnceLock};

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);
/// The size the icons are drawn and restyled at on the page.
const SMALL: u32 = 96;

struct State {
    saved: Saved,
    /// What is on the desktop now (to tell whether "Apply" has work).
    applied: Saved,
    apps: Option<Arc<Vec<App>>>,
    small: HashMap<String, RgbaImage>,
    loading: Option<mpsc::Receiver<Vec<App>>>,
    applying: Option<mpsc::Receiver<usize>>,
    textures: HashMap<String, egui::TextureHandle>,
    /// The app being edited, in its sheet.
    editor: Option<Editor>,
    /// The shapes suggested for every app, in their sheet.
    suggest: Option<Suggest>,
    /// The Store apps to add, in their sheet.
    store: Option<Store>,
    picking: Option<(String, mpsc::Receiver<Option<String>>)>,
    /// An icon pack's file being chosen: to save into (`true`) or to take.
    pack: Option<(bool, mpsc::Receiver<Option<String>>)>,
    note: Option<String>,
}

/// The choices were changed from outside the page (a kit was put on): they
/// are read again.
pub fn reread() {
    let mut st = state().lock_safe();
    st.saved = Saved::load();
    st.applied = desktop_icons::applied().unwrap_or_else(|| st.saved.clone());
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        let saved = Saved::load();
        Mutex::new(State {
            applied: desktop_icons::applied().unwrap_or_else(|| saved.clone()),
            saved,
            apps: None,
            small: HashMap::new(),
            loading: None,
            applying: None,
            textures: HashMap::new(),
            editor: None,
            suggest: None,
            store: None,
            picking: None,
            pack: None,
            note: None,
        })
    })
}

fn load(st: &mut State, ctx: &egui::Context) {
    let (tx, rx) = mpsc::channel();
    let places = st.saved.places();
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new()
        .name("desktop-apps".into())
        .spawn(move || {
            let _ = tx.send(desktop_icons::scan(places));
            ctx.request_repaint();
        });
    st.loading = Some(rx);
}

/// What `app` looks like with the choices now on the page, small.
fn preview(st: &State, app: &App, choice: &Choice, global: &Look) -> RgbaImage {
    let small = &st.small[&app.key];
    match choice {
        Choice::Follow => icon_looks::restyle(small, global),
        Choice::Look(l) => icon_looks::restyle(small, l),
        Choice::Picture(p) => icon_looks::load_picture(std::path::Path::new(p))
            .map(|i| {
                image::imageops::resize(&i, SMALL, SMALL, image::imageops::FilterType::Triangle)
            })
            .unwrap_or_else(|| small.clone()),
        // Until the shape is on this PC the app shows its own icon.
        Choice::Glyph(g) => crate::iconify::kept_svg(&g.icon)
            .and_then(|svg| crate::glyph_icon::picture(&svg, g, st.saved.dark(), SMALL))
            .unwrap_or_else(|| small.clone()),
    }
}

fn texture(
    st: &mut State,
    ctx: &egui::Context,
    key: String,
    make: impl FnOnce(&State) -> RgbaImage,
) -> egui::TextureId {
    if let Some(t) = st.textures.get(&key) {
        return t.id();
    }
    let img = make(st);
    let ci = egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    let t = ctx.load_texture(format!("apps:{key}"), ci, egui::TextureOptions::LINEAR);
    let id = t.id();
    // Old looks of the same app are let go; at most a few hundred kept.
    if st.textures.len() > 400 {
        st.textures.clear();
    }
    st.textures.insert(key, t);
    id
}

fn choice_key(c: &Choice, global: &Look) -> String {
    match c {
        Choice::Follow => format!("f{}", global.stamp()),
        Choice::Look(l) => format!("o{}", l.stamp()),
        Choice::Picture(p) => format!("p{p}"),
        Choice::Glyph(g) => format!(
            "g{}{}{}",
            g.stamp(),
            global.mode == Mode::Dark,
            crate::iconify::kept_svg(&g.icon).is_some()
        ),
    }
}

pub fn page(ui: &mut egui::Ui, dc: &DialogColors) {
    ui_kit::page_header(
        ui,
        dc,
        "Apps",
        "Give every app on your desktop one look, or each its own. Your apps' own icons are kept and come back with Original.",
    );
    let ctx = ui.ctx().clone();
    let mut st = state().lock_safe();
    if st.apps.is_none() && st.loading.is_none() {
        load(&mut st, &ctx);
    }
    if let Some(rx) = &st.loading {
        if let Ok(apps) = rx.try_recv() {
            st.small = apps
                .iter()
                .map(|a| {
                    (
                        a.key.clone(),
                        image::imageops::resize(
                            &a.icon,
                            SMALL,
                            SMALL,
                            image::imageops::FilterType::Triangle,
                        ),
                    )
                })
                .collect();
            st.apps = Some(Arc::new(apps));
            st.loading = None;
            st.textures.clear();
        }
    }
    if let Some(rx) = &st.applying {
        if let Ok(n) = rx.try_recv() {
            st.applying = None;
            st.applied = st.saved.clone();
            st.note = Some(crate::i18n::trf("Done: {} icons changed.", &[&n]));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
    let picked = st
        .picking
        .as_ref()
        .and_then(|(k, rx)| rx.try_recv().ok().map(|p| (k.clone(), p)));
    if let Some((key, path)) = picked {
        st.picking = None;
        if let Some(path) = path {
            st.saved.apps.insert(key, Choice::Picture(path));
            st.saved.save();
        }
    }
    let Some(apps) = st.apps.clone() else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new(tr("Reading your apps…")).color(dc.muted));
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        return;
    };
    let packed = st
        .pack
        .as_ref()
        .and_then(|(out, rx)| rx.try_recv().ok().map(|p| (*out, p)));
    if let Some((out, path)) = packed {
        st.pack = None;
        if let Some(path) = path {
            st.note = Some(if out {
                save_pack(&st.saved, &apps, &path)
            } else {
                take_pack(&mut st, &apps, &path)
            });
        }
    }
    if cfg!(debug_assertions) {
        // Development: a pack written to or taken from a given file.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Ok(path) = std::env::var("TZT_RIG_PACK_OUT") {
                st.note = Some(save_pack(&st.saved, &apps, &path));
            }
            if let Ok(path) = std::env::var("TZT_RIG_PACK_IN") {
                st.note = Some(take_pack(&mut st, &apps, &path));
            }
        });
    }
    let before = st.saved.clone();

    // ── The look for every app ───────────────────────────────────────────
    card(ui, dc, "Look", "", |ui| {
        // Each look is shown on four drawn apps of familiar kinds (a
        // browser, music, chat, a game), the same on every PC.
        let samples = crate::sample_icons::all();
        let w = ui.available_width();
        // The five looks, then the one that follows Windows.
        let tiles: Vec<Option<Mode>> = Mode::ALL
            .iter()
            .map(|m| Some(*m))
            .chain(std::iter::once(None))
            .collect();
        let n = tiles.len() as f32;
        let gap = 10.0;
        let tw = ((w - gap * (n - 1.0)) / n).min(150.0);
        let total = tw * n + gap * (n - 1.0);
        let (row, _) = ui.allocate_exact_size(vec2(w, tw + 34.0), Sense::hover());
        let rtl = ui_kit::rtl();
        for (i, mode) in tiles.iter().enumerate() {
            let k = if rtl { n as usize - 1 - i } else { i } as f32;
            let x = row.center().x - total / 2.0 + k * (tw + gap);
            let tile = Rect::from_min_size(pos2(x, row.top()), vec2(tw, tw));
            let resp = ui
                .interact(tile, ui.scope_id().with(("mode", i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = match mode {
                Some(m) => !st.saved.auto && st.saved.look.mode == *m,
                None => st.saved.auto,
            };
            let p = ui.painter().clone();
            let (light, night) = (
                Color32::from_rgb(120, 122, 130),
                Color32::from_rgb(18, 18, 22),
            );
            match mode {
                Some(Mode::Clear) => {
                    p.rect_filled(tile, CornerRadius::same(16), light);
                }
                Some(_) => {
                    p.rect_filled(tile, CornerRadius::same(16), night);
                }
                None => {
                    // Day above, night below.
                    let mid = tile.center().y;
                    let r = CornerRadius::same(16);
                    p.rect_filled(
                        Rect::from_min_max(tile.min, pos2(tile.right(), mid)),
                        CornerRadius { sw: 0, se: 0, ..r },
                        Color32::from_rgb(206, 208, 216),
                    );
                    p.rect_filled(
                        Rect::from_min_max(pos2(tile.left(), mid), tile.max),
                        CornerRadius { nw: 0, ne: 0, ..r },
                        night,
                    );
                }
            };
            // The four samples in this look.
            let cell = (tw - 30.0) / 2.0;
            for (j, sample) in samples.iter().enumerate() {
                let c = pos2(
                    tile.left() + 12.0 + (j % 2) as f32 * (cell + 6.0),
                    tile.top() + 12.0 + (j / 2) as f32 * (cell + 6.0),
                );
                let look = match mode {
                    Some(m) => Look {
                        mode: *m,
                        ..st.saved.look
                    },
                    None => desktop_icons::auto_look(&st.saved.look, j >= 2),
                };
                let key = format!("sample{j}|m{}", look.stamp());
                let id = texture(&mut st, &ctx, key, |_| icon_looks::restyle(sample, &look));
                p.image(
                    id,
                    Rect::from_min_size(c, vec2(cell, cell)),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if chosen {
                p.rect_stroke(
                    tile.expand(3.0),
                    CornerRadius::same(19),
                    Stroke::new(2.5, ACCENT),
                    StrokeKind::Outside,
                );
            } else if resp.hovered() {
                p.rect_stroke(
                    tile,
                    CornerRadius::same(16),
                    Stroke::new(1.0, dc.muted),
                    StrokeKind::Outside,
                );
            }
            p.text(
                pos2(tile.center().x, tile.bottom() + 18.0),
                egui::Align2::CENTER_CENTER,
                tr(mode.map_or("Auto", Mode::name)),
                crate::fonts::medium(13.5),
                if chosen { dc.title } else { dc.muted },
            );
            if resp.clicked() {
                st.saved.auto = mode.is_none();
                if let Some(m) = mode {
                    st.saved.look.mode = *m;
                }
            }
        }
        if st.saved.auto {
            ui.add_space(10.0);
            ui_kit::row(ui, |ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "Your apps' own icons while Windows is light, Dark while it is dark.",
                    ))
                    .size(12.5)
                    .color(dc.muted),
                );
                ui.add_space(8.0);
                ui_kit::needs_vanta_badge(ui, dc);
            });
        } else if st.saved.look.mode == Mode::Tinted {
            ui.add_space(10.0);
            let mut hue = st.saved.look.hue;
            let mut strength = st.saved.look.strength;
            hue_slider(ui, dc, &mut hue);
            ui.add_space(8.0);
            strength_slider(ui, dc, hue, &mut strength);
            st.saved.look.hue = hue;
            st.saved.look.strength = strength;
        }
    });

    // ── The apps ─────────────────────────────────────────────────────────
    let selected = st.editor.as_ref().map(|e| e.key.clone());
    let mut open: Option<String> = None;
    let mut suggest_now = cfg!(debug_assertions) && {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let mut first = false;
        ONCE.call_once(|| first = std::env::var_os("TZT_RIG_APP_SUGGEST").is_some());
        first
    };
    let mut store_now = cfg!(debug_assertions) && {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let mut first = false;
        ONCE.call_once(|| first = std::env::var_os("TZT_RIG_APP_STORE").is_some());
        first
    };
    card(
        ui,
        dc,
        "Your apps",
        "Click an app to give it its own look, a shape from the icon library or your own picture.",
        |ui| {
            let w = ui.available_width();
            let cell = vec2(92.0, 98.0);
            let per_row = ((w / cell.x).floor() as usize).max(1);
            let shown: Vec<&App> = apps
                .iter()
                .filter(|a| (!a.on_taskbar || st.saved.taskbar) && (!a.on_start || st.saved.start))
                .collect();
            let rows = shown.len().div_ceil(per_row);
            let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * cell.y), Sense::hover());
            let rtl = ui_kit::rtl();
            let left = area.center().x - per_row as f32 * cell.x / 2.0;
            for (i, app) in shown.iter().enumerate() {
                let (r, c) = (i / per_row, i % per_row);
                let c = if rtl { per_row - 1 - c } else { c };
                let slot = Rect::from_min_size(
                    pos2(left + c as f32 * cell.x, area.top() + r as f32 * cell.y),
                    cell,
                );
                let icon = Rect::from_center_size(
                    pos2(slot.center().x, slot.top() + 34.0),
                    vec2(56.0, 56.0),
                );
                let resp = ui
                    .interact(slot, ui.scope_id().with(("app", &app.key)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let choice = st.saved.apps.get(&app.key).cloned().unwrap_or_default();
                let global = st.saved.look_now();
                let key = format!("{}|{}", app.key, choice_key(&choice, &global));
                let id = texture(&mut st, &ctx, key, |s| preview(s, app, &choice, &global));
                let p = ui.painter().clone();
                if selected.as_deref() == Some(app.key.as_str()) {
                    p.rect_filled(
                        slot.shrink(3.0),
                        CornerRadius::same(14),
                        ACCENT.gamma_multiply(0.18),
                    );
                } else if resp.hovered() {
                    p.rect_filled(slot.shrink(3.0), CornerRadius::same(14), dc.inner);
                }
                p.image(
                    id,
                    icon,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    if app.locked {
                        Color32::from_white_alpha(110)
                    } else {
                        Color32::WHITE
                    },
                );
                if choice != Choice::Follow {
                    p.circle_filled(icon.right_top() + vec2(-2.0, 2.0), 4.5, ACCENT);
                }
                let font = egui::FontId::proportional(12.0);
                let name = fitted(&p, &app.name, &font, cell.x - 10.0);
                p.text(
                    pos2(slot.center().x, slot.top() + 78.0),
                    egui::Align2::CENTER_CENTER,
                    name,
                    font,
                    if app.locked { dc.muted } else { dc.text },
                );
                let resp = match app.fixed {
                    Some(why) => resp.on_hover_text(format!("{}\n{}", app.name, tr(why.text()))),
                    None => resp.on_hover_text(app.name.as_str()),
                };
                if resp.clicked() && !app.locked {
                    open = Some(app.key.clone());
                }
            }
            ui.add_space(8.0);
            ui_kit::row(ui, |ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "Let VANTA find a shape for each app by its name. You go through them before anything changes.",
                    ))
                    .size(12.5)
                    .color(dc.muted),
                );
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_secondary(ui, tr("Suggest for all apps"), dc).clicked() {
                        suggest_now = true;
                    }
                });
            });
            ui.add_space(10.0);
            ui_kit::row(ui, |ui| {
                ui.label(
                    egui::RichText::new(tr(
                        "Apps from the Store are not on the desktop. Add one and it takes looks like the rest.",
                    ))
                    .size(12.5)
                    .color(dc.muted),
                );
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_secondary(ui, tr("Add a Store app…"), dc).clicked() {
                        store_now = true;
                    }
                });
            });
        },
    );

    // ── Where, and apply ─────────────────────────────────────────────────
    card(ui, dc, "", "", |ui| {
        ui_kit::row(ui, |ui| {
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.label(
                    egui::RichText::new(tr("The taskbar's apps too"))
                        .font(crate::fonts::medium(14.0))
                        .color(dc.title),
                );
                ui.label(
                    egui::RichText::new(tr("The apps pinned to the taskbar take the same looks."))
                        .size(12.5)
                        .color(dc.muted),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr(
                            "An open app keeps its look on the taskbar. Games started from Steam and Store apps show their own icon while open: Windows takes it from the app itself.",
                        ))
                        .size(12.5)
                        .color(dc.muted),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(ui_kit::end_layout(), |ui| {
                let mut on = st.saved.taskbar;
                if ui_kit::toggle(ui, dc, &mut on).changed() {
                    st.saved.taskbar = on;
                    st.saved.save();
                    st.apps = None;
                    st.loading = None;
                }
            });
        });
        ui.add_space(10.0);
        ui_kit::row(ui, |ui| {
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.label(
                    egui::RichText::new(tr("The Start menu's apps too"))
                        .font(crate::fonts::medium(14.0))
                        .color(dc.title),
                );
                ui.label(
                    egui::RichText::new(tr(
                        "Apps that are only in the Start menu are listed here and take the same looks.",
                    ))
                    .size(12.5)
                    .color(dc.muted),
                );
            });
            ui.with_layout(ui_kit::end_layout(), |ui| {
                let mut on = st.saved.start;
                if ui_kit::toggle(ui, dc, &mut on).changed() {
                    st.saved.start = on;
                    st.saved.save();
                    st.apps = None;
                    st.loading = None;
                }
            });
        });
        ui.add_space(10.0);
        ui_kit::row(ui, |ui| {
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.label(
                    egui::RichText::new(tr("Icon packs"))
                        .font(crate::fonts::medium(14.0))
                        .color(dc.title),
                );
                ui.label(
                    egui::RichText::new(tr(
                        "All these choices in one file, to keep or to share. Taking a pack dresses the apps it names.",
                    ))
                    .size(12.5)
                    .color(dc.muted),
                );
            });
            ui.with_layout(ui_kit::end_layout(), |ui| {
                let idle = st.pack.is_none();
                let take = ui
                    .add_enabled_ui(idle, |ui| {
                        theme::dialog_btn_secondary(ui, tr("Import…"), dc)
                    })
                    .inner;
                if take.clicked() {
                    st.pack = Some((
                        false,
                        crate::app_icons::pick_pack(tr("VANTA"), ui.ctx().clone()),
                    ));
                }
                ui.add_space(8.0);
                let save = ui
                    .add_enabled_ui(idle, |ui| {
                        theme::dialog_btn_secondary(ui, tr("Export…"), dc)
                    })
                    .inner;
                if save.clicked() {
                    st.pack = Some((
                        true,
                        crate::app_icons::save_pack(tr("VANTA"), ui.ctx().clone()),
                    ));
                }
            });
        });
    });
    ui.add_space(4.0);
    let busy = st.applying.is_some();
    let pending = st.saved != st.applied;
    // Development: press one of the two buttons at the start.
    let forced = if cfg!(debug_assertions) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let mut what = None;
        ONCE.call_once(|| what = std::env::var("TZT_RIG_APPS_DO").ok());
        what
    } else {
        None
    };
    ui.horizontal(|ui| {
        let apply = ui
            .add_enabled_ui(!busy, |ui| {
                theme::dialog_btn_primary(ui, tr("Apply to the desktop"))
            })
            .inner;
        if apply.clicked() || forced.as_deref() == Some("apply") {
            st.saved.save();
            let saved = st.saved.clone();
            let apps = apps.clone();
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("apply-icons".into())
                .spawn(move || {
                    let _ = tx.send(desktop_icons::apply(&saved, &apps));
                    ctx2.request_repaint();
                });
            st.applying = Some(rx);
            st.note = None;
        }
        ui.add_space(8.0);
        let back = ui
            .add_enabled_ui(!busy, |ui| {
                theme::dialog_btn_secondary(ui, tr("All back to original"), dc)
            })
            .inner;
        if back.clicked() || forced.as_deref() == Some("original") {
            st.saved.look.mode = Mode::Original;
            st.saved.auto = false;
            st.saved.apps.clear();
            st.saved.save();
            let saved = st.saved.clone();
            let apps = apps.clone();
            let (tx, rx) = mpsc::channel();
            let ctx2 = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("apply-icons".into())
                .spawn(move || {
                    let _ = tx.send(desktop_icons::apply(&saved, &apps));
                    ctx2.request_repaint();
                });
            st.applying = Some(rx);
            st.note = None;
        }
        ui.add_space(12.0);
        if busy {
            ui.spinner();
        } else if let Some(n) = &st.note {
            ui.label(egui::RichText::new(n.as_str()).size(12.5).color(dc.muted));
        } else if pending {
            ui.label(
                egui::RichText::new(tr("Not on the desktop yet."))
                    .size(12.5)
                    .color(dc.muted),
            );
        }
    });
    // ── One app's editor, over the page ──────────────────────────────────
    if cfg!(debug_assertions) && st.editor.is_none() && open.is_none() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Ok(want) = std::env::var("TZT_RIG_APP") {
                let want = want.to_lowercase();
                open = apps
                    .iter()
                    .find(|a| !a.locked && a.name.to_lowercase() == want)
                    .or_else(|| {
                        apps.iter()
                            .find(|a| !a.locked && a.name.to_lowercase().contains(&want))
                    })
                    .map(|a| a.key.clone());
            }
        });
    }
    if let Some(app) = open.and_then(|k| apps.iter().find(|a| a.key == k)) {
        st.editor = Some(Editor::open(app, &st.saved, &ctx));
    }
    if suggest_now && st.suggest.is_none() && st.editor.is_none() {
        st.suggest = Some(apps_suggest::start(&apps, &st.saved, &ctx));
    }
    // The page's pane: from under the title bar to the window's far edge.
    let clip = ui.clip_rect();
    let screen = ctx.content_rect();
    let pane = if ui_kit::rtl() {
        Rect::from_min_max(
            pos2(screen.left(), clip.top() - 18.0),
            pos2(clip.right() + 24.0, screen.bottom()),
        )
    } else {
        Rect::from_min_max(pos2(clip.left() - 24.0, clip.top() - 18.0), screen.max)
    };
    let suggesting = st.suggest.as_ref().is_some_and(|s| !s.closing);
    let ts = ctx.animate_bool_with_time(egui::Id::unique("apps-suggest-in"), suggesting, 0.18);
    if let Some(mut sg) = st.suggest.take() {
        apps_suggest::show(&ctx, dc, &mut sg, &apps, &mut st.saved, pane, ts);
        if !(sg.closing && ts <= 0.0) {
            st.suggest = Some(sg);
        }
    }
    if store_now && st.store.is_none() && st.suggest.is_none() && st.editor.is_none() {
        st.store = Some(apps_store::start(&ctx));
    }
    let storing = st.store.as_ref().is_some_and(|s| !s.closing);
    let tst = ctx.animate_bool_with_time(egui::Id::unique("apps-store-in"), storing, 0.18);
    if let Some(mut so) = st.store.take() {
        if apps_store::show(&ctx, dc, &mut so, &apps, pane, tst) && st.loading.is_none() {
            // The new shortcut joins the list; the page stays as it is
            // until the apps are read again.
            load(&mut st, &ctx);
        }
        if !(so.closing && tst <= 0.0) {
            st.store = Some(so);
        }
    }
    let shown = st.editor.as_ref().is_some_and(|e| !e.closing);
    let t = ctx.animate_bool_with_time(egui::Id::unique("apps-sheet-in"), shown, 0.18);
    if let Some(mut ed) = st.editor.take() {
        if let Some(app) = apps.iter().find(|a| a.key == ed.key) {
            let s = &mut *st;
            apps_editor::show(
                &ctx,
                dc,
                &mut ed,
                app,
                &mut s.saved,
                &mut s.picking,
                pane,
                t,
            );
            if !(ed.closing && t <= 0.0) {
                st.editor = Some(ed);
            }
        }
    }
    if st.saved != before {
        st.saved.save();
        st.note = None;
    }
}

/// Writes the choices as an icon pack at `path`; what to tell the user.
fn save_pack(saved: &Saved, apps: &[App], path: &str) -> String {
    use crate::icon_pack;
    let pack = icon_pack::build(saved, apps, crate::iconify::kept_svg);
    let mut path = std::path::PathBuf::from(path);
    if path.extension().is_none() {
        path.set_extension(icon_pack::EXT);
    }
    match std::fs::write(&path, icon_pack::to_bytes(&pack)) {
        Ok(()) => crate::i18n::trf("Saved: {} apps in the pack.", &[&pack.apps.len()]),
        Err(_) => tr("The pack couldn't be saved there.").to_owned(),
    }
}

/// Takes the icon pack at `path` into the choices; what to tell the user.
fn take_pack(st: &mut State, apps: &[App], path: &str) -> String {
    use crate::icon_pack;
    let Some(pack) = std::fs::read(path)
        .ok()
        .and_then(|b| icon_pack::from_bytes(&b))
    else {
        return tr("That file isn't an icon pack VANTA can read.").to_owned();
    };
    let Some(pictures) = icon_pack::pictures_dir() else {
        return tr("That file isn't an icon pack VANTA can read.").to_owned();
    };
    let taken = icon_pack::take(
        &pack,
        apps,
        &mut st.saved,
        crate::iconify::keep_svg,
        &pictures,
    );
    st.saved.save();
    st.textures.clear();
    if taken.missing == 0 {
        crate::i18n::trf(
            "Taken: {} apps dressed. Apply to see them.",
            &[&taken.dressed],
        )
    } else {
        crate::i18n::trf(
            "Taken: {} apps dressed, {} aren't on this PC. Apply to see them.",
            &[&taken.dressed, &taken.missing],
        )
    }
}

/// A card with a title (none when empty) and a line under it.
fn card(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui_kit::card_frame(dc).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !title.is_empty() {
            ui.with_layout(ui_kit::text_layout(), |ui| {
                ui.label(
                    egui::RichText::new(tr(title))
                        .font(crate::fonts::medium(15.0))
                        .color(dc.title),
                );
                if !sub.is_empty() {
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(tr(sub)).size(12.5).color(dc.muted));
                }
            });
            ui.add_space(14.0);
        }
        add(ui);
        ui.add_space(4.0);
    });
    ui.add_space(16.0);
}

/// `s` cut with "…" to fit `width` in `font`.
fn fitted(p: &egui::Painter, s: &str, font: &egui::FontId, width: f32) -> String {
    let wide = |t: &str| {
        p.layout_no_wrap(t.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    if wide(s) <= width {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut n = chars.len();
    while n > 1 {
        n -= 1;
        let t: String = chars[..n].iter().collect::<String>().trim_end().to_owned() + "…";
        if wide(&t) <= width {
            return t;
        }
    }
    "…".to_owned()
}

fn knob(p: &egui::Painter, c: egui::Pos2, fill: Color32) {
    p.circle_filled(c + vec2(0.0, 1.0), 11.0, Color32::from_black_alpha(60));
    p.circle_filled(c, 10.5, Color32::WHITE);
    p.circle_filled(c, 7.5, fill);
}

fn colour(hue: f32, s: f32) -> Color32 {
    let [r, g, b] = icon_looks::tint_colour(hue, s);
    Color32::from_rgb(r, g, b)
}

/// A bar of every colour; drag to choose.
pub(crate) fn hue_slider(ui: &mut egui::Ui, _dc: &DialogColors, hue: &mut f32) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click_and_drag());
    let bar = rect.shrink2(vec2(12.0, 7.0));
    let p = ui.painter();
    let steps = 48;
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = egui::lerp(bar.left()..=bar.right(), t);
        let c = colour(t, 1.0);
        mesh.colored_vertex(pos2(x, bar.top()), c);
        mesh.colored_vertex(pos2(x, bar.bottom()), c);
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(mesh));
    if let Some(pos) = resp.interact_pointer_pos() {
        *hue = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 0.999);
    }
    let x = egui::lerp(bar.left()..=bar.right(), *hue);
    knob(p, pos2(x, bar.center().y), colour(*hue, 1.0));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
}

/// From grey to the full colour.
pub(crate) fn strength_slider(ui: &mut egui::Ui, _dc: &DialogColors, hue: f32, strength: &mut f32) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click_and_drag());
    let bar = rect.shrink2(vec2(12.0, 7.0));
    let p = ui.painter();
    let mut mesh = egui::Mesh::default();
    let (a, b) = (colour(hue, 0.0), colour(hue, 1.0));
    mesh.colored_vertex(bar.left_top(), a);
    mesh.colored_vertex(bar.left_bottom(), a);
    mesh.colored_vertex(bar.right_top(), b);
    mesh.colored_vertex(bar.right_bottom(), b);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    p.add(egui::Shape::mesh(mesh));
    if let Some(pos) = resp.interact_pointer_pos() {
        *strength = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    }
    let x = egui::lerp(bar.left()..=bar.right(), *strength);
    knob(p, pos2(x, bar.center().y), colour(hue, *strength));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
}
