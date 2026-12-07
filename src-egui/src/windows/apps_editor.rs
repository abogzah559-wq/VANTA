//! The editor for one app's icon: a sheet that slides in over the Apps page
//! with a large live preview and four ways to dress the app: its own icon,
//! one of the ready looks, a shape from the icon library, or the user's own
//! picture. Every choice is kept at once; the desktop changes on "Apply".

use crate::desktop_icons::{App, Choice, Saved};
use crate::glyph_icon::{self, Glyph, Shape};
use crate::i18n::{tr, trf};
use crate::icon_index::{self, Index};
use crate::icon_loader::{Loader, Want};
use crate::icon_looks::{self, Look, Mode};
use crate::iconify::{self, Failed, Hit};
use crate::theme::{self, DialogColors};
use crate::windows::ui_kit::{self, Icon};
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);
/// The sheet's width.
pub const SHEET_W: f32 = 404.0;
const PAD: f32 = 20.0;
/// Pixels the preview is made at (drawn at 128 points).
const BIG: u32 = 192;
/// Pixels a result's thumbnail is made at (drawn at 34 points).
const THUMB: u32 = 68;
/// How long typing must rest before the library is asked.
const REST: Duration = Duration::from_millis(300);
/// Results this PC's list of names gives for one search.
const LOCAL: usize = 120;
/// Results shown at first, and added each time the end comes into view.
const PAGE: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Original,
    Ready,
    Library,
    Picture,
}

/// The two halves of the library tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pane {
    Shapes,
    Colours,
}

/// Which of a glyph's colours is being mixed by hand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Symbol,
    Tile,
    Lower,
}

enum Search {
    Idle,
    Waiting,
    Found(Vec<Hit>),
    Failed(Failed),
}

enum Svg {
    Loading,
    Ready(Arc<String>),
    Failed,
}

type SearchAnswer = (String, Result<Vec<Hit>, Failed>);

pub struct Editor {
    /// The app's key (its shortcut's path).
    pub key: String,
    /// Set once the sheet should slide away.
    pub closing: bool,
    tab: Tab,
    pane: Pane,
    /// The colour being mixed by hand, as hue, strength and brightness.
    mixing: Option<(Part, [f32; 3])>,
    /// What the search box holds: the app's full name until the user types.
    query: String,
    /// The words are still the app's name, not the user's.
    auto: bool,
    /// The app's name as searched, widest first (`iconify::steps`).
    steps: Vec<String>,
    /// Which of the steps the results shown are for.
    step: usize,
    typed: Option<Instant>,
    /// The words the results shown (or awaited) are for.
    asked: Option<String>,
    /// The words the library itself was last asked.
    remote_asked: Option<String>,
    search: Search,
    search_rx: Option<mpsc::Receiver<SearchAnswer>>,
    /// The library's names carried in the app (until unpacked: none).
    index: Option<Arc<Index>>,
    index_rx: Option<mpsc::Receiver<Index>>,
    /// What that list found for the words asked: shown at once.
    local: Vec<Hit>,
    svgs: HashMap<String, Svg>,
    /// Makes shapes ready off this thread; ends with the editor.
    loader: Loader,
    /// The shapes this frame asked for, sent together.
    wanted: Vec<Want>,
    /// When the words last changed (how fast the first row comes).
    asked_at: Instant,
    first_row: Option<Duration>,
    shown: usize,
    textures: HashMap<String, egui::TextureHandle>,
    /// The app's own icon at the preview's size.
    big: RgbaImage,
    /// Debug builds: the result to choose once the search answers.
    dev_pick: Option<usize>,
}

fn tab_for(choice: &Choice) -> Tab {
    match choice {
        Choice::Follow => Tab::Ready,
        Choice::Look(l) if l.mode == Mode::Original => Tab::Original,
        Choice::Look(_) => Tab::Ready,
        Choice::Glyph(_) => Tab::Library,
        Choice::Picture(_) => Tab::Picture,
    }
}

impl Editor {
    pub fn open(app: &App, saved: &Saved, ctx: &egui::Context) -> Editor {
        let choice = saved.apps.get(&app.key).cloned().unwrap_or_default();
        let wake = ctx.clone();
        let mut ed = Editor {
            key: app.key.clone(),
            closing: false,
            tab: tab_for(&choice),
            pane: Pane::Shapes,
            mixing: None,
            query: app.name.trim().to_owned(),
            auto: true,
            steps: iconify::steps(&app.name),
            step: 0,
            typed: None,
            asked: None,
            remote_asked: None,
            search: Search::Idle,
            search_rx: None,
            index: None,
            index_rx: None,
            local: Vec::new(),
            svgs: HashMap::new(),
            loader: Loader::new(THUMB, move || wake.request_repaint()),
            wanted: Vec::new(),
            asked_at: Instant::now(),
            first_row: None,
            shown: PAGE,
            textures: HashMap::new(),
            big: image::imageops::resize(
                &app.icon,
                BIG,
                BIG,
                image::imageops::FilterType::CatmullRom,
            ),
            dev_pick: None,
        };
        if cfg!(debug_assertions) {
            ed.tab = match std::env::var("TZT_RIG_APP_TAB").as_deref() {
                Ok("original") => Tab::Original,
                Ok("ready") => Tab::Ready,
                Ok("library") => Tab::Library,
                Ok("picture") => Tab::Picture,
                _ => ed.tab,
            };
            if let Ok(q) = std::env::var("TZT_RIG_APP_QUERY") {
                ed.query = q;
                ed.auto = false;
            }
            if std::env::var("TZT_RIG_APP_PANE").as_deref() == Ok("colours") {
                ed.pane = Pane::Colours;
            }
            ed.dev_pick = std::env::var("TZT_RIG_APP_PICK")
                .ok()
                .and_then(|v| v.parse().ok());
        }
        ed
    }

    /// Asks for a shape unless it is here or on its way. Everything asked
    /// for in one frame goes to the loader together, so shapes still to be
    /// fetched come several in one request.
    fn want(&mut self, id: &str, palette: bool) {
        if !self.svgs.contains_key(id) {
            self.svgs.insert(id.to_owned(), Svg::Loading);
            self.wanted.push((id.to_owned(), palette));
        }
    }

    /// The words searched now: the step of the app's name being tried, or
    /// what the user typed.
    fn words(&self) -> String {
        if self.auto {
            self.steps.get(self.step).cloned().unwrap_or_default()
        } else {
            iconify::tidy(&self.query)
        }
    }

    /// Unpacks the list of names carried in the app, off this thread. Once
    /// per editor; it goes when the editor closes.
    fn read_names(&mut self, ctx: &egui::Context) {
        if self.index.is_some() || self.index_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("icon-names".into())
            .spawn(move || {
                let _ = tx.send(icon_index::bundled());
                ctx.request_repaint();
            });
        self.index_rx = Some(rx);
    }

    fn svg(&self, id: &str) -> Option<Arc<String>> {
        match self.svgs.get(id) {
            Some(Svg::Ready(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// Takes in what the loader, the list of names and the search brought.
    /// The list on this PC answers at once; the library itself is asked
    /// once typing has rested, and what only it found is added after.
    fn pump(&mut self, ctx: &egui::Context) {
        if !self.wanted.is_empty() {
            self.loader.ask(std::mem::take(&mut self.wanted));
        }
        for ready in self.loader.take() {
            if let Some(img) = &ready.thumb {
                let key = format!("thumb|{}", ready.id);
                self.texture(ctx, key, || Some(img.clone()));
            }
            self.svgs.insert(
                ready.id,
                match ready.svg {
                    Some(s) => Svg::Ready(s),
                    None => Svg::Failed,
                },
            );
        }
        if let Some(rx) = &self.index_rx {
            for index in rx.try_iter() {
                self.index = Some(Arc::new(index));
                // Searched again, now with the list.
                self.asked = None;
                self.remote_asked = None;
            }
        }
        if let Some(rx) = &self.search_rx {
            if let Ok((words, answer)) = rx.try_recv() {
                self.search_rx = None;
                // An answer for words since replaced is dropped.
                if Some(&words) == self.asked.as_ref() {
                    match answer {
                        // Nothing anywhere under these words: the app's
                        // name is tried shorter ("discord canary" →
                        // "discord").
                        Ok(hits)
                            if hits.is_empty()
                                && self.local.is_empty()
                                && self.auto
                                && self.step + 1 < self.steps.len() =>
                        {
                            self.step += 1;
                        }
                        Ok(hits) => {
                            self.search = Search::Found(iconify::merged(&self.local, &hits))
                        }
                        // What this PC found stays when the library can't
                        // be reached.
                        Err(why) if self.local.is_empty() => self.search = Search::Failed(why),
                        Err(_) => {}
                    }
                }
            }
        }
        if self.tab != Tab::Library {
            return;
        }
        self.read_names(ctx);
        let mut words = self.words();
        if Some(&words) != self.asked.as_ref() {
            self.local.clear();
            if let Some(index) = &self.index {
                if self.auto {
                    // The widest step of the name that finds shapes here.
                    let found = (self.step..self.steps.len())
                        .find(|i| !index.search(&self.steps[*i], 1).is_empty());
                    if let Some(i) = found {
                        self.step = i;
                        words = self.words();
                    }
                }
                self.local = index.search(&words, LOCAL);
            }
            self.asked = Some(words.clone());
            self.asked_at = Instant::now();
            self.first_row = None;
            self.shown = PAGE;
            // An answer still on its way is for other words.
            self.search_rx = None;
            self.search = if words.is_empty() {
                Search::Idle
            } else if self.local.is_empty() {
                Search::Waiting
            } else {
                Search::Found(self.local.clone())
            };
        }
        if words.is_empty()
            || self.remote_asked.as_ref() == Some(&words)
            || self.search_rx.is_some()
        {
            return;
        }
        let rested = self.typed.is_none_or(|t| t.elapsed() >= REST);
        if !rested {
            ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        self.remote_asked = Some(words.clone());
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("icon-search".into())
            .spawn(move || {
                let answer = iconify::search(&words);
                let _ = tx.send((words, answer));
                ctx.request_repaint();
            });
        self.search_rx = Some(rx);
    }

    fn texture(
        &mut self,
        ctx: &egui::Context,
        key: String,
        make: impl FnOnce() -> Option<RgbaImage>,
    ) -> Option<egui::TextureId> {
        if let Some(t) = self.textures.get(&key) {
            return Some(t.id());
        }
        let img = make()?;
        let ci = egui::ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        );
        if self.textures.len() > 600 {
            self.textures.clear();
        }
        let t = ctx.load_texture(
            format!("app-editor:{key}"),
            ci,
            egui::TextureOptions::LINEAR,
        );
        let id = t.id();
        self.textures.insert(key, t);
        Some(id)
    }
}

/// The glyph an app starts with when a shape is first chosen: white on the
/// app's own colour, or a logo on a light tile.
pub(crate) fn first_glyph(hit: &Hit, app: &App) -> Glyph {
    let own = icon_looks::main_colour(&app.icon);
    if hit.palette {
        Glyph {
            icon: hit.id.clone(),
            palette: true,
            back: [245, 245, 247],
            ..Glyph::default()
        }
    } else {
        Glyph {
            icon: hit.id.clone(),
            back: own.unwrap_or([88, 101, 242]),
            ..Glyph::default()
        }
    }
}

pub(crate) const UV: Rect = Rect {
    min: pos2(0.0, 0.0),
    max: pos2(1.0, 1.0),
};

/// The sheet. `t` is how far it is in (0 gone, 1 fully shown); `pane` the
/// part of the window it lies over.
pub fn show(
    ctx: &egui::Context,
    dc: &DialogColors,
    ed: &mut Editor,
    app: &App,
    saved: &mut Saved,
    picking: &mut Option<(String, mpsc::Receiver<Option<String>>)>,
    pane: Rect,
    t: f32,
) {
    ed.pump(ctx);
    let mut close = false;
    sheet_area(ctx, dc, "apps-sheet", pane, t, &mut close, |ui| {
        sheet(ui, dc, ed, app, saved, picking);
    });
    ed.closing |= close;
}

/// A sheet at the far edge of `pane`: what lies under it dims, and a
/// click there or Escape sets `close`. `t` is how far it is in (0 gone,
/// 1 fully shown).
pub(crate) fn sheet_area(
    ctx: &egui::Context,
    dc: &DialogColors,
    name: &'static str,
    pane: Rect,
    t: f32,
    close: &mut bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *close = true;
    }
    let ease = 1.0 - (1.0 - t).powi(3);
    let rtl = ui_kit::rtl();

    // What lies under the sheet dims; a click there closes it.
    egui::Area::new(egui::Id::unique((name, "dim")))
        .order(egui::Order::Foreground)
        .fixed_pos(pane.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(pane.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha((120.0 * ease) as u8),
            );
            if resp.clicked() {
                *close = true;
            }
        });

    let slide = (1.0 - ease) * 36.0;
    let x = if rtl {
        pane.left() - slide
    } else {
        pane.right() - SHEET_W + slide
    };
    let area = egui::Area::new(egui::Id::unique(name))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, pane.top()))
        .show(ctx, |ui| {
            ui.set_opacity(ease);
            egui::Frame::new()
                .fill(dc.bg)
                .stroke(Stroke::new(1.0, dc.card_border))
                .shadow(egui::Shadow {
                    offset: [0, 0],
                    blur: 28,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                })
                .inner_margin(egui::Margin::same(0))
                .show(ui, |ui| {
                    ui.set_width(SHEET_W);
                    ui.set_height(pane.height());
                    add(ui);
                });
        });
    ctx.move_to_top(area.response.layer_id);
}

fn sheet(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    ed: &mut Editor,
    app: &App,
    saved: &mut Saved,
    picking: &mut Option<(String, mpsc::Receiver<Option<String>>)>,
) {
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

    // ── The app and the way out ──────────────────────────────────────────
    ui_kit::row(ui_b, |ui| {
        ui.label(
            egui::RichText::new(app.name.as_str())
                .font(crate::fonts::medium(17.0))
                .color(dc.title),
        );
        ui.with_layout(ui_kit::end_layout(), |ui| {
            if ui_kit::icon_button(ui, dc, Icon::Close, tr("Close")).clicked() {
                ed.closing = true;
            }
        });
    });
    ui_b.add_space(12.0);

    // ── The preview ──────────────────────────────────────────────────────
    let choice = saved.apps.get(&app.key).cloned().unwrap_or_default();
    if let Choice::Glyph(g) = &choice {
        ed.want(&g.icon, g.palette);
    }
    let (stage, _) = ui_b.allocate_exact_size(vec2(w, 176.0), Sense::hover());
    let p = ui_b.painter().clone();
    p.rect_filled(stage, CornerRadius::same(16), dc.inset);
    let spot = Rect::from_center_size(stage.center(), vec2(128.0, 128.0));
    let dark = saved.dark();
    let global = saved.look_now();
    let key = format!("big|{}|{dark}", choice_stamp(&choice, &global));
    let pending = matches!(&choice, Choice::Glyph(g) if ed.svg(&g.icon).is_none());
    let svg = match &choice {
        Choice::Glyph(g) => ed.svg(&g.icon),
        _ => None,
    };
    let big = ed.big.clone();
    let id = ed.texture(&ctx, key, || match &choice {
        Choice::Follow => Some(icon_looks::restyle(&big, &global)),
        Choice::Look(l) => Some(icon_looks::restyle(&big, l)),
        Choice::Picture(path) => icon_looks::load_picture(std::path::Path::new(path))
            .map(|i| icon_looks::square(&i, BIG))
            .or(Some(big.clone())),
        Choice::Glyph(g) => glyph_icon::picture(svg.as_deref()?, g, dark, BIG),
    });
    match id {
        Some(id) => {
            p.image(id, spot, UV, Color32::WHITE);
        }
        None if pending => {
            ui_b.put(
                Rect::from_center_size(stage.center(), vec2(24.0, 24.0)),
                egui::Spinner::new(),
            );
        }
        None => {}
    }
    ui_b.add_space(14.0);

    // ── The four ways ────────────────────────────────────────────────────
    ui_b.allocate_ui_with_layout(
        vec2(w, ui_kit::CONTROL_H),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            let tabs = [
                (Tab::Original, tr("Original")),
                (Tab::Ready, tr("Ready look")),
                (Tab::Library, tr("Icon library")),
                (Tab::Picture, tr("Your picture")),
            ];
            let tabs = if ui_kit::rtl() {
                [tabs[3], tabs[2], tabs[1], tabs[0]]
            } else {
                tabs
            };
            ui_kit::segmented(ui, dc, &mut ed.tab, &tabs);
        },
    );
    ui_b.add_space(14.0);

    egui::ScrollArea::vertical()
        .id_salt("apps-sheet-body")
        .auto_shrink([false, false])
        .show(ui_b, |ui| {
            ui.set_width(w);
            ui.with_layout(ui_kit::text_layout(), |ui| match ed.tab {
                Tab::Original => original_tab(ui, dc, app, saved, &choice),
                Tab::Ready => ready_tab(ui, dc, ed, app, saved, &choice),
                Tab::Library => library_tab(ui, dc, ed, app, saved, &choice),
                Tab::Picture => picture_tab(ui, dc, app, &choice, picking),
            });
            ui.add_space(12.0);
        });

    // ── Same as all, and done ────────────────────────────────────────────
    let p = ui.painter().clone();
    p.line_segment(
        [foot.left_top(), foot.right_top()],
        Stroke::new(1.0, dc.card_border),
    );
    let mut foot_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(foot.shrink2(vec2(PAD, 14.0)))
            .layout(ui_kit::row_layout()),
    );
    let follows = choice == Choice::Follow;
    let same = foot_ui
        .add_enabled_ui(!follows, |ui| {
            theme::dialog_btn_secondary(ui, tr("Same as all apps"), dc)
        })
        .inner;
    if same.clicked() {
        saved.apps.remove(&app.key);
    }
    foot_ui.with_layout(ui_kit::end_layout(), |ui| {
        if theme::dialog_btn_primary(ui, tr("Done")).clicked() {
            ed.closing = true;
        }
    });
}

fn choice_stamp(c: &Choice, global: &Look) -> String {
    match c {
        Choice::Follow => format!("f{}", global.stamp()),
        Choice::Look(l) => format!("o{}", l.stamp()),
        Choice::Picture(p) => format!("p{p}"),
        Choice::Glyph(g) => format!("g{}", g.stamp()),
    }
}

fn note(ui: &mut egui::Ui, dc: &DialogColors, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).size(12.5).color(dc.muted)).wrap());
}

fn original_tab(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    app: &App,
    saved: &mut Saved,
    choice: &Choice,
) {
    note(
        ui,
        dc,
        tr("The app's own icon, whatever look the other apps wear."),
    );
    ui.add_space(12.0);
    let on = matches!(choice, Choice::Look(l) if l.mode == Mode::Original);
    if on {
        ui_kit::status(ui, ui_kit::C_GOOD, tr("In use"));
    } else if theme::dialog_btn_primary(ui, tr("Use its own icon")).clicked() {
        let look = Look {
            mode: Mode::Original,
            ..saved.look
        };
        saved.apps.insert(app.key.clone(), Choice::Look(look));
    }
}

fn ready_tab(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    ed: &mut Editor,
    app: &App,
    saved: &mut Saved,
    choice: &Choice,
) {
    let ctx = ui.ctx().clone();
    let modes = [Mode::Dark, Mode::Clear, Mode::ClearDark, Mode::Tinted];
    let w = ui.available_width();
    let gap = 10.0;
    let tw = (w - gap * 3.0) / 4.0;
    let (row, _) = ui.allocate_exact_size(vec2(w, tw + 28.0), Sense::hover());
    let rtl = ui_kit::rtl();
    let base = match choice {
        Choice::Look(l) => *l,
        _ => saved.look,
    };
    for (i, mode) in modes.iter().enumerate() {
        let k = if rtl { 3 - i } else { i } as f32;
        let tile = Rect::from_min_size(pos2(row.left() + k * (tw + gap), row.top()), vec2(tw, tw));
        let resp = ui
            .interact(tile, ui.scope_id().with(("ready", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let look = Look {
            mode: *mode,
            ..base
        };
        let chosen = matches!(choice, Choice::Look(l) if l.mode == *mode);
        let p = ui.painter().clone();
        let bg = if *mode == Mode::Clear {
            Color32::from_rgb(120, 122, 130)
        } else {
            Color32::from_rgb(18, 18, 22)
        };
        p.rect_filled(tile, CornerRadius::same(14), bg);
        let big = ed.big.clone();
        if let Some(id) = ed.texture(&ctx, format!("ready|{}", look.stamp()), || {
            Some(icon_looks::restyle(&big, &look))
        }) {
            p.image(id, tile.shrink(tw * 0.16), UV, Color32::WHITE);
        }
        if chosen {
            p.rect_stroke(
                tile.expand(3.0),
                CornerRadius::same(17),
                Stroke::new(2.5, ACCENT),
                StrokeKind::Outside,
            );
        } else if resp.hovered() {
            p.rect_stroke(
                tile,
                CornerRadius::same(14),
                Stroke::new(1.0, dc.muted),
                StrokeKind::Outside,
            );
        }
        p.text(
            pos2(tile.center().x, tile.bottom() + 16.0),
            egui::Align2::CENTER_CENTER,
            tr(mode.name()),
            crate::fonts::medium(12.5),
            if chosen { dc.title } else { dc.muted },
        );
        if resp.clicked() {
            saved.apps.insert(app.key.clone(), Choice::Look(look));
        }
    }
    if let Choice::Look(l) = choice {
        if l.mode == Mode::Tinted {
            let mut look = *l;
            ui.add_space(10.0);
            crate::windows::apps_page::hue_slider(ui, dc, &mut look.hue);
            ui.add_space(8.0);
            crate::windows::apps_page::strength_slider(ui, dc, look.hue, &mut look.strength);
            if look != *l {
                saved.apps.insert(app.key.clone(), Choice::Look(look));
            }
        }
    }
    ui.add_space(10.0);
    note(
        ui,
        dc,
        tr("The app's own icon, redrawn. Other apps keep the look chosen for all."),
    );
}

fn library_tab(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    ed: &mut Editor,
    app: &App,
    saved: &mut Saved,
    choice: &Choice,
) {
    let ctx = ui.ctx().clone();
    let w = ui.available_width();
    // A shape is chosen: its colours and tile are one click away.
    if let Choice::Glyph(g) = choice {
        ui.allocate_ui_with_layout(
            vec2(w, ui_kit::CONTROL_H),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                let panes = [
                    (Pane::Shapes, tr("Shapes")),
                    (Pane::Colours, tr("Colours and tile")),
                ];
                let panes = if ui_kit::rtl() {
                    [panes[1], panes[0]]
                } else {
                    panes
                };
                ui_kit::segmented(ui, dc, &mut ed.pane, &panes);
            },
        );
        ui.add_space(12.0);
        if ed.pane == Pane::Colours {
            colours_pane(ui, dc, ed, app, saved, g);
            return;
        }
    } else {
        ed.pane = Pane::Shapes;
    }
    // The library is searched in English.
    let field = egui::Frame::new()
        .fill(dc.inset)
        .stroke(Stroke::new(1.0, dc.card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(w - 26.0);
            ui.add(
                egui::TextEdit::singleline(&mut ed.query)
                    .frame(egui::Frame::NONE)
                    .hint_text(tr("Search shapes, in English"))
                    .text_color(dc.text)
                    .desired_width(f32::INFINITY),
            )
        })
        .inner;
    if field.changed() {
        ed.typed = Some(Instant::now());
        ed.auto = false;
    }
    ui.add_space(10.0);

    let chosen = match choice {
        Choice::Glyph(g) => Some(g.icon.clone()),
        _ => None,
    };
    let mut hits: Vec<Hit> = match &ed.search {
        Search::Idle => {
            note(ui, dc, tr("Type a name to find shapes for this app."));
            return;
        }
        Search::Waiting => {
            ui_kit::row(ui, |ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(tr("Searching…"))
                        .size(12.5)
                        .color(dc.muted),
                );
            });
            return;
        }
        Search::Failed(why) => {
            note(
                ui,
                dc,
                tr(match why {
                    Failed::Offline => {
                        "The icon library can't be reached right now. The shapes you already chose keep working."
                    }
                    Failed::Unreadable => {
                        "The icon library answered with something unexpected. Try again in a moment."
                    }
                }),
            );
            return;
        }
        Search::Found(hits) if hits.is_empty() => {
            note(ui, dc, tr("No shapes with that name. Try another word."));
            return;
        }
        Search::Found(hits) => hits.clone(),
    };
    // A shape that could not be had (the library can't be reached and it
    // is not kept here) is not offered.
    hits.retain(|h| !matches!(ed.svgs.get(&h.id), Some(Svg::Failed)));
    if hits.is_empty() {
        note(
            ui,
            dc,
            tr("The icon library can't be reached right now. The shapes you already chose keep working."),
        );
        return;
    }

    if let Some(n) = ed.dev_pick.take() {
        if let Some(hit) = hits.get(n) {
            saved
                .apps
                .insert(app.key.clone(), Choice::Glyph(first_glyph(hit, app)));
        }
    }

    let searched = ed.words();
    if ed.auto && ed.step > 0 {
        // The full name found nothing: say what the shapes are for.
        note(
            ui,
            dc,
            &trf("{} shapes for “{}”", &[&hits.len(), &searched]),
        );
    } else {
        note(ui, dc, &trf("{} shapes", &[&hits.len()]));
    }
    ui.add_space(8.0);

    let per_row = 5usize;
    let gap = 8.0;
    let cell = (w - gap * (per_row as f32 - 1.0)) / per_row as f32;
    let shown = ed.shown.min(hits.len());
    let rows = shown.div_ceil(per_row);
    let (area, _) =
        ui.allocate_exact_size(vec2(w, rows as f32 * (cell + gap) - gap), Sense::hover());
    let rtl = ui_kit::rtl();
    let mut waiting = false;
    let mut first_row_ready = true;
    for (i, hit) in hits.iter().take(shown).enumerate() {
        let (r, c) = (i / per_row, i % per_row);
        let c = if rtl { per_row - 1 - c } else { c };
        let slot = Rect::from_min_size(
            pos2(
                area.left() + c as f32 * (cell + gap),
                area.top() + r as f32 * (cell + gap),
            ),
            vec2(cell, cell),
        );
        if !ui.is_rect_visible(slot) {
            continue;
        }
        // The end is in view: more next frame.
        if i + 1 == shown && shown < hits.len() {
            ed.shown += PAGE;
            ctx.request_repaint();
        }
        let resp = ui
            .interact(slot, ui.scope_id().with(("hit", &hit.id)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let p = ui.painter().clone();
        let is_chosen = chosen.as_deref() == Some(hit.id.as_str());
        p.rect_filled(
            slot,
            CornerRadius::same(12),
            if resp.hovered() { dc.inner } else { dc.card },
        );
        p.rect_stroke(
            slot,
            CornerRadius::same(12),
            if is_chosen {
                Stroke::new(2.0, ACCENT)
            } else {
                Stroke::new(1.0, dc.card_border)
            },
            StrokeKind::Inside,
        );
        ed.want(&hit.id, hit.palette);
        // The loader's picture (white, tinted here to the page's ink); one
        // let go to save memory is drawn again from the shape.
        let svg = ed.svg(&hit.id);
        let white = (!hit.palette).then_some([255, 255, 255]);
        let thumb = ed.texture(&ctx, format!("thumb|{}", hit.id), || {
            glyph_icon::draw_svg(svg.as_deref()?, white, THUMB)
        });
        match thumb {
            Some(id) => {
                p.image(
                    id,
                    Rect::from_center_size(slot.center(), vec2(34.0, 34.0)),
                    UV,
                    if hit.palette {
                        Color32::WHITE
                    } else {
                        dc.title
                    },
                );
            }
            None => {
                // On its way: a soft block that breathes, each a little
                // after the one before.
                waiting = true;
                first_row_ready &= i >= per_row;
                let beat = (ctx.input(|inp| inp.time) * 3.2 - i as f64 * 0.35).sin() as f32;
                p.rect_filled(
                    Rect::from_center_size(slot.center(), vec2(30.0, 30.0)),
                    CornerRadius::same(9),
                    dc.inner.gamma_multiply(0.55 + 0.25 * beat),
                );
            }
        }
        let name = hit.id.split_once(':').map_or(hit.id.as_str(), |(_, n)| n);
        let resp = resp.on_hover_text(format!("{name} · {} · {}", hit.set, hit.licence));
        if resp.clicked() {
            // Another shape keeps the colours already chosen.
            let glyph = match choice {
                Choice::Glyph(g) if g.palette == hit.palette => Glyph {
                    icon: hit.id.clone(),
                    ..g.clone()
                },
                _ => first_glyph(hit, app),
            };
            saved.apps.insert(app.key.clone(), Choice::Glyph(glyph));
        }
    }
    if waiting {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
    if first_row_ready && ed.first_row.is_none() {
        // The first row is all there: how long since the words changed.
        let took = ed.asked_at.elapsed();
        ed.first_row = Some(took);
        if cfg!(debug_assertions) {
            if let Some(file) = std::env::var_os("TZT_RIG_APP_TIMING") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
                {
                    let _ = writeln!(
                        f,
                        "{searched}\t{} ms\t{} shapes",
                        took.as_millis(),
                        hits.len()
                    );
                }
            }
        }
    }
    ui.add_space(10.0);
    note(
        ui,
        dc,
        tr("Shapes from Iconify's open collections (MIT, Apache 2.0, CC0, ISC). A shape you choose is kept on this PC."),
    );
}

/// A row: what it sets at the start, the control at the end.
fn setting(ui: &mut egui::Ui, dc: &DialogColors, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 40.0),
        ui_kit::row_layout(),
        |ui| {
            ui.label(
                egui::RichText::new(label)
                    .font(crate::fonts::medium(13.5))
                    .color(dc.title),
            );
            ui.with_layout(ui_kit::end_layout(), add);
        },
    );
}

fn knob(p: &egui::Painter, at: egui::Pos2, fill: Color32) {
    p.circle_filled(at, 9.0, Color32::WHITE);
    p.circle_filled(at, 7.0, fill);
    p.circle_stroke(at, 9.0, Stroke::new(1.0, Color32::from_black_alpha(90)));
}

/// A bar painted with `at` from 0 to 1; drag to choose. `true` when the
/// value moved.
fn mix_bar(ui: &mut egui::Ui, value: &mut f32, at: impl Fn(f32) -> Color32) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click_and_drag());
    let bar = rect.shrink2(vec2(12.0, 7.0));
    let p = ui.painter();
    let steps = 32;
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = egui::lerp(bar.left()..=bar.right(), t);
        let c = at(t);
        mesh.colored_vertex(pos2(x, bar.top()), c);
        mesh.colored_vertex(pos2(x, bar.bottom()), c);
        if i > 0 {
            let k = (i * 2) as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(mesh));
    let before = *value;
    if let Some(pos) = resp.interact_pointer_pos() {
        *value = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
    }
    let x = egui::lerp(bar.left()..=bar.right(), *value);
    knob(p, pos2(x, bar.center().y), at(*value));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    *value != before
}

fn hsv(c: [u8; 3]) -> [f32; 3] {
    let h = egui::ecolor::Hsva::from_srgb(c);
    [h.h, h.s, h.v]
}

fn from_hsv(m: [f32; 3]) -> [u8; 3] {
    egui::ecolor::Hsva::new(m[0], m[1], m[2], 1.0).to_srgb()
}

fn paint(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// The ready colours: white, near-black, the app's own, then six clear ones.
fn ready_colours(own: Option<[u8; 3]>) -> Vec<[u8; 3]> {
    let mut list = vec![[255, 255, 255], [28, 28, 30]];
    list.extend(own);
    list.extend([
        [10, 132, 255],
        [124, 108, 255],
        [255, 55, 95],
        [255, 159, 10],
        [48, 209, 88],
    ]);
    list.dedup();
    list
}

/// One of a glyph's colours: ready ones, and a last dot that opens three
/// bars to mix any colour.
fn colour_row(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    ed: &mut Editor,
    part: Part,
    label: &str,
    value: &mut [u8; 3],
    own: Option<[u8; 3]>,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let rtl = ui_kit::rtl();
    let p = ui.painter().clone();
    let (tx, align) = if rtl {
        (rect.right(), egui::Align2::RIGHT_CENTER)
    } else {
        (rect.left(), egui::Align2::LEFT_CENTER)
    };
    p.text(
        pos2(tx, rect.center().y),
        align,
        label,
        crate::fonts::medium(13.5),
        dc.title,
    );
    let ready = ready_colours(own);
    let n = ready.len() + 1;
    let mixing = matches!(ed.mixing, Some((m, _)) if m == part);
    for i in 0..n {
        let off = (n - 1 - i) as f32 * 28.0 + 13.0;
        let x = if rtl {
            rect.left() + off
        } else {
            rect.right() - off
        };
        let c = pos2(x, rect.center().y);
        let hit = Rect::from_center_size(c, vec2(26.0, 26.0));
        let resp = ui
            .interact(hit, ui.scope_id().with((label, i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let chosen = if let Some(col) = ready.get(i) {
            p.circle_filled(c, 9.0, paint(*col));
            p.circle_stroke(c, 9.0, Stroke::new(1.0, dc.card_border));
            if resp.clicked() {
                *value = *col;
                if mixing {
                    ed.mixing = None;
                }
            }
            !mixing && *value == *col
        } else {
            // Every colour, in a ring: mix your own.
            let mut fan = egui::Mesh::default();
            fan.colored_vertex(c, Color32::WHITE);
            let steps = 24u32;
            for k in 0..=steps {
                let a = k as f32 / steps as f32;
                let (s, co) = (a * std::f32::consts::TAU).sin_cos();
                fan.colored_vertex(c + vec2(co, s) * 9.0, paint(from_hsv([a, 0.85, 1.0])));
                if k > 0 {
                    fan.add_triangle(0, k, k + 1);
                }
            }
            p.add(egui::Shape::mesh(fan));
            if resp.clicked() {
                ed.mixing = if mixing {
                    None
                } else {
                    Some((part, hsv(*value)))
                };
            }
            resp.on_hover_text(tr("Any colour"));
            mixing || !ready.contains(value)
        };
        if chosen {
            p.circle_stroke(c, 12.5, Stroke::new(2.0, ACCENT));
        }
    }
    if let Some((m, mut mix)) = ed.mixing {
        if m == part {
            let mut moved = mix_bar(ui, &mut mix[0], |t| {
                paint(from_hsv([t.min(0.999), 1.0, 1.0]))
            });
            mix[0] = mix[0].min(0.999);
            let [h, s, v] = mix;
            moved |= mix_bar(ui, &mut mix[1], |t| paint(from_hsv([h, t, v.max(0.35)])));
            let s = mix[1].max(s.min(mix[1]));
            moved |= mix_bar(ui, &mut mix[2], |t| paint(from_hsv([h, s, t])));
            if moved {
                *value = from_hsv(mix);
            }
            ed.mixing = Some((m, mix));
            ui.add_space(6.0);
        }
    }
}

/// How the chosen shape is drawn: its colour, its tile and its size.
fn colours_pane(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    ed: &mut Editor,
    app: &App,
    saved: &mut Saved,
    g: &Glyph,
) {
    let own = icon_looks::main_colour(&app.icon);
    let mut n = g.clone();
    if n.palette {
        note(
            ui,
            dc,
            tr("This shape is a logo and keeps its own colours."),
        );
        ui.add_space(6.0);
    } else {
        colour_row(
            ui,
            dc,
            ed,
            Part::Symbol,
            tr("Shape colour"),
            &mut n.colour,
            own,
        );
    }
    setting(ui, dc, tr("Tile"), |ui| {
        let shapes = [
            (Shape::Squircle, tr(Shape::Squircle.name())),
            (Shape::Circle, tr(Shape::Circle.name())),
            (Shape::None, tr(Shape::None.name())),
        ];
        let shapes = if ui_kit::rtl() {
            [shapes[2], shapes[1], shapes[0]]
        } else {
            shapes
        };
        ui_kit::segmented(ui, dc, &mut n.shape, &shapes);
    });
    if n.shape != Shape::None {
        colour_row(ui, dc, ed, Part::Tile, tr("Tile colour"), &mut n.back, own);
        let mut two = n.back2.is_some();
        setting(ui, dc, tr("Two colours"), |ui| {
            ui_kit::toggle(ui, dc, &mut two);
        });
        if two {
            // The second colour starts as a deeper shade of the first.
            let mut lower = n.back2.unwrap_or_else(|| {
                let [h, s, v] = hsv(n.back);
                from_hsv([h, s, v * 0.62])
            });
            colour_row(ui, dc, ed, Part::Lower, tr("Lower colour"), &mut lower, own);
            n.back2 = Some(lower);
        } else {
            n.back2 = None;
            if matches!(ed.mixing, Some((Part::Lower, _))) {
                ed.mixing = None;
            }
        }
    } else if matches!(ed.mixing, Some((Part::Tile | Part::Lower, _))) {
        ed.mixing = None;
    }
    let mut size = f64::from(n.size);
    setting(ui, dc, tr("Size"), |ui| {
        ui_kit::slider_pct(ui, dc, &mut size, 0.3..=1.0);
    });
    n.size = size as f32;
    if n != *g {
        saved.apps.insert(app.key.clone(), Choice::Glyph(n));
    }
}

fn picture_tab(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    app: &App,
    choice: &Choice,
    picking: &mut Option<(String, mpsc::Receiver<Option<String>>)>,
) {
    note(
        ui,
        dc,
        tr("Any picture or icon file from this PC. A square one fits best."),
    );
    ui.add_space(12.0);
    if let Choice::Picture(path) = choice {
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        ui.label(egui::RichText::new(name).size(13.0).color(dc.text));
        ui.add_space(10.0);
    }
    let label = if matches!(choice, Choice::Picture(_)) {
        tr("Choose another picture…")
    } else {
        tr("Choose a picture…")
    };
    if theme::dialog_btn_primary(ui, label).clicked() && picking.is_none() {
        let rx = crate::app_icons::pick_icon(tr("VANTA"), ui.ctx().clone());
        *picking = Some((app.key.clone(), rx));
    }
}
