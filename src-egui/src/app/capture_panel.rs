//! The capture panel (Alt+X by default), laid out like the NVIDIA app's
//! overlay: a tall panel on the left edge of the main screen with the
//! gallery of the latest captures, recording, the instant replay, a
//! screenshot, the screen's colour filters, the microphone and the
//! performance overlay — and its own settings pages (shortcuts, overlay,
//! notices, sound, video, files), which slide in inside the panel.
//!
//! Esc, the shortcut again, or a click back in the game closes it. The
//! window is made hidden and shown only once it is truly see-through (see
//! `app::popup`), so no blank frame ever shows.

use crate::TztRigApp;
use eframe::egui;
use std::time::{Duration, Instant};
use tzt_core::settings::Settings;
use tzt_core::shortcut::Action;
use tzt_rig::capture_link::{self, Request};
use tzt_rig::gallery;
use tzt_rig::i18n::{tr, trf};
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::windows::capture_page::clock;

const ID: &str = "capture-panel";
const TITLE: &str = "VANTA \u{2014} Capture";
const WIDTH: f32 = 512.0;
/// The panel: near-black graphite, as the NVIDIA app's.
const BG: egui::Color32 = egui::Color32::from_rgb(32, 32, 34);
const LINE: egui::Color32 = egui::Color32::from_rgb(58, 58, 62);
const SUB: egui::Color32 = egui::Color32::from_rgb(150, 150, 160);
const TEXT: egui::Color32 = egui::Color32::from_rgb(238, 238, 242);
/// The brand's violet, for what is on.
const ACCENT: egui::Color32 = egui::Color32::from_rgb(124, 108, 255);
const RED: egui::Color32 = egui::Color32::from_rgb(255, 69, 58);
const ROW_H: f32 = 72.0;
const HEAD_H: f32 = 58.0;
/// How long a page takes to slide in.
const SLIDE: f32 = 0.2;

/// The panel's pages: the main one and its settings.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum Page {
    #[default]
    Main,
    Settings,
    Shortcuts,
    Overlay,
    Notices,
    Sound,
    Video,
    Files,
    Filters,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Main => "VANTA",
            Page::Settings => "Settings",
            Page::Shortcuts => "Shortcuts",
            Page::Overlay => "Performance overlay",
            Page::Notices => "Notifications",
            Page::Sound => "Sound",
            Page::Video => "Video capture",
            Page::Files => "Files and disk space",
            Page::Filters => "Game filters",
        }
    }

    /// The page the back arrow goes to.
    fn parent(self) -> Page {
        match self {
            Page::Main | Page::Settings | Page::Filters => Page::Main,
            _ => Page::Settings,
        }
    }
}

/// Panel state.
#[derive(Default)]
pub(crate) struct CapturePanel {
    pub open: bool,
    /// Frames shown: focus is only checked once the window had it.
    frames: u32,
    focused_once: bool,
    opened_at: Option<Instant>,
    pub(crate) page: Page,
    /// When the page last changed, and which way it slid (+1 deeper).
    page_at: Option<(Instant, f32)>,
    gallery: gallery::Shared,
    /// The first gallery picture shown in the strip.
    gallery_from: usize,
    /// The gallery's pictures as textures, matched to their files.
    pictures: Vec<(std::path::PathBuf, Option<egui::TextureHandle>)>,
    reveal: super::popup::Reveal,
    /// The clip or screenshot open in the panel.
    viewer: Option<Viewer>,
    /// The window spans the whole screen (the viewer is open beside the
    /// panel), as last sized.
    wide: bool,
    /// Opens the newest capture once the gallery is read (a debug switch,
    /// `TZT_RIG_OPEN_PANEL=viewer`).
    pub(crate) open_first: bool,
}

/// A picture's pixels (RGBA, width, height), filled in by a thread.
type PictureSlot = std::sync::Arc<std::sync::Mutex<Option<(Vec<u8>, u32, u32)>>>;

/// A clip or screenshot open in the panel: a video plays (with sound), a
/// picture shows at full size.
pub(crate) struct Viewer {
    index: usize,
    path: std::path::PathBuf,
    player: Option<tzt_rig::media_player::Player>,
    texture: Option<egui::TextureHandle>,
    serial: u64,
    /// A picture's pixels at full size, once read.
    image: PictureSlot,
    image_shown: bool,
    confirm_delete: bool,
    muted: bool,
    /// The sound's level, 0…1.
    volume: f32,
    /// The clip's size in pixels, once its first frame came.
    size: Option<(u32, u32)>,
}

impl Viewer {
    fn open(index: usize, item: &gallery::Item, ctx: &egui::Context) -> Self {
        let image = std::sync::Arc::new(std::sync::Mutex::new(None));
        let player = if item.video {
            Some(tzt_rig::media_player::Player::open(
                item.path.clone(),
                (1280, 720),
                ctx.clone(),
            ))
        } else {
            let into = std::sync::Arc::clone(&image);
            let path = item.path.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("viewer-picture".into())
                .spawn(move || {
                    if let Ok(img) = image::open(&path) {
                        // Plenty for the panel; a 4K screenshot stays sharp.
                        let img = img.thumbnail(1600, 1600).to_rgba8();
                        let (w, h) = img.dimensions();
                        *into
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some((img.into_raw(), w, h));
                        ctx.request_repaint();
                    }
                });
            None
        };
        Self {
            index,
            path: item.path.clone(),
            player,
            texture: None,
            serial: 0,
            image,
            image_shown: false,
            confirm_delete: false,
            muted: false,
            volume: 1.0,
            size: None,
        }
    }
}

/// A setting changed from the panel: written now, or (a slider being
/// dragged) only once it is let go.
type Edit = (bool, Box<dyn Fn(&mut Settings)>);

/// The panel's line icons, drawn so they match at every size.
#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Gallery,
    Record,
    Replay,
    Camera,
    Mic,
    Stats,
    Gear,
    Close,
    Play,
    Stop,
    Chevron,
    Back,
    Filter,
    Folder,
    Bell,
    Keys,
    Sound,
    Video,
    Bin,
}

fn icon(p: &egui::Painter, c: egui::Pos2, r: f32, which: Icon, color: egui::Color32) {
    let st = egui::Stroke::new(1.6, color);
    let at = |x: f32, y: f32| c + egui::vec2(x * r, y * r);
    let rect = |w: f32, h: f32| egui::Rect::from_center_size(c, egui::vec2(w * r, h * r));
    match which {
        Icon::Gallery => {
            p.rect_stroke(rect(1.8, 1.4), 2.0, st, egui::StrokeKind::Middle);
            p.line_segment([at(-0.9, 0.35), at(-0.3, -0.15)], st);
            p.line_segment([at(-0.3, -0.15), at(0.2, 0.3)], st);
            p.line_segment([at(0.05, 0.15), at(0.45, -0.2)], st);
            p.line_segment([at(0.45, -0.2), at(0.9, 0.3)], st);
        }
        Icon::Record => {
            p.circle_stroke(c, 0.9 * r, st);
            p.circle_filled(c, 0.38 * r, color);
        }
        Icon::Replay => {
            let pts: Vec<_> = (0..=20)
                .map(|i| {
                    let a = -2.4 + 4.6 * i as f32 / 20.0;
                    at(0.85 * a.cos(), 0.85 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            p.line_segment([at(-0.62, -0.6), at(-0.62, -0.15)], st);
            p.line_segment([at(-0.62, -0.6), at(-0.2, -0.62)], st);
            p.line_segment([c, at(0.0, -0.45)], st);
            p.line_segment([c, at(0.3, 0.15)], st);
        }
        Icon::Camera => {
            p.rect_stroke(
                rect(1.8, 1.25).translate(egui::vec2(0.0, 0.1 * r)),
                2.0,
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([at(-0.35, -0.53), at(-0.2, -0.75)], st);
            p.line_segment([at(-0.2, -0.75), at(0.2, -0.75)], st);
            p.line_segment([at(0.2, -0.75), at(0.35, -0.53)], st);
            p.circle_stroke(at(0.0, 0.1), 0.38 * r, st);
        }
        Icon::Mic => {
            p.rect_stroke(
                egui::Rect::from_center_size(at(0.0, -0.25), egui::vec2(0.6 * r, 1.0 * r)),
                (0.3 * r) as u8,
                st,
                egui::StrokeKind::Middle,
            );
            let pts: Vec<_> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 12.0;
                    at(-0.6 * a.cos(), 0.1 + 0.5 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            p.line_segment([at(0.0, 0.6), at(0.0, 0.9)], st);
        }
        Icon::Stats => {
            for (i, h) in [0.6f32, 1.2, 0.9].iter().enumerate() {
                let x = -0.55 + 0.55 * i as f32;
                p.line_segment([at(x, 0.8), at(x, 0.8 - h)], egui::Stroke::new(2.2, color));
            }
        }
        Icon::Gear => {
            p.circle_stroke(c, 0.5 * r, st);
            p.circle_stroke(c, 0.18 * r, st);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                p.line_segment(
                    [
                        at(0.5 * a.cos(), 0.5 * a.sin()),
                        at(0.8 * a.cos(), 0.8 * a.sin()),
                    ],
                    egui::Stroke::new(2.0, color),
                );
            }
        }
        Icon::Close => {
            p.line_segment([at(-0.6, -0.6), at(0.6, 0.6)], st);
            p.line_segment([at(0.6, -0.6), at(-0.6, 0.6)], st);
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![at(-0.45, -0.7), at(0.7, 0.0), at(-0.45, 0.7)],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(rect(1.1, 1.1), 2.0, color);
        }
        Icon::Chevron => {
            let d = if tzt_rig::windows::ui_kit::rtl() {
                -1.0
            } else {
                1.0
            };
            p.line_segment([at(-0.25 * d, -0.55), at(0.3 * d, 0.0)], st);
            p.line_segment([at(0.3 * d, 0.0), at(-0.25 * d, 0.55)], st);
        }
        Icon::Back => {
            let d = if tzt_rig::windows::ui_kit::rtl() {
                -1.0
            } else {
                1.0
            };
            p.line_segment([at(0.7 * d, 0.0), at(-0.7 * d, 0.0)], st);
            p.line_segment([at(-0.7 * d, 0.0), at(-0.15 * d, -0.55)], st);
            p.line_segment([at(-0.7 * d, 0.0), at(-0.15 * d, 0.55)], st);
        }
        Icon::Filter => {
            p.circle_stroke(at(-0.25, -0.15), 0.5 * r, st);
            p.circle_stroke(at(0.25, -0.15), 0.5 * r, st);
            p.circle_stroke(at(0.0, 0.3), 0.5 * r, st);
        }
        Icon::Bin => {
            // A lid with its handle, and the bin with two lines.
            p.line_segment([at(-0.85, -0.6), at(0.85, -0.6)], st);
            p.line_segment([at(-0.3, -0.6), at(-0.3, -0.85)], st);
            p.line_segment([at(-0.3, -0.85), at(0.3, -0.85)], st);
            p.line_segment([at(0.3, -0.85), at(0.3, -0.6)], st);
            p.add(egui::Shape::closed_line(
                vec![at(-0.65, -0.6), at(0.65, -0.6), at(0.5, 0.9), at(-0.5, 0.9)],
                st,
            ));
            p.line_segment([at(-0.2, -0.25), at(-0.2, 0.55)], st);
            p.line_segment([at(0.2, -0.25), at(0.2, 0.55)], st);
        }
        Icon::Folder => {
            p.add(egui::Shape::closed_line(
                vec![
                    at(-0.85, -0.6),
                    at(-0.25, -0.6),
                    at(-0.05, -0.4),
                    at(0.85, -0.4),
                    at(0.85, 0.65),
                    at(-0.85, 0.65),
                ],
                st,
            ));
        }
        Icon::Bell => {
            let pts: Vec<_> = (0..=14)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / 14.0;
                    at(-0.55 * a.cos(), -0.05 - 0.6 * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, st));
            p.line_segment([at(-0.55, -0.05), at(-0.7, 0.45)], st);
            p.line_segment([at(0.55, -0.05), at(0.7, 0.45)], st);
            p.line_segment([at(-0.7, 0.45), at(0.7, 0.45)], st);
            p.circle_filled(at(0.0, 0.7), 0.14 * r, color);
        }
        Icon::Keys => {
            p.rect_stroke(rect(1.8, 1.2), 2.0, st, egui::StrokeKind::Middle);
            for (x, y) in [(-0.5, -0.2), (0.0, -0.2), (0.5, -0.2)] {
                p.circle_filled(at(x, y), 0.09 * r, color);
            }
            p.line_segment([at(-0.45, 0.25), at(0.45, 0.25)], st);
        }
        Icon::Sound => {
            p.add(egui::Shape::closed_line(
                vec![
                    at(-0.8, -0.25),
                    at(-0.45, -0.25),
                    at(-0.05, -0.65),
                    at(-0.05, 0.65),
                    at(-0.45, 0.25),
                    at(-0.8, 0.25),
                ],
                st,
            ));
            for k in [0.35f32, 0.6] {
                let pts: Vec<_> = (0..=10)
                    .map(|i| {
                        let a = -0.8 + 1.6 * i as f32 / 10.0;
                        at(0.1 + k * a.cos(), k * a.sin())
                    })
                    .collect();
                p.add(egui::Shape::line(pts, st));
            }
        }
        Icon::Video => {
            p.rect_stroke(
                egui::Rect::from_center_size(at(-0.2, 0.0), egui::vec2(1.2 * r, 1.0 * r)),
                2.0,
                st,
                egui::StrokeKind::Middle,
            );
            p.add(egui::Shape::closed_line(
                vec![
                    at(0.45, -0.2),
                    at(0.85, -0.45),
                    at(0.85, 0.45),
                    at(0.45, 0.2),
                ],
                st,
            ));
        }
    }
}

/// What is on a row's far end.
enum End {
    Chevron,
    Glyph(Icon, egui::Color32),
    Switch(bool),
    /// A value, with a chevron after it.
    Value(String),
    /// One of a few choices, between arrows.
    Choice(String),
    /// A running clock and a stop square (a recording).
    Live(String),
    Nothing,
}

fn side_x(r: egui::Rect, x: f32) -> f32 {
    if tzt_rig::windows::ui_kit::rtl() {
        r.right() - x
    } else {
        r.left() + x
    }
}

fn far_x(r: egui::Rect, x: f32) -> f32 {
    if tzt_rig::windows::ui_kit::rtl() {
        r.left() + x
    } else {
        r.right() - x
    }
}

fn near_align() -> egui::Align2 {
    if tzt_rig::windows::ui_kit::rtl() {
        egui::Align2::RIGHT_CENTER
    } else {
        egui::Align2::LEFT_CENTER
    }
}

fn far_align() -> egui::Align2 {
    if tzt_rig::windows::ui_kit::rtl() {
        egui::Align2::LEFT_CENTER
    } else {
        egui::Align2::RIGHT_CENTER
    }
}

/// Text cut to `width` with an ellipsis.
fn fit(p: &egui::Painter, text: &str, font: &egui::FontId, width: f32) -> String {
    let wide = |t: &str| p.layout_no_wrap(t.to_owned(), font.clone(), TEXT).size().x;
    if wide(text) <= width {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t: String = chars.iter().collect::<String>() + "…";
        if wide(&t) <= width {
            return t;
        }
    }
    String::new()
}

/// A switch, drawn at `c` (its centre).
fn paint_switch(ui: &egui::Ui, id: egui::Id, c: egui::Pos2, on: bool) {
    let t = ui.ctx().animate_bool_with_time(id, on, 0.14);
    let r = egui::Rect::from_center_size(c, egui::vec2(40.0, 23.0));
    let p = ui.painter();
    let off = egui::Color32::from_gray(64);
    p.rect_filled(r, 12.0, off.lerp_to_gamma(ACCENT, t));
    let x = egui::lerp(r.left() + 11.5..=r.right() - 11.5, t);
    p.circle_filled(
        egui::pos2(x, c.y + 1.0),
        9.0,
        egui::Color32::from_black_alpha(60),
    );
    p.circle_filled(egui::pos2(x, c.y), 9.0, egui::Color32::WHITE);
}

/// One row: icon, title, a line under it, and what is on its end. The
/// whole row is the button.
fn row(ui: &mut egui::Ui, which: Option<Icon>, title: &str, sub: &str, end: End) -> egui::Response {
    let h = if sub.is_empty() { 56.0 } else { ROW_H };
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
    let hover = ui
        .ctx()
        .animate_bool_with_time(resp.id, resp.hovered(), 0.1);
    let p = ui.painter().clone();
    if hover > 0.0 {
        p.rect_filled(
            rect.shrink2(egui::vec2(8.0, 2.0)),
            10.0,
            egui::Color32::from_white_alpha((13.0 * hover) as u8),
        );
    }
    let text_x = if let Some(which) = which {
        icon(
            &p,
            egui::pos2(
                side_x(rect, 28.0),
                rect.center().y - if sub.is_empty() { 0.0 } else { 9.0 },
            ),
            10.5,
            which,
            TEXT,
        );
        side_x(rect, 56.0)
    } else {
        side_x(rect, 24.0)
    };
    // Room the end takes.
    let end_w = match &end {
        End::Nothing => 0.0,
        End::Chevron | End::Glyph(..) => 44.0,
        End::Switch(_) => 66.0,
        End::Value(_) | End::Choice(_) => 150.0,
        End::Live(_) => 110.0,
    };
    let indent = if tzt_rig::windows::ui_kit::rtl() {
        rect.right() - text_x
    } else {
        text_x - rect.left()
    };
    let room = rect.width() - indent - end_w - 8.0;
    let title_font = tzt_rig::fonts::medium(15.5);
    let sub_font = egui::FontId::proportional(13.0);
    let (ty, sy) = if sub.is_empty() {
        (rect.center().y, 0.0)
    } else {
        (rect.center().y - 10.0, rect.center().y + 12.0)
    };
    p.text(
        egui::pos2(text_x, ty),
        near_align(),
        fit(&p, tr(title), &title_font, room),
        title_font,
        TEXT,
    );
    if !sub.is_empty() {
        p.text(
            egui::pos2(text_x, sy),
            near_align(),
            fit(&p, sub, &sub_font, room),
            sub_font,
            SUB,
        );
    }
    let ex = far_x(rect, 30.0);
    let ec = egui::pos2(ex, rect.center().y);
    match end {
        End::Nothing => {}
        End::Chevron => icon(&p, ec, 7.0, Icon::Chevron, SUB),
        End::Glyph(g, color) => icon(&p, ec, 9.0, g, color),
        End::Switch(on) => {
            let c = egui::pos2(far_x(rect, 40.0), rect.center().y);
            paint_switch(ui, resp.id.with("switch"), c, on);
        }
        End::Value(v) => {
            icon(&p, ec, 6.0, Icon::Chevron, SUB);
            p.text(
                egui::pos2(far_x(rect, 46.0), rect.center().y),
                far_align(),
                v,
                egui::FontId::proportional(12.5),
                SUB,
            );
        }
        End::Choice(v) => {
            p.text(
                egui::pos2(far_x(rect, 24.0), rect.center().y),
                far_align(),
                v,
                tzt_rig::fonts::medium(13.0),
                TEXT,
            );
        }
        End::Live(t) => {
            icon(&p, ec, 7.0, Icon::Stop, RED);
            p.text(
                egui::pos2(far_x(rect, 48.0), rect.center().y),
                far_align(),
                t,
                tzt_rig::fonts::medium(13.0),
                RED,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small caps-like label over a group of rows.
fn section(ui: &mut egui::Ui, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
    ui.painter().text(
        egui::pos2(side_x(rect, 24.0), rect.bottom() - 10.0),
        near_align(),
        tr(text),
        tzt_rig::fonts::medium(12.0),
        SUB,
    );
}

/// A thin line between groups.
fn divider(ui: &mut egui::Ui) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 13.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.left() + 20.0, rect.center().y),
            egui::pos2(rect.right() - 20.0, rect.center().y),
        ],
        egui::Stroke::new(1.0, LINE),
    );
}

/// A note in small grey text.
fn note(ui: &mut egui::Ui, text: &str) {
    let w = ui.available_width() - 48.0;
    let galley = ui
        .painter()
        .layout(text.to_owned(), egui::FontId::proportional(12.0), SUB, w);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), galley.size().y + 14.0),
        egui::Sense::hover(),
    );
    let x = if tzt_rig::windows::ui_kit::rtl() {
        rect.right() - 24.0 - galley.size().x
    } else {
        rect.left() + 24.0
    };
    ui.painter()
        .galley(egui::pos2(x, rect.top() + 6.0), galley, SUB);
}

/// A slider row: the title and its value above, the track below. Returns
/// (changed, let go).
fn slider(
    ui: &mut egui::Ui,
    title: &str,
    value_text: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> (bool, bool) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 66.0), egui::Sense::hover());
    let p = ui.painter().clone();
    p.text(
        egui::pos2(side_x(rect, 24.0), rect.top() + 16.0),
        near_align(),
        tr(title),
        tzt_rig::fonts::medium(14.0),
        TEXT,
    );
    p.text(
        egui::pos2(far_x(rect, 24.0), rect.top() + 16.0),
        far_align(),
        value_text,
        tzt_rig::fonts::medium(13.0),
        SUB,
    );
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 24.0, rect.top() + 34.0),
        egui::pos2(rect.right() - 24.0, rect.top() + 56.0),
    );
    let resp = ui.interact(
        track,
        ui.scope_id().with(("slider", title)),
        egui::Sense::click_and_drag(),
    );
    let (lo, hi) = (*range.start(), *range.end());
    let rtl = tzt_rig::windows::ui_kit::rtl();
    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let mut t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
            if rtl {
                t = 1.0 - t;
            }
            let v = lo + t * (hi - lo);
            if (v - *value).abs() > f32::EPSILON {
                *value = v;
                changed = true;
            }
        }
    }
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let y = track.center().y;
    let x = if rtl {
        track.right() - t * track.width()
    } else {
        track.left() + t * track.width()
    };
    p.line_segment(
        [egui::pos2(track.left(), y), egui::pos2(track.right(), y)],
        egui::Stroke::new(4.0, egui::Color32::from_gray(58)),
    );
    let start = if rtl { track.right() } else { track.left() };
    p.line_segment(
        [egui::pos2(start, y), egui::pos2(x, y)],
        egui::Stroke::new(4.0, ACCENT),
    );
    let grow = ui
        .ctx()
        .animate_bool_with_time(resp.id, resp.hovered() || resp.dragged(), 0.1);
    p.circle_filled(
        egui::pos2(x, y + 1.0),
        9.0 + 2.0 * grow,
        egui::Color32::from_black_alpha(70),
    );
    p.circle_filled(egui::pos2(x, y), 8.0 + 2.0 * grow, egui::Color32::WHITE);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (changed, resp.drag_stopped() || resp.clicked())
}

/// One of a few choices, stepped with arrows on the row's end, as the
/// NVIDIA app's microphone row. Returns the new index.
fn choice(
    ui: &mut egui::Ui,
    which: Option<Icon>,
    title: &str,
    sub: &str,
    options: &[&str],
    at: usize,
) -> Option<usize> {
    let shown = format!("‹  {}  ›", tr(options.get(at).copied().unwrap_or("")));
    let r = row(ui, which, title, sub, End::Choice(shown.clone()));
    if r.clicked() && !options.is_empty() {
        // The arrow on the near side goes back; anywhere else, forward.
        // The near half of the value steps back; the far half forward.
        let w = ui
            .painter()
            .layout_no_wrap(shown.clone(), tzt_rig::fonts::medium(13.0), TEXT)
            .size()
            .x;
        let mid = far_x(r.rect, 24.0 + w / 2.0);
        let back = r.interact_pointer_pos().is_some_and(|pos| {
            if tzt_rig::windows::ui_kit::rtl() {
                pos.x > mid
            } else {
                pos.x < mid
            }
        });
        return Some(if back {
            (at + options.len() - 1) % options.len()
        } else {
            (at + 1) % options.len()
        });
    }
    None
}

/// The page's top: back arrow (or the name) and the close cross.
/// Returns (back, close, settings).
fn header(ui: &mut egui::Ui, page: Page) -> (bool, bool, bool) {
    let (head, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), HEAD_H),
        egui::Sense::hover(),
    );
    let p = ui.painter().clone();
    let mut back = false;
    let mut title_x = side_x(head, 24.0);
    if page != Page::Main {
        let r = egui::Rect::from_center_size(
            egui::pos2(side_x(head, 30.0), head.center().y),
            egui::vec2(34.0, 34.0),
        );
        let resp = ui.interact(r, ui.scope_id().with("back"), egui::Sense::click());
        if resp.hovered() {
            p.rect_filled(r, 8.0, egui::Color32::from_white_alpha(16));
        }
        icon(&p, r.center(), 8.0, Icon::Back, TEXT);
        back = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr("Back"))
            .clicked();
        title_x = side_x(head, 56.0);
    }
    let title_font = if page == Page::Main {
        tzt_rig::fonts::heading(19.0)
    } else {
        tzt_rig::fonts::heading(17.0)
    };
    p.text(
        egui::pos2(title_x, head.center().y),
        near_align(),
        tr(page.title()),
        title_font,
        TEXT,
    );
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(far_x(head, 30.0), head.center().y),
        egui::vec2(34.0, 34.0),
    );
    let close_r = ui.interact(
        close_rect,
        ui.scope_id().with("close"),
        egui::Sense::click(),
    );
    if close_r.hovered() {
        p.rect_filled(close_rect, 8.0, egui::Color32::from_white_alpha(16));
    }
    icon(&p, close_rect.center(), 7.0, Icon::Close, TEXT);
    let close = close_r
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr("Close"))
        .clicked();
    let mut settings = false;
    if page == Page::Main {
        let gear_rect = close_rect.translate(egui::vec2(
            if tzt_rig::windows::ui_kit::rtl() {
                42.0
            } else {
                -42.0
            },
            0.0,
        ));
        let gear = ui.interact(gear_rect, ui.scope_id().with("gear"), egui::Sense::click());
        if gear.hovered() {
            p.rect_filled(gear_rect, 8.0, egui::Color32::from_white_alpha(16));
        }
        icon(&p, gear_rect.center(), 8.0, Icon::Gear, TEXT);
        settings = gear
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tr("Settings"))
            .clicked();
    }
    p.line_segment(
        [
            egui::pos2(head.left(), head.bottom() - 0.5),
            egui::pos2(head.right(), head.bottom() - 0.5),
        ],
        egui::Stroke::new(1.0, LINE),
    );
    (back, close, settings)
}

/// How a chord reads, or "Off".
fn chord(s: &Settings, a: Action) -> String {
    s.shortcuts
        .get(a)
        .map(|c| c.to_string())
        .unwrap_or_else(|| tr("Off").to_owned())
}

/// Free space on the drive holding `folder`, in GB.
#[cfg(windows)]
#[allow(unsafe_code)]
fn free_gb(folder: &std::path::Path) -> Option<f64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut probe = folder.to_path_buf();
    while !probe.exists() {
        probe = probe.parent()?.to_path_buf();
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path of ours and an out value.
    unsafe {
        GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(std::ptr::from_mut(&mut free)),
            None,
            None,
        )
        .ok()?;
    }
    Some(free as f64 / 1_073_741_824.0)
}

#[cfg(not(windows))]
fn free_gb(_: &std::path::Path) -> Option<f64> {
    None
}

/// What the panel's clicks ask the app to do, after the frame.
#[derive(Default)]
struct Asks {
    close: bool,
    go: Option<Page>,
    open_app: bool,
    toggle_stats: bool,
    pick_folder: bool,
    /// Open this gallery item in the panel.
    view: Option<usize>,
    /// Read the gallery again (a file was deleted).
    refresh_gallery: bool,
    /// Close the viewer beside the panel.
    close_viewer: bool,
    /// Move this capture to the Recycle Bin.
    delete: Option<std::path::PathBuf>,
}

/// The replay lengths offered, seconds.
const LENGTHS: [u32; 9] = [15, 30, 60, 120, 180, 300, 600, 900, 1200];

fn length_text(secs: u32) -> String {
    if secs < 60 {
        trf("{} seconds", &[&secs])
    } else {
        trf("{} minutes", &[&(secs / 60)])
    }
}

/// The filter looks, as the settings name them.
impl TztRigApp {
    pub(crate) fn toggle_capture_panel(&mut self) {
        let p = &mut self.capture_panel;
        p.open = !p.open;
        p.frames = 0;
        p.focused_once = false;
        p.opened_at = Some(Instant::now());
        p.page = Page::Main;
        p.page_at = None;
        p.gallery_from = 0;
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn render_capture_panel(&mut self, ctx: &egui::Context) {
        if !self.capture_panel.open {
            if self.capture_panel.frames > 0 {
                // One hidden frame closes the window.
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of(ID),
                    egui::ViewportBuilder::default().with_visible(false),
                    |_, _| {},
                );
                self.capture_panel.frames = 0;
            }
            return;
        }
        self.capture_panel.frames += 1;
        if self.capture_panel.frames == 1 {
            self.capture_panel.reveal.start(self.dcomp_available);
        }
        ctx.request_repaint_after(Duration::from_millis(250));

        let s = self.current_settings.lock_safe().clone();
        let status = capture_link::get().map(|l| l.status()).unwrap_or_default();
        let folder = capture_link::options(&s, &self.dir).folder;
        if self.capture_panel.frames == 1 {
            gallery::refresh(folder.clone(), 12, &self.capture_panel.gallery, ctx.clone());
            self.capture_panel.pictures.clear();
        }
        // The whole height of the main screen, at its left edge.
        let screen =
            tzt_rig::geometry::monitor_rect_by_index(0).unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
        let builder = egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([WIDTH, 800.0])
            .with_position([screen[0], screen[1]])
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_transparent(true)
            // No DWM frame behind a transparent window (third_party/egui-winit).
            .with_has_shadow(false)
            .with_always_on_top()
            .with_active(true)
            .with_visible(!self.capture_panel.reveal.hidden());

        let dcomp = self.dcomp_available;
        let main_hwnd = self.hwnd;
        let mut asks = Asks::default();
        let mut edits: Vec<Edit> = Vec::new();
        let overlay_on = s.overlay_enabled;
        let panel = &mut self.capture_panel;
        let slide = panel
            .opened_at
            .map_or(1.0, |t| (t.elapsed().as_secs_f32() / 0.18).min(1.0));
        let slide = 1.0 - (1.0 - slide).powi(3);
        let page_t = panel
            .page_at
            .map_or(1.0, |(t, _)| (t.elapsed().as_secs_f32() / SLIDE).min(1.0));
        if slide < 1.0 || page_t < 1.0 {
            ctx.request_repaint();
        }
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            let k = vctx.pixels_per_point();
            let height = screen[3] / k;
            // The viewer opens big beside the panel, like the NVIDIA app's:
            // the window then covers the whole screen.
            let wide = panel.viewer.is_some();
            let width = if wide { screen[2] / k } else { WIDTH };
            panel
                .reveal
                .tick(&vctx, TITLE, egui::vec2(width, height), dcomp, main_hwnd);
            if panel.frames > 1 && wide != panel.wide {
                vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(width, height)));
            }
            panel.wide = wide;
            #[cfg(windows)]
            if panel.frames <= 3 {
                let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                // Always the left edge, where the NVIDIA app has it.
                tzt_rig::win_opacity::move_window(hwnd, screen[0] as i32, screen[1] as i32);
                if panel.frames == 1 {
                    vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        WIDTH, height,
                    )));
                    tzt_rig::game_window::exclude_from_capture(hwnd, true);
                }
            }
            if !panel.reveal.hidden() && !panel.focused_once {
                vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let focused = vctx.input(|i| i.viewport().focused).unwrap_or(false);
            if focused {
                panel.focused_once = true;
            } else if panel.focused_once {
                asks.close = true;
            }
            if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if panel.viewer.is_some() {
                    asks.close_viewer = true;
                } else if panel.page == Page::Main {
                    asks.close = true;
                } else {
                    asks.go = Some(panel.page.parent());
                }
            }

            // The panel slides in from the left edge.
            let full = ui.max_rect();
            let strip = egui::Rect::from_min_size(full.min, egui::vec2(WIDTH, full.height()));
            if wide {
                let stage =
                    egui::Rect::from_min_max(egui::pos2(full.left() + WIDTH, full.top()), full.max);
                viewer_stage(ui, stage, panel, &mut asks);
            }
            let rect = strip.translate(egui::vec2(-(1.0 - slide) * WIDTH, 0.0));
            ui.painter().rect_filled(rect, 0.0, BG);
            ui.painter().line_segment(
                [
                    egui::pos2(rect.right() - 0.5, rect.top()),
                    egui::pos2(rect.right() - 0.5, rect.bottom()),
                ],
                egui::Stroke::new(1.0, LINE),
            );
            // A new page slides in from the side it lies on.
            let dir = panel.page_at.map_or(1.0, |(_, d)| d);
            let ease = 1.0 - (1.0 - page_t).powi(3);
            let rtl = tzt_rig::windows::ui_kit::rtl();
            let sign = if rtl { -1.0 } else { 1.0 };
            let offset = (1.0 - ease) * 60.0 * dir * sign;
            // The panel's ground runs the whole height, but what is in it ends
            // above the taskbar, which Windows draws over everything.
            let foot = tzt_rig::win_opacity::work_area()
                .map_or(0.0, |w| (screen[1] + screen[3]) - (w[1] + w[3]))
                .clamp(0.0, 120.0)
                / k;
            let mut inner = rect.translate(egui::vec2(offset, 0.0));
            inner.max.y -= foot;
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(inner)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            content.set_clip_rect(rect);
            content.multiply_opacity(0.35 + 0.65 * ease);
            let ui = &mut content;
            ui.spacing_mut().item_spacing.y = 0.0;

            let (back, close, settings) = header(ui, panel.page);
            if back {
                asks.go = Some(panel.page.parent());
            }
            if close {
                asks.close = true;
            }
            if settings {
                asks.go = Some(Page::Settings);
            }
            match panel.page {
                Page::Main => main_page(
                    ui, panel, &s, &status, &folder, overlay_on, &mut asks, &mut edits,
                ),
                Page::Settings => settings_page(ui, &mut asks),
                Page::Shortcuts => shortcuts_page(ui, &s, &mut asks),
                Page::Overlay => overlay_page(ui, &s, overlay_on, &mut asks, &mut edits),
                Page::Notices => notices_page(ui, &s, &mut edits),
                Page::Sound => sound_page(ui, &s, &mut edits),
                Page::Video => video_page(ui, &s, &mut edits),
                Page::Files => files_page(ui, &s, &folder, &mut asks),
                Page::Filters => filters_page(ui, &s, &mut edits),
            }
        });

        if self.capture_panel.open_first {
            let has = self
                .capture_panel
                .gallery
                .lock_safe()
                .as_ref()
                .is_some_and(|v| !v.is_empty());
            if has {
                self.capture_panel.open_first = false;
                asks.view = Some(0);
            }
        }
        for (write, change) in edits {
            tzt_rig::windows::settings::update_live(
                &self.dialogs.settings_win,
                &self.current_settings,
                &self.dir,
                write,
                change,
            );
        }
        if let Some(n) = asks.view {
            let items = self.capture_panel.gallery.lock_safe().clone();
            if let Some(item) = items.as_ref().and_then(|v| v.get(n)) {
                self.capture_panel.viewer = Some(Viewer::open(n, item, ctx));
            }
        }
        if asks.refresh_gallery {
            gallery::refresh(folder.clone(), 12, &self.capture_panel.gallery, ctx.clone());
            self.capture_panel.pictures.clear();
        }
        if let Some(to) = asks.go {
            let p = &mut self.capture_panel;
            let deeper = if to == p.page.parent() { -1.0 } else { 1.0 };
            p.page = to;
            p.page_at = Some((Instant::now(), deeper));
        }
        if asks.toggle_stats {
            self.toggle_overlay_mode();
        }
        if asks.pick_folder {
            let start = folder.clone();
            let settings = std::sync::Arc::clone(&self.current_settings);
            let win = std::sync::Arc::clone(&self.dialogs.settings_win);
            let dir = std::sync::Arc::clone(&self.dir);
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("capture-folder".into())
                .spawn(move || {
                    if let Some(picked) = rfd::FileDialog::new().set_directory(&start).pick_folder()
                    {
                        let path = picked.to_string_lossy().to_string();
                        tzt_rig::windows::settings::update_live(&win, &settings, &dir, true, |s| {
                            s.capture_folder.clone_from(&path);
                        });
                        ctx.request_repaint();
                    }
                });
        }
        if asks.open_app {
            self.open_app(tzt_rig::windows::control::Page::Capture);
            asks.close = true;
        }
        if asks.close {
            self.capture_panel.open = false;
        }
        if let Some(path) = asks.delete.take() {
            // The clip stops first, so its file can go.
            self.capture_panel.viewer = None;
            let shared = std::sync::Arc::clone(&self.capture_panel.gallery);
            let folder = folder.clone();
            let ctx2 = ctx.clone();
            recycle(path, move || gallery::refresh(folder, 12, &shared, ctx2));
            self.capture_panel.pictures.clear();
        }
        // Closing the viewer, or the panel, stops the clip.
        if asks.close_viewer || !self.capture_panel.open {
            self.capture_panel.viewer = None;
        }
    }
}

/// The clip or screenshot open beside the panel, the way the NVIDIA app
/// shows it: a card with its name and file, the picture, and a bar under it
/// (play, the seek bar, time, sound and its level, the folder, the bin). The
/// panel stays as it is beside it; nothing behind is dimmed.
#[allow(clippy::too_many_lines)]
fn viewer_stage(ui: &mut egui::Ui, stage: egui::Rect, panel: &mut CapturePanel, asks: &mut Asks) {
    let pictures_first = panel.pictures.clone();
    let count = panel.gallery.lock_safe().as_ref().map_or(0, Vec::len);
    let Some(v) = panel.viewer.as_mut() else {
        return;
    };
    let p = ui.painter().clone();
    // The card: NVIDIA's proportions (24 px from the panel, 9 % from the
    // top, the video 16:9 inside, the bar under it).
    let head_h = 92.0;
    let bar_h = 58.0;
    let pad = 18.0;
    let avail_w = stage.width() - 24.0 - 56.0;
    let avail_h = stage.height() * 0.82;
    let vid_w = (avail_w - pad * 2.0).min((avail_h - head_h - bar_h) * 16.0 / 9.0);
    let card = egui::Rect::from_min_size(
        egui::pos2(stage.left() + 24.0, stage.top() + stage.height() * 0.09),
        egui::vec2(vid_w + pad * 2.0, head_h + vid_w * 9.0 / 16.0 + bar_h),
    );
    let card_bg = egui::Color32::from_rgb(31, 31, 33);
    for k in 1..=6 {
        let k = k as f32;
        p.rect_filled(
            card.expand(k * 2.0).translate(egui::vec2(0.0, 4.0)),
            6.0 + k * 2.0,
            egui::Color32::from_black_alpha((26.0 / k) as u8),
        );
    }
    p.rect_filled(card, 6.0, card_bg);
    let _ = ui.interact(card, ui.scope_id().with("card"), egui::Sense::click());

    // ── The head: name, file, size; close ───────────────────────────
    let name = v
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let title = v
        .path
        .parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| name.clone());
    let meta = std::fs::metadata(&v.path).ok();
    let size_mb = meta.as_ref().map_or(0.0, |m| m.len() as f64 / 1_048_576.0);
    let rtl = tzt_rig::windows::ui_kit::rtl();
    let lx = |x: f32| {
        if rtl {
            card.right() - x
        } else {
            card.left() + x
        }
    };
    let rx = |x: f32| {
        if rtl {
            card.left() + x
        } else {
            card.right() - x
        }
    };
    icon(
        &p,
        egui::pos2(lx(pad + 9.0), card.top() + 34.0),
        8.0,
        if v.player.is_some() {
            Icon::Video
        } else {
            Icon::Camera
        },
        TEXT,
    );
    p.text(
        egui::pos2(lx(pad + 26.0), card.top() + 34.0),
        near_align(),
        &title,
        tzt_rig::fonts::medium(16.0),
        TEXT,
    );
    p.text(
        egui::pos2(lx(pad), card.top() + 61.0),
        near_align(),
        &name,
        egui::FontId::proportional(13.5),
        egui::Color32::from_gray(205),
    );
    let close = egui::Rect::from_center_size(
        egui::pos2(rx(pad + 12.0), card.top() + 34.0),
        egui::vec2(30.0, 30.0),
    );
    let cr = ui.interact(close, ui.scope_id().with("v-close"), egui::Sense::click());
    if cr.hovered() {
        p.rect_filled(close, 6.0, egui::Color32::from_white_alpha(18));
    }
    icon(&p, close.center(), 7.0, Icon::Close, TEXT);
    if cr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        asks.close_viewer = true;
    }

    // ── The picture ─────────────────────────────────────────────────
    let media = egui::Rect::from_min_size(
        egui::pos2(card.left() + pad, card.top() + head_h),
        egui::vec2(vid_w, vid_w * 9.0 / 16.0),
    );
    p.rect_filled(media, 2.0, egui::Color32::BLACK);
    let vctx = ui.ctx().clone();
    if let Some(player) = &v.player {
        let f = player.frame.lock_safe().clone();
        if f.serial != v.serial && f.width > 0 {
            v.serial = f.serial;
            v.size = Some((f.width, f.height));
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [f.width as usize, f.height as usize],
                &f.rgba,
            );
            match &mut v.texture {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => {
                    v.texture =
                        Some(vctx.load_texture("viewer", img, egui::TextureOptions::LINEAR));
                }
            }
        }
    } else if !v.image_shown {
        if let Some((px, iw, ih)) = v.image.lock_safe().take() {
            v.texture = Some(vctx.load_texture(
                "viewer",
                egui::ColorImage::from_rgba_unmultiplied([iw as usize, ih as usize], &px),
                egui::TextureOptions::LINEAR,
            ));
            v.image_shown = true;
        } else if v.texture.is_none() {
            if let Some((_, Some(t))) = pictures_first.get(v.index) {
                v.texture = Some(t.clone());
            }
        }
    }
    if let Some(t) = &v.texture {
        let sz = t.size_vec2();
        let k = (media.width() / sz.x).min(media.height() / sz.y);
        egui::Image::new(t).paint_at(ui, egui::Rect::from_center_size(media.center(), sz * k));
    } else {
        ui.put(
            egui::Rect::from_center_size(media.center(), egui::vec2(24.0, 24.0)),
            egui::Spinner::new(),
        );
    }
    // The size of the picture and of the file, at the head's far end.
    let dims = v
        .size
        .map(|(w, h)| format!("{w}x{h}    |    "))
        .unwrap_or_default();
    p.text(
        egui::pos2(rx(pad), card.top() + 61.0),
        far_align(),
        format!("{dims}{size_mb:.2} MB"),
        egui::FontId::proportional(13.5),
        egui::Color32::from_gray(205),
    );
    // Previous and next, on the picture's sides.
    let area = ui.interact(media, ui.scope_id().with("media"), egui::Sense::click());
    let over = area.hovered();
    for (fwd, x) in [(false, media.left() + 26.0), (true, media.right() - 26.0)] {
        let target = if fwd ^ rtl {
            (v.index + 1 < count).then_some(v.index + 1)
        } else {
            v.index.checked_sub(1)
        };
        let Some(target) = target else { continue };
        let c = egui::pos2(x, media.center().y);
        let r = egui::Rect::from_center_size(c, egui::vec2(32.0, 32.0));
        let resp = ui.interact(r, ui.scope_id().with(("nav", fwd)), egui::Sense::click());
        if over || resp.hovered() {
            p.circle_filled(
                c,
                16.0,
                egui::Color32::from_black_alpha(if resp.hovered() { 200 } else { 140 }),
            );
            let d = if fwd { 1.0 } else { -1.0 };
            let s = egui::Stroke::new(1.8, TEXT);
            p.line_segment(
                [c + egui::vec2(-2.5 * d, -5.0), c + egui::vec2(2.5 * d, 0.0)],
                s,
            );
            p.line_segment(
                [c + egui::vec2(2.5 * d, 0.0), c + egui::vec2(-2.5 * d, 5.0)],
                s,
            );
        }
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            asks.view = Some(target);
        }
    }

    // ── The bar ─────────────────────────────────────────────────────
    let bar = egui::Rect::from_min_max(
        egui::pos2(card.left() + pad, media.bottom()),
        egui::pos2(card.right() - pad, card.bottom()),
    );
    let cy = bar.center().y;
    let bx = |x: f32| if rtl { bar.right() - x } else { bar.left() + x };
    let ex = |x: f32| if rtl { bar.left() + x } else { bar.right() - x };
    // The bin and the folder at the far end.
    let bin = egui::Rect::from_center_size(egui::pos2(ex(12.0), cy), egui::vec2(30.0, 30.0));
    let folder = egui::Rect::from_center_size(egui::pos2(ex(52.0), cy), egui::vec2(30.0, 30.0));
    for (r, which, id) in [
        (folder, Icon::Folder, "v-folder"),
        (bin, Icon::Bin, "v-bin"),
    ] {
        let resp = ui.interact(r, ui.scope_id().with(id), egui::Sense::click());
        if resp.hovered() {
            p.rect_filled(r, 6.0, egui::Color32::from_white_alpha(18));
        }
        let color = if which == Icon::Bin && v.confirm_delete {
            RED
        } else {
            TEXT
        };
        icon(&p, r.center(), 8.0, which, color);
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if which == Icon::Folder {
                tr("Show in the folder")
            } else if v.confirm_delete {
                tr("Press again to delete it")
            } else {
                tr("Delete")
            });
        if resp.clicked() {
            if which == Icon::Folder {
                tzt_rig::shell_select::show_in_folder(&v.path);
                asks.close = true;
            } else if v.confirm_delete {
                asks.delete = Some(v.path.clone());
            } else {
                v.confirm_delete = true;
            }
        }
    }
    if let Some(player) = &v.player {
        let st = player.state();
        if area
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            player.send(if st.playing {
                tzt_rig::media_player::Cmd::Pause
            } else {
                tzt_rig::media_player::Cmd::Play
            });
        }
        if !st.playing {
            p.circle_filled(media.center(), 40.0, egui::Color32::from_black_alpha(160));
            icon(
                &p,
                media.center() + egui::vec2(4.0, 0.0),
                16.0,
                Icon::Play,
                TEXT,
            );
        }
        // Play / pause at the start.
        let play = egui::Rect::from_center_size(egui::pos2(bx(14.0), cy), egui::vec2(30.0, 30.0));
        let pr = ui.interact(play, ui.scope_id().with("v-play"), egui::Sense::click());
        if pr.hovered() {
            p.rect_filled(play, 6.0, egui::Color32::from_white_alpha(18));
        }
        if st.playing {
            for dx in [-3.5, 3.5] {
                p.rect_filled(
                    egui::Rect::from_center_size(
                        play.center() + egui::vec2(dx, 0.0),
                        egui::vec2(3.5, 13.0),
                    ),
                    1.0,
                    TEXT,
                );
            }
        } else {
            icon(
                &p,
                play.center() + egui::vec2(1.5, 0.0),
                7.0,
                Icon::Play,
                TEXT,
            );
        }
        if pr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            player.send(if st.playing {
                tzt_rig::media_player::Cmd::Pause
            } else {
                tzt_rig::media_player::Cmd::Play
            });
        }
        // The level of the sound, and the sound button before it.
        let level =
            egui::Rect::from_center_size(egui::pos2(ex(92.0 + 45.0), cy), egui::vec2(90.0, 22.0));
        let snd = egui::Rect::from_center_size(
            egui::pos2(ex(92.0 + 90.0 + 26.0), cy),
            egui::vec2(30.0, 30.0),
        );
        let sr = ui.interact(snd, ui.scope_id().with("v-sound"), egui::Sense::click());
        if sr.hovered() {
            p.rect_filled(snd, 6.0, egui::Color32::from_white_alpha(18));
        }
        let quiet = v.muted || v.volume <= 0.001;
        icon(
            &p,
            snd.center(),
            7.0,
            Icon::Sound,
            if quiet { SUB } else { TEXT },
        );
        if quiet {
            p.line_segment(
                [
                    snd.center() + egui::vec2(-8.0, -8.0),
                    snd.center() + egui::vec2(8.0, 8.0),
                ],
                egui::Stroke::new(1.8, SUB),
            );
        }
        if sr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            v.muted = !v.muted;
            player.send(tzt_rig::media_player::Cmd::Volume(if v.muted {
                0.0
            } else {
                f64::from(v.volume)
            }));
        }
        let vr = ui.interact(
            level,
            ui.scope_id().with("v-level"),
            egui::Sense::click_and_drag(),
        );
        let vline = egui::Rect::from_center_size(level.center(), egui::vec2(level.width(), 3.0));
        p.rect_filled(vline, 1.5, egui::Color32::from_gray(70));
        let shown = if v.muted { 0.0 } else { v.volume };
        let vw = vline.width() * shown;
        let vfill = if rtl {
            egui::Rect::from_min_max(egui::pos2(vline.right() - vw, vline.top()), vline.max)
        } else {
            egui::Rect::from_min_max(vline.min, egui::pos2(vline.left() + vw, vline.bottom()))
        };
        p.rect_filled(vfill, 1.5, ACCENT);
        let vk = egui::pos2(
            if rtl {
                vline.right() - vw
            } else {
                vline.left() + vw
            },
            cy,
        );
        if vr.hovered() || vr.dragged() {
            p.circle_filled(vk, 11.0, ACCENT.gamma_multiply(0.3));
        }
        p.circle_filled(vk, 5.5, ACCENT);
        if let Some(pos) = vr.interact_pointer_pos() {
            if vr.dragged() || vr.clicked() {
                let mut t = ((pos.x - vline.left()) / vline.width()).clamp(0.0, 1.0);
                if rtl {
                    t = 1.0 - t;
                }
                v.volume = t;
                v.muted = false;
                player.send(tzt_rig::media_player::Cmd::Volume(f64::from(t)));
            }
        }
        // The time before the sound, the seek bar from the play button to it.
        let time = format!(
            "{} / {}",
            tzt_rig::media_player::clock(st.position),
            tzt_rig::media_player::clock(st.duration)
        );
        let g = p.layout_no_wrap(time, egui::FontId::proportional(14.0), TEXT);
        let tw = g.size().x;
        let time_end = 92.0 + 90.0 + 26.0 + 30.0;
        let time_x = if rtl {
            bar.left() + time_end
        } else {
            bar.right() - time_end - tw
        };
        p.galley(egui::pos2(time_x, cy - g.size().y / 2.0), g, TEXT);
        let (l, r) = if rtl {
            (bar.left() + time_end + tw + 22.0, play.left() - 16.0)
        } else {
            (play.right() + 16.0, time_x - 22.0)
        };
        let track = egui::Rect::from_min_max(
            egui::pos2(l, cy - 11.0),
            egui::pos2(r.max(l + 10.0), cy + 11.0),
        );
        let seek = ui.interact(
            track,
            ui.scope_id().with("v-seek"),
            egui::Sense::click_and_drag(),
        );
        let frac = if st.duration > 0.0 {
            (st.position / st.duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let line = egui::Rect::from_center_size(track.center(), egui::vec2(track.width(), 3.0));
        p.rect_filled(line, 1.5, egui::Color32::from_gray(70));
        let fw = line.width() * frac;
        let fill = if rtl {
            egui::Rect::from_min_max(egui::pos2(line.right() - fw, line.top()), line.max)
        } else {
            egui::Rect::from_min_max(line.min, egui::pos2(line.left() + fw, line.bottom()))
        };
        p.rect_filled(fill, 1.5, ACCENT);
        let kx = if rtl {
            line.right() - fw
        } else {
            line.left() + fw
        };
        if seek.hovered() || seek.dragged() {
            p.circle_filled(egui::pos2(kx, cy), 12.0, ACCENT.gamma_multiply(0.3));
        }
        p.circle_stroke(egui::pos2(kx, cy), 7.0, egui::Stroke::new(2.0, ACCENT));
        p.circle_filled(egui::pos2(kx, cy), 4.0, ACCENT);
        if let Some(pos) = seek.interact_pointer_pos() {
            if (seek.dragged() || seek.clicked()) && st.duration > 0.0 {
                let mut t = ((pos.x - line.left()) / line.width()).clamp(0.0, 1.0);
                if rtl {
                    t = 1.0 - t;
                }
                player.send(tzt_rig::media_player::Cmd::Seek(f64::from(t) * st.duration));
            }
        }
        if st.playing {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }
}

/// Moves a saved capture to the Recycle Bin, trying again for a few seconds
/// (the player lets go of the file a moment after it stops).
fn recycle(path: std::path::PathBuf, done: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("capture-delete".into())
        .spawn(move || {
            for _ in 0..30 {
                if tzt_rig::shell_select::recycle(&path) || !path.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            done();
        });
}

#[allow(clippy::too_many_arguments)]
fn main_page(
    ui: &mut egui::Ui,
    panel: &mut CapturePanel,
    s: &Settings,
    status: &capture_link::Status,
    folder: &std::path::Path,
    overlay_on: bool,
    asks: &mut Asks,
    edits: &mut Vec<Edit>,
) {
    let link = capture_link::get();
    let vctx = ui.ctx().clone();
    let rect = ui.max_rect();

    // ── Gallery ─────────────────────────────────────────────
    let items = panel.gallery.lock_safe().clone();
    let count = items.as_ref().map_or(0, Vec::len);
    let panel_view = panel.viewer.as_ref().map(|v| v.index);
    if row(
        ui,
        Some(Icon::Gallery),
        "Gallery",
        &if count == 0 {
            tr("Open the folder").to_owned()
        } else {
            trf("{} latest", &[&count])
        },
        End::Chevron,
    )
    .clicked()
    {
        let _ = std::fs::create_dir_all(folder);
        capture_link::open_path(folder);
        asks.close = true;
    }
    // Three tiles of the screen's shape across the panel.
    // Four near-square tiles, as in the NVIDIA app.
    let tile_h = ((rect.width() - 32.0 - 52.0 - 24.0) / 4.0 * 0.92).round();
    let (strip, _) = ui.allocate_exact_size(
        egui::vec2(rect.width(), tile_h + 16.0),
        egui::Sense::hover(),
    );
    match items {
        None => {
            ui.put(
                egui::Rect::from_center_size(strip.center(), egui::vec2(22.0, 22.0)),
                egui::Spinner::new(),
            );
        }
        Some(items) if items.is_empty() => {
            ui.painter().text(
                strip.center(),
                egui::Align2::CENTER_CENTER,
                tr("Nothing saved yet"),
                egui::FontId::proportional(12.5),
                SUB,
            );
        }
        Some(items) => {
            if panel.pictures.len() != items.len() {
                panel.pictures = items
                    .iter()
                    .enumerate()
                    .map(|(n, it)| {
                        let tex = it.picture.as_ref().map(|(px, w, h)| {
                            vctx.load_texture(
                                format!("gallery-{n}"),
                                egui::ColorImage::from_rgba_unmultiplied(
                                    [*w as usize, *h as usize],
                                    px,
                                ),
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        (it.path.clone(), tex)
                    })
                    .collect();
            }
            const SHOW: usize = 4;
            let from = panel.gallery_from.min(items.len().saturating_sub(SHOW));
            panel.gallery_from = from;
            let arrows = 26.0;
            let inner = strip.shrink2(egui::vec2(16.0 + arrows, 8.0));
            let gap = 8.0;
            let tw = (inner.width() - gap * (SHOW as f32 - 1.0)) / SHOW as f32;
            let th = inner.height();
            let rtl = tzt_rig::windows::ui_kit::rtl();
            for (slot, n) in (from..items.len().min(from + SHOW)).enumerate() {
                let it = &items[n];
                let tex = panel.pictures.get(n).and_then(|(_, t)| t.as_ref());
                let x0 = if rtl {
                    inner.right() - (slot as f32 + 1.0) * tw - slot as f32 * gap
                } else {
                    inner.left() + slot as f32 * (tw + gap)
                };
                let r = egui::Rect::from_min_size(egui::pos2(x0, inner.top()), egui::vec2(tw, th));
                let resp = ui.interact(r, ui.scope_id().with(("g", n)), egui::Sense::click());
                let p = ui.painter();
                p.rect_filled(r, 4.0, egui::Color32::from_gray(36));
                if let Some(t) = tex {
                    // Cover the tile, keeping the picture's shape.
                    let sz = t.size_vec2();
                    let k = (tw / sz.x).max(th / sz.y);
                    let show = egui::vec2(tw / (sz.x * k), th / (sz.y * k));
                    let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), show);
                    egui::Image::new(t).uv(uv).corner_radius(4).paint_at(ui, r);
                }
                // What it is: a clip with its length, or a screenshot.
                let (badge_icon, badge_text) = if it.video {
                    (
                        Icon::Play,
                        it.duration
                            .map(tzt_rig::media_player::clock)
                            .unwrap_or_default(),
                    )
                } else {
                    (Icon::Camera, String::new())
                };
                let _ = badge_icon;
                // Its length at the top corner, over a shade.
                let open_here = panel_view == Some(n);
                if !badge_text.is_empty() {
                    ui.painter().text(
                        egui::pos2(r.left() + 7.0, r.top() + 5.0) + egui::vec2(0.0, 1.0),
                        egui::Align2::LEFT_TOP,
                        &badge_text,
                        tzt_rig::fonts::medium(12.5),
                        egui::Color32::from_black_alpha(200),
                    );
                    ui.painter().text(
                        egui::pos2(r.left() + 7.0, r.top() + 5.0),
                        egui::Align2::LEFT_TOP,
                        &badge_text,
                        tzt_rig::fonts::medium(12.5),
                        egui::Color32::WHITE,
                    );
                }
                if open_here {
                    ui.painter().rect_stroke(
                        r,
                        4.0,
                        egui::Stroke::new(2.0, ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.hovered() {
                    ui.painter().rect_stroke(
                        r,
                        8.0,
                        egui::Stroke::new(2.0, ACCENT),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    asks.view = Some(n);
                }
            }
            // The arrows, when there is more to see.
            for (fwd, x) in [(false, strip.left() + 22.0), (true, strip.right() - 22.0)] {
                let can = if fwd ^ rtl {
                    from + SHOW < items.len()
                } else {
                    from > 0
                };
                let r = egui::Rect::from_center_size(
                    egui::pos2(x, strip.center().y),
                    egui::vec2(24.0, 40.0),
                );
                let resp = ui.interact(r, ui.scope_id().with(("arrow", fwd)), egui::Sense::click());
                let color = if can {
                    TEXT
                } else {
                    egui::Color32::from_gray(70)
                };
                let d = if fwd { 1.0 } else { -1.0 };
                let c = r.center();
                let st = egui::Stroke::new(2.0, color);
                ui.painter().line_segment(
                    [c + egui::vec2(-3.0 * d, -7.0), c + egui::vec2(4.0 * d, 0.0)],
                    st,
                );
                ui.painter().line_segment(
                    [c + egui::vec2(4.0 * d, 0.0), c + egui::vec2(-3.0 * d, 7.0)],
                    st,
                );
                if can && resp.clicked() {
                    let ahead = fwd ^ rtl;
                    panel.gallery_from = if ahead {
                        from + 1
                    } else {
                        from.saturating_sub(1)
                    };
                }
            }
        }
    }
    divider(ui);

    // ── Record ──────────────────────────────────────────────
    let recording = status.recording.is_some();
    let rec_key = chord(s, Action::RecordVideo);
    let rec_end = match &status.recording {
        Some((_, t)) => End::Live(clock(t.elapsed())),
        None => End::Glyph(Icon::Record, TEXT),
    };
    if row(
        ui,
        Some(Icon::Record),
        if recording { "Recording" } else { "Record" },
        &if recording {
            trf("{} · Stop and save", &[&rec_key])
        } else {
            trf("{} · Start", &[&rec_key])
        },
        rec_end,
    )
    .clicked()
    {
        if let Some(l) = link {
            l.request(Request::Record);
        }
        asks.close = true;
    }

    // ── Instant replay ──────────────────────────────────────
    let replay_on = s.capture_replay;
    let r = row(
        ui,
        Some(Icon::Replay),
        "Instant replay",
        &if replay_on {
            trf(
                "{} · Save the last {}",
                &[
                    &chord(s, Action::SaveReplay),
                    &length_text(s.capture_seconds),
                ],
            )
        } else {
            tr("Off · switch it on to keep the last moments").to_owned()
        },
        End::Switch(replay_on),
    );
    if r.clicked() {
        // The switch turns it on or off; the rest of the row saves.
        let on_switch = r
            .interact_pointer_pos()
            .is_some_and(|pos| (pos.x - far_x(r.rect, 40.0)).abs() < 30.0);
        if on_switch || !replay_on {
            let on = !replay_on;
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_replay = on),
            ));
        } else {
            if let Some(l) = link {
                l.request(Request::SaveReplay);
            }
            asks.close = true;
        }
    }

    // ── Screenshot ──────────────────────────────────────────
    if row(
        ui,
        Some(Icon::Camera),
        "Screenshot",
        &trf("{} · Save a screenshot", &[&chord(s, Action::Screenshot)]),
        End::Glyph(Icon::Camera, TEXT),
    )
    .clicked()
    {
        asks.close = true;
        if let Some(l) = link {
            l.request(Request::Screenshot);
        }
    }

    // ── Game filters ────────────────────────────────────────
    let f = &s.screen_filter;
    if row(
        ui,
        Some(Icon::Filter),
        "Game filters",
        &if f.is_neutral() {
            tr("Turned off").to_owned()
        } else {
            tr("On").to_owned()
        },
        End::Chevron,
    )
    .clicked()
    {
        asks.go = Some(Page::Filters);
    }
    divider(ui);

    // ── Microphone ──────────────────────────────────────────
    let mic_on = s.capture_mic;
    if let Some(n) = choice(
        ui,
        Some(Icon::Mic),
        "Microphone",
        &trf("{} · Toggle on or off", &[&chord(s, Action::Microphone)]),
        &["In recordings", "Off"],
        usize::from(!mic_on),
    ) {
        let on = n == 0;
        edits.push((true, Box::new(move |s: &mut Settings| s.capture_mic = on)));
    }

    // ── At the bottom: the performance overlay ───────────────
    let left = rect.bottom() - ui.cursor().top() - ROW_H - 14.0;
    if left > 0.0 {
        ui.add_space(left);
    }
    divider(ui);
    if row(
        ui,
        Some(Icon::Stats),
        "Performance overlay",
        &trf("{} · Show or hide", &[&chord(s, Action::Overlay)]),
        End::Switch(overlay_on),
    )
    .clicked()
    {
        asks.toggle_stats = true;
    }
}

fn settings_page(ui: &mut egui::Ui, asks: &mut Asks) {
    for (icon_kind, page) in [
        (Icon::Keys, Page::Shortcuts),
        (Icon::Stats, Page::Overlay),
        (Icon::Bell, Page::Notices),
        (Icon::Sound, Page::Sound),
        (Icon::Video, Page::Video),
        (Icon::Folder, Page::Files),
    ] {
        if row(ui, Some(icon_kind), page.title(), "", End::Chevron).clicked() {
            asks.go = Some(page);
        }
    }
    divider(ui);
    if row(
        ui,
        Some(Icon::Gear),
        "All capture settings",
        tr("Opens VANTA"),
        End::Chevron,
    )
    .clicked()
    {
        asks.open_app = true;
    }
}

fn shortcuts_page(ui: &mut egui::Ui, s: &Settings, asks: &mut Asks) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (a, name) in [
            (Action::CapturePanel, "Open this panel"),
            (Action::RecordVideo, "Record"),
            (Action::SaveReplay, "Save the instant replay"),
            (Action::Screenshot, "Screenshot"),
            (Action::Microphone, "Microphone"),
            (Action::Overlay, "Performance overlay"),
            (Action::OverlayLock, "Lock the overlay"),
        ] {
            row(ui, None, name, "", End::Value(chord(s, a)));
        }
        divider(ui);
        note(
            ui,
            tr("The NVIDIA app uses Alt+F9, Alt+F10 and Alt+F1 too. Turn its shortcuts off, or change these in VANTA."),
        );
        if row(ui, Some(Icon::Keys), "Change shortcuts", tr("Opens VANTA"), End::Chevron).clicked() {
            asks.open_app = true;
        }
    });
}

fn overlay_page(
    ui: &mut egui::Ui,
    s: &Settings,
    overlay_on: bool,
    asks: &mut Asks,
    edits: &mut Vec<Edit>,
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if row(
            ui,
            None,
            "Show the overlay",
            &chord(s, Action::Overlay),
            End::Switch(overlay_on),
        )
        .clicked()
        {
            asks.toggle_stats = true;
        }
        section(ui, "Position");
        let places = [
            ("top-left", "Top left"),
            ("top-center", "Top centre"),
            ("top-right", "Top right"),
            ("bottom-left", "Bottom left"),
            ("bottom-right", "Bottom right"),
        ];
        let at = places
            .iter()
            .position(|(k, _)| *k == s.overlay_anchor)
            .unwrap_or(1);
        let names: Vec<&str> = places.iter().map(|(_, n)| *n).collect();
        if let Some(n) = choice(ui, None, "Where it sits", "", &names, at) {
            let key = places[n].0.to_owned();
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.overlay_anchor.clone_from(&key)),
            ));
        }
        let shows = [("always", "Always"), ("fullscreen", "In full-screen games")];
        let at = shows
            .iter()
            .position(|(k, _)| *k == s.overlay_show_when)
            .unwrap_or(0);
        let names: Vec<&str> = shows.iter().map(|(_, n)| *n).collect();
        if let Some(n) = choice(ui, None, "When it shows", "", &names, at) {
            let key = shows[n].0.to_owned();
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.overlay_show_when.clone_from(&key)),
            ));
        }
        section(ui, "Look");
        for (title, on, set) in [
            (
                "Background",
                s.overlay_background,
                (|s: &mut Settings, v| s.overlay_background = v) as fn(&mut Settings, bool),
            ),
            ("Outline", s.overlay_outline, |s: &mut Settings, v| {
                s.overlay_outline = v
            }),
            ("Bold text", s.overlay_bold, |s: &mut Settings, v| {
                s.overlay_bold = v
            }),
            (
                "Warning colours",
                s.overlay_state_colors,
                |s: &mut Settings, v| s.overlay_state_colors = v,
            ),
            (
                "Clicks pass through",
                s.overlay_click_through,
                |s: &mut Settings, v| s.overlay_click_through = v,
            ),
            (
                "Hidden from recordings",
                s.overlay_hide_from_capture,
                |s: &mut Settings, v| s.overlay_hide_from_capture = v,
            ),
        ] {
            if row(ui, None, title, "", End::Switch(on)).clicked() {
                edits.push((true, Box::new(move |s: &mut Settings| set(s, !on))));
            }
        }
        let mut scale = s.overlay_scale as f32;
        let (changed, done) = slider(
            ui,
            "Size",
            &format!("{:.0} %", scale * 100.0),
            &mut scale,
            0.6..=2.0,
        );
        if changed || done {
            let v = f64::from((scale * 20.0).round() / 20.0);
            edits.push((done, Box::new(move |s: &mut Settings| s.overlay_scale = v)));
        }
        let mut alpha = s.overlay_opacity as f32;
        let (changed, done) = slider(
            ui,
            "Background opacity",
            &format!("{:.0} %", alpha * 100.0),
            &mut alpha,
            0.0..=1.0,
        );
        if changed || done {
            let v = f64::from((alpha * 100.0).round() / 100.0);
            edits.push((
                done,
                Box::new(move |s: &mut Settings| s.overlay_opacity = v),
            ));
        }
    });
}

fn notices_page(ui: &mut egui::Ui, s: &Settings, edits: &mut Vec<Edit>) {
    let on = s.capture_notices;
    if row(
        ui,
        Some(Icon::Bell),
        "Show notifications",
        tr("Saved clips, recordings and screenshots"),
        End::Switch(on),
    )
    .clicked()
    {
        edits.push((
            true,
            Box::new(move |s: &mut Settings| s.capture_notices = !on),
        ));
    }
    note(
        ui,
        tr("Notifications appear in the top-right corner of the main screen and never show in recordings. Problems always show."),
    );
}

fn sound_page(ui: &mut egui::Ui, s: &Settings, edits: &mut Vec<Edit>) {
    let sound = s.capture_sound;
    if row(
        ui,
        Some(Icon::Sound),
        "What the PC plays",
        tr("In recordings and clips"),
        End::Switch(sound),
    )
    .clicked()
    {
        edits.push((
            true,
            Box::new(move |s: &mut Settings| s.capture_sound = !sound),
        ));
    }
    let mic = s.capture_mic;
    if row(
        ui,
        Some(Icon::Mic),
        "Microphone",
        tr("In recordings and clips"),
        End::Switch(mic),
    )
    .clicked()
    {
        edits.push((true, Box::new(move |s: &mut Settings| s.capture_mic = !mic)));
    }
    if mic {
        let mut v = s.capture_mic_volume;
        let (changed, done) = slider(
            ui,
            "Microphone level",
            &format!("{:.0} %", v * 100.0),
            &mut v,
            0.1..=2.0,
        );
        if changed || done {
            let v = (v * 20.0).round() / 20.0;
            edits.push((
                done,
                Box::new(move |s: &mut Settings| s.capture_mic_volume = v),
            ));
        }
    }
}

fn video_page(ui: &mut egui::Ui, s: &Settings, edits: &mut Vec<Edit>) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let replay = s.capture_replay;
        if row(
            ui,
            Some(Icon::Replay),
            "Instant replay",
            tr("Keeps the last moments, ready to save"),
            End::Switch(replay),
        )
        .clicked()
        {
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_replay = !replay),
            ));
        }
        let at = LENGTHS
            .iter()
            .position(|l| *l >= s.capture_seconds)
            .unwrap_or(LENGTHS.len() - 1);
        let mut t = at as f32;
        let (changed, done) = slider(
            ui,
            "Instant replay length",
            &length_text(LENGTHS[at]),
            &mut t,
            0.0..=(LENGTHS.len() - 1) as f32,
        );
        if changed || done {
            let secs = LENGTHS[(t.round() as usize).min(LENGTHS.len() - 1)];
            edits.push((
                done,
                Box::new(move |s: &mut Settings| s.capture_seconds = secs),
            ));
        }
        section(ui, "Output format");
        let heights = [
            (0, "Screen size"),
            (2160, "2160p"),
            (1440, "1440p"),
            (1080, "1080p"),
            (720, "720p"),
        ];
        let at = heights
            .iter()
            .position(|(h, _)| *h == s.capture_max_height)
            .unwrap_or(0);
        let names: Vec<&str> = heights.iter().map(|(_, n)| *n).collect();
        if let Some(n) = choice(ui, None, "Resolution", "", &names, at) {
            let h = heights[n].0;
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_max_height = h),
            ));
        }
        let rates = [30u32, 60, 120, 144];
        let at = rates.iter().position(|r| *r == s.capture_fps).unwrap_or(1);
        let names = ["30 FPS", "60 FPS", "120 FPS", "144 FPS"];
        if let Some(n) = choice(ui, None, "Frame rate", "", &names, at) {
            let fps = rates[n];
            edits.push((true, Box::new(move |s: &mut Settings| s.capture_fps = fps)));
        }
        let looks = [("standard", "Standard"), ("high", "High"), ("best", "Best")];
        let at = looks
            .iter()
            .position(|(k, _)| *k == s.capture_quality)
            .unwrap_or(0);
        let names: Vec<&str> = looks.iter().map(|(_, n)| *n).collect();
        if let Some(n) = choice(ui, None, "Quality", "", &names, at) {
            let q = looks[n].0.to_owned();
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_quality.clone_from(&q)),
            ));
        }
        section(ui, "Capture");
        let screens = tzt_rig::geometry::screen_count().max(1);
        let names: Vec<String> = (0..screens)
            .map(|i| {
                if i == 0 {
                    tr("Main screen").to_owned()
                } else {
                    trf("Screen {}", &[&(i + 1)])
                }
            })
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let at = usize::from(s.capture_monitor).min(screens - 1);
        if let Some(n) = choice(ui, None, "Screen", "", &refs, at) {
            let m = u8::try_from(n).unwrap_or(0);
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_monitor = m),
            ));
        }
        let cursor = s.capture_cursor;
        if row(ui, None, "Mouse pointer", "", End::Switch(cursor)).clicked() {
            edits.push((
                true,
                Box::new(move |s: &mut Settings| s.capture_cursor = !cursor),
            ));
        }
        let games = s.capture_when != "always";
        if row(
            ui,
            None,
            "Instant replay only in games",
            tr("Nothing is captured on the desktop"),
            End::Switch(games),
        )
        .clicked()
        {
            edits.push((
                true,
                Box::new(move |s: &mut Settings| {
                    s.capture_when = if games { "always" } else { "games" }.to_owned();
                }),
            ));
        }
        note(
            ui,
            tr("Videos are encoded on the graphics card (H.264), so games keep their frame rate."),
        );
    });
}

fn files_page(ui: &mut egui::Ui, s: &Settings, folder: &std::path::Path, asks: &mut Asks) {
    let _ = s;
    let shown = folder.to_string_lossy().to_string();
    if row(
        ui,
        Some(Icon::Folder),
        "Captures folder",
        &shown,
        End::Chevron,
    )
    .clicked()
    {
        let _ = std::fs::create_dir_all(folder);
        capture_link::open_path(folder);
        asks.close = true;
    }
    if row(ui, None, "Change the folder", "", End::Chevron).clicked() {
        asks.pick_folder = true;
    }
    divider(ui);
    let free = free_gb(folder).map_or_else(
        || tr("Unknown").to_owned(),
        |gb| trf("{} GB free", &[&format!("{gb:.0}")]),
    );
    row(ui, None, "Disk space", &free, End::Nothing);
    note(
        ui,
        tr("Each game gets a folder of its own, named after the game, as in the NVIDIA app."),
    );
}

/// One adjustment of the screen filter: its name, range, neutral value,
/// how it reads, and where it lives in the settings.
struct Adjust {
    title: &'static str,
    range: std::ops::RangeInclusive<f32>,
    neutral: f32,
    show: fn(f32) -> String,
    field: fn(&mut tzt_core::settings::ScreenFilter) -> &mut f32,
}

fn field_brightness(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.brightness
}

fn field_contrast(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.contrast
}

fn field_saturation(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.saturation
}

fn field_temperature(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.temperature
}

fn field_tint(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.tint
}

fn field_hue(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.hue
}

fn field_red(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.red
}

fn field_green(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.green
}

fn field_blue(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.blue
}

fn field_sharpen(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.sharpen
}

fn field_details(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.details
}

fn field_vignette(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.vignette
}

fn field_grain(x: &mut tzt_core::settings::ScreenFilter) -> &mut f32 {
    &mut x.grain
}

fn signed_pct(v: f32) -> String {
    let n = (v * 100.0).round();
    if n == 0.0 {
        "0".to_owned()
    } else {
        format!("{n:+.0}")
    }
}

fn pct(v: f32) -> String {
    format!("{:.0} %", v * 100.0)
}

fn degrees(v: f32) -> String {
    let n = v.round();
    if n == 0.0 {
        "0°".to_owned()
    } else {
        format!("{n:+.0}°")
    }
}

const ADJUST_LIGHT: [Adjust; 2] = [
    Adjust {
        title: "Brightness",
        range: -0.5..=0.5,
        neutral: 0.0,
        show: signed_pct,
        field: field_brightness,
    },
    Adjust {
        title: "Contrast",
        range: 0.5..=1.5,
        neutral: 1.0,
        show: pct,
        field: field_contrast,
    },
];

const ADJUST_COLOUR: [Adjust; 4] = [
    Adjust {
        title: "Saturation",
        range: 0.0..=2.0,
        neutral: 1.0,
        show: pct,
        field: field_saturation,
    },
    Adjust {
        title: "Temperature",
        range: -1.0..=1.0,
        neutral: 0.0,
        show: signed_pct,
        field: field_temperature,
    },
    Adjust {
        title: "Tint",
        range: -1.0..=1.0,
        neutral: 0.0,
        show: signed_pct,
        field: field_tint,
    },
    Adjust {
        title: "Hue",
        range: -180.0..=180.0,
        neutral: 0.0,
        show: degrees,
        field: field_hue,
    },
];

/// Sharpen and details read the screen and draw it again; vignette and
/// grain only lay a clear layer over it.
const ADJUST_FX: [Adjust; 4] = [
    Adjust {
        title: "Sharpen",
        range: 0.0..=1.0,
        neutral: 0.0,
        show: pct,
        field: field_sharpen,
    },
    Adjust {
        title: "Details",
        range: 0.0..=1.0,
        neutral: 0.0,
        show: pct,
        field: field_details,
    },
    Adjust {
        title: "Vignette",
        range: 0.0..=1.0,
        neutral: 0.0,
        show: pct,
        field: field_vignette,
    },
    Adjust {
        title: "Film grain",
        range: 0.0..=1.0,
        neutral: 0.0,
        show: pct,
        field: field_grain,
    },
];

const ADJUST_CHANNELS: [Adjust; 3] = [
    Adjust {
        title: "Red",
        range: 0.0..=2.0,
        neutral: 1.0,
        show: pct,
        field: field_red,
    },
    Adjust {
        title: "Green",
        range: 0.0..=2.0,
        neutral: 1.0,
        show: pct,
        field: field_green,
    },
    Adjust {
        title: "Blue",
        range: 0.0..=2.0,
        neutral: 1.0,
        show: pct,
        field: field_blue,
    },
];

/// The screen filter, made by hand: every adjustment in one column, each
/// on its own line, nothing ready-made.
fn filters_page(ui: &mut egui::Ui, s: &Settings, edits: &mut Vec<Edit>) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let f = s.screen_filter.clone();
        let on = f.on;
        if row(ui, Some(Icon::Filter), "Filters on", tr("Over the whole screen, games included"), End::Switch(on)).clicked() {
            edits.push((true, Box::new(move |s: &mut Settings| s.screen_filter.on = !on)));
        }
        for (title, group) in [
            ("Light and contrast", &ADJUST_LIGHT[..]),
            ("Colour", &ADJUST_COLOUR[..]),
            ("Channels", &ADJUST_CHANNELS[..]),
            ("Effects", &ADJUST_FX[..]),
        ] {
            section(ui, title);
            if title == "Effects" {
                note(
                    ui,
                    tr("Sharpen and details read the screen and draw it again: about 1–2 % of the graphics card and one frame of delay, which fast competitive games may feel. They don't show in clips or screenshots. Vignette and grain cost next to nothing."),
                );
            }
            for a in group {
                let mut probe = f.clone();
                let mut v = *(a.field)(&mut probe);
                let (changed, done) =
                    slider(ui, a.title, &(a.show)(v), &mut v, a.range.clone());
                if changed || done {
                    // A step a hand can see; near the middle it snaps home.
                    let span = a.range.end() - a.range.start();
                    let mut v = (v / span * 200.0).round() / 200.0 * span;
                    if (v - a.neutral).abs() < span * 0.015 {
                        v = a.neutral;
                    }
                    let field = a.field;
                    edits.push((done, Box::new(move |s: &mut Settings| {
                        s.screen_filter.on = true;
                        *field(&mut s.screen_filter) = v;
                    })));
                }
            }
        }
        if row(ui, None, "Reset every adjustment", "", End::Nothing).clicked() {
            edits.push((true, Box::new(|s: &mut Settings| s.screen_filter.reset())));
        }
        note(
            ui,
            tr("Applied by Windows to everything on screen, so it costs no frames. Games in exclusive full screen skip it; borderless and windowed games get it."),
        );
    });
}
