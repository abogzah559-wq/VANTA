//! The island: the notch at the top of the screen opens, like a phone's
//! island, to show what is going on — what is playing (with its controls),
//! the volume as it changes, a clip or screenshot just saved — and, under
//! the pointer, a few quick actions. It closes again by itself.
//!
//! Two small threads feed it: one checks where the pointer is (so the
//! click-through overlay knows it is being pointed at) and one watches the
//! speakers' volume. Both only ask for a repaint when something changes.

use crate::capture_link::{self, Request};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tzt_core::media::{self, MediaKey, NowPlaying};

/// How long a passing event keeps the island open.
const VOLUME_FOR: Duration = Duration::from_millis(1800);
const TRACK_FOR: Duration = Duration::from_millis(3500);
const SAVED_FOR: Duration = Duration::from_millis(3000);
/// The pointer must be away this long before the island closes.
const LEAVE_AFTER: Duration = Duration::from_millis(350);

/// What the threads share with the drawing.
#[derive(Default)]
pub struct Shared {
    /// Where pointing opens the island, in screen pixels (left, top,
    /// right, bottom); `None` while it can't open.
    zone: Mutex<Option<[i32; 4]>>,
    /// Rung when the zone is set: the pointer's watcher sleeps on it while
    /// there is nowhere to open.
    zone_bell: std::sync::Condvar,
    /// The pointer is in the zone.
    hover: AtomicBool,
    /// The speakers' volume and mute, and when they last changed.
    volume: Mutex<Option<(f32, bool, Instant)>>,
}

/// Something passing that opens the island for a moment.
#[derive(Debug, Clone, PartialEq)]
enum Activity {
    Volume,
    Track,
    Saved(Request),
}

/// The island's state between frames.
pub struct Island {
    shared: Arc<Shared>,
    media: media::Watcher,
    now: Option<NowPlaying>,
    cover: Option<(u64, egui::TextureHandle)>,
    activity: Option<(Activity, Instant)>,
    last_track: Option<String>,
    last_volume: Option<Instant>,
    last_saved: Option<Instant>,
    left_at: Option<Instant>,
    hovered: bool,
    /// Play/pause just pressed: shown at once, before the player says so.
    toggled_at: Option<(bool, Instant)>,
    /// A narrow overlay's inner width (points at scale 1): the island keeps
    /// that width and stacks its content. `None`: the wide island.
    narrow: Option<f32>,
}

impl Island {
    /// Starts the island's two watcher threads.
    pub fn new(ctx: &egui::Context) -> Self {
        let shared = Arc::new(Shared::default());
        #[cfg(windows)]
        {
            spawn_pointer(Arc::clone(&shared), ctx.clone());
            spawn_volume(Arc::clone(&shared), ctx.clone());
        }
        #[cfg(not(windows))]
        let _ = ctx;
        Self {
            shared,
            media: media::Watcher::new(),
            now: None,
            cover: None,
            activity: None,
            last_track: None,
            last_volume: None,
            last_saved: None,
            left_at: None,
            hovered: false,
            toggled_at: None,
            narrow: None,
        }
    }

    /// Sets where pointing opens it (screen pixels), or `None`.
    pub fn set_zone(&self, zone: Option<[i32; 4]>) {
        let mut now = self.shared.zone.lock_safe();
        if *now != zone {
            *now = zone;
            self.shared.zone_bell.notify_all();
        }
    }

    /// The pointer is over it (or was a moment ago).
    pub fn hovered(&self) -> bool {
        self.hovered
    }

    /// Updates what the island shows; returns how open it should be: its
    /// width and the height under the numbers, in points at scale 1
    /// (zero = closed). `games` is false while a game fills the screen:
    /// then only saves open it, never the pointer or the music.
    pub fn update(&mut self, ctx: &egui::Context, calm: bool, narrow: Option<f32>) -> egui::Vec2 {
        self.narrow = narrow;
        let now = Instant::now();
        // Debug builds can hold it open, for a screenshot of its layout.
        let held_open = cfg!(debug_assertions) && std::env::var_os("TZT_RIG_ISLAND_OPEN").is_some();
        // Pointer: opens at once, closes a moment after it leaves.
        if held_open || self.shared.hover.load(Ordering::Relaxed) && calm {
            self.hovered = true;
            self.left_at = None;
        } else if self.hovered {
            let left = *self.left_at.get_or_insert(now);
            if now - left > LEAVE_AFTER {
                self.hovered = false;
                self.left_at = None;
            } else {
                ctx.request_repaint_after(LEAVE_AFTER);
            }
        }

        // Music: a new track opens it for a moment.
        // Not asked for while a game fills the screen: the island cannot
        // open for it there, and not asking lets the reading thread end.
        self.now = if calm || held_open {
            self.media.latest()
        } else {
            None
        };
        let title = self
            .now
            .as_ref()
            .filter(|n| n.playing)
            .map(|n| n.track.title.clone());
        if title.is_some() && title != self.last_track && self.last_track.is_some() && calm {
            self.activity = Some((Activity::Track, now));
        }
        if title.is_some() {
            self.last_track = title;
        }

        // Volume.
        let volume = *self.shared.volume.lock_safe();
        if let Some((_, _, at)) = volume {
            if self.last_volume.is_some_and(|l| l != at) && calm {
                self.activity = Some((Activity::Volume, now));
            }
            self.last_volume = Some(at);
        }

        // A clip, recording or screenshot just saved.
        if let Some(last) = capture_link::get().and_then(|l| l.status().last) {
            if self.last_saved.is_some_and(|l| l != last.at) {
                self.activity = Some((Activity::Saved(last.kind), now));
            }
            self.last_saved = Some(last.at);
        }

        if let Some((kind, at)) = &self.activity {
            let lasts = match kind {
                Activity::Volume => VOLUME_FOR,
                Activity::Track => TRACK_FOR,
                Activity::Saved(_) => SAVED_FOR,
            };
            if now - *at > lasts {
                self.activity = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        // While music plays the cover and title are read once a second.
        if self.hovered {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        if let Some(w) = self.narrow {
            // Same width as the overlay; only taller.
            let cover = Self::cover_side(w);
            let h = if self.hovered {
                if self.now.is_some() {
                    cover + 124.0
                } else {
                    100.0
                }
            } else {
                match &self.activity {
                    Some((Activity::Track, _)) => cover + 56.0,
                    Some((Activity::Volume, _)) => 48.0,
                    Some(_) => 54.0,
                    None => 0.0,
                }
            };
            return egui::vec2(0.0, h);
        }
        if self.hovered {
            egui::vec2(380.0, if self.now.is_some() { 96.0 } else { 70.0 })
        } else {
            match &self.activity {
                Some((Activity::Track, _)) => egui::vec2(340.0, 58.0),
                Some(_) => egui::vec2(300.0, 40.0),
                None => egui::Vec2::ZERO,
            }
        }
    }

    /// The cover's side in a narrow island `w` wide.
    fn cover_side(w: f32) -> f32 {
        (w - 16.0).clamp(60.0, 150.0)
    }

    /// The most room a narrow island `w` wide takes, so the overlay's
    /// window can hold it open.
    pub fn tallest(w: f32) -> f32 {
        // The open island's own height plus a little air, so neither the
        // rounded corners nor the shadow are cut by the window's edge.
        Self::cover_side(w) + 124.0 + 20.0
    }

    fn cover_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        let cover = self.now.as_ref()?.cover.as_ref()?;
        if self.cover.as_ref().map(|(id, _)| *id) != Some(cover.id) {
            let img = image::load_from_memory(&cover.bytes).ok()?;
            // Video covers are wide (and YouTube's often carry black bars):
            // the middle square is kept, so nothing is squeezed.
            let img = square_middle(img);
            // Big enough to stay sharp at any overlay size and screen scale.
            let img = img.thumbnail(384, 384).to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            let tex = ctx.load_texture("island-cover", color, egui::TextureOptions::LINEAR);
            self.cover = Some((cover.id, tex));
        }
        self.cover.as_ref().map(|(_, t)| t.id())
    }

    /// Draws what the island shows into `body` (the room under the
    /// numbers), faded in by `open` (0–1).
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        body: egui::Rect,
        open: f32,
        scale: f32,
        text: egui::Color32,
    ) {
        if open < 0.35 || body.height() < 8.0 {
            return;
        }
        let fade = ((open - 0.35) / 0.65).clamp(0.0, 1.0);
        let text = text.gamma_multiply(fade);
        let dim = egui::Color32::from_gray(170).gamma_multiply(fade);
        if self.narrow.is_some() {
            self.draw_narrow(ui, body, fade, scale, text, dim);
            return;
        }
        let pad = 12.0 * scale;
        let inner = body.shrink2(egui::vec2(pad, 4.0 * scale));
        let painter = ui.painter_at(body);
        let font = |s: f32| egui::FontId::proportional(s * scale);

        if !self.hovered {
            match self.activity.clone() {
                Some((Activity::Volume, _)) => {
                    let (level, muted, _) =
                        (*self.shared.volume.lock_safe()).unwrap_or((0.0, false, Instant::now()));
                    let y = inner.center().y;
                    let label = if muted {
                        tr("Muted").to_owned()
                    } else {
                        format!("{:.0}%", level * 100.0)
                    };
                    paint_glyph(
                        &painter,
                        egui::pos2(inner.left() + 8.0 * scale, y),
                        6.0 * scale,
                        Glyph::Speaker,
                        text,
                    );
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(inner.left() + 26.0 * scale, y - 3.0 * scale),
                        egui::pos2(inner.right() - 46.0 * scale, y + 3.0 * scale),
                    );
                    painter.rect_filled(
                        bar,
                        egui::CornerRadius::same(3),
                        egui::Color32::from_gray(60).gamma_multiply(fade),
                    );
                    let mut filled = bar;
                    filled.max.x = bar.min.x + bar.width() * if muted { 0.0 } else { level };
                    painter.rect_filled(filled, egui::CornerRadius::same(3), text);
                    painter.text(
                        egui::pos2(inner.right(), y),
                        egui::Align2::RIGHT_CENTER,
                        label,
                        font(12.0),
                        text,
                    );
                }
                Some((Activity::Saved(kind), _)) => {
                    let what = match kind {
                        Request::SaveReplay => tr("Clip saved"),
                        Request::Record => tr("Recording saved"),
                        Request::Screenshot => tr("Screenshot saved"),
                    };
                    painter.circle_filled(
                        egui::pos2(inner.left() + 7.0 * scale, inner.center().y),
                        7.0 * scale,
                        egui::Color32::from_rgb(52, 199, 89).gamma_multiply(fade),
                    );
                    painter.text(
                        egui::pos2(inner.left() + 22.0 * scale, inner.center().y),
                        egui::Align2::LEFT_CENTER,
                        what,
                        font(13.0),
                        text,
                    );
                }
                Some((Activity::Track, _)) => {
                    self.draw_track(ui, &painter, inner, scale, text, dim, false);
                }
                None => {}
            }
            return;
        }

        // Pointed at: the music (or the time) and the quick actions.
        let top = egui::Rect::from_min_max(
            inner.min,
            egui::pos2(inner.right(), inner.bottom() - 30.0 * scale),
        );
        if self.now.is_some() {
            self.draw_track(ui, &painter, top, scale, text, dim, true);
        } else {
            let clock = chrono::Local::now().format("%H:%M").to_string();
            painter.text(
                top.left_center(),
                egui::Align2::LEFT_CENTER,
                clock,
                font(22.0),
                text,
            );
            painter.text(
                top.right_center(),
                egui::Align2::RIGHT_CENTER,
                tr("Nothing playing"),
                font(12.0),
                dim,
            );
        }
        // Quick actions along the bottom.
        let row = egui::Rect::from_min_max(
            egui::pos2(inner.left(), inner.bottom() - 26.0 * scale),
            inner.max,
        );
        let actions: [(&str, Request); 3] = [
            ("Save the replay", Request::SaveReplay),
            ("Record", Request::Record),
            ("Screenshot", Request::Screenshot),
        ];
        let w = (row.width() - 2.0 * 8.0 * scale) / 3.0;
        for (i, (label, req)) in actions.into_iter().enumerate() {
            let r = egui::Rect::from_min_size(
                egui::pos2(row.left() + i as f32 * (w + 8.0 * scale), row.top()),
                egui::vec2(w, row.height()),
            );
            let resp = ui
                .interact(
                    r,
                    ui.scope_id().with(("island-act", i)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover = ui
                .ctx()
                .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            glass(&painter, r, r.height() / 2.0, hover, fade);
            let ic = egui::pos2(r.left() + r.height() * 0.62, r.center().y);
            action_icon(&painter, ic, 5.2 * scale, req, text, fade);
            painter.text(
                egui::pos2(ic.x + r.height() * 0.48, r.center().y),
                egui::Align2::LEFT_CENTER,
                tr(label),
                font(11.0),
                text,
            );
            if resp.clicked() {
                if let Some(l) = capture_link::get() {
                    l.request(req);
                }
            }
        }
    }

    /// The island in a narrow overlay: everything stacked, centred, to the
    /// overlay's own width — cover, title, controls, then the quick actions.
    fn draw_narrow(
        &mut self,
        ui: &mut egui::Ui,
        body: egui::Rect,
        fade: f32,
        scale: f32,
        text: egui::Color32,
        dim: egui::Color32,
    ) {
        let painter = ui.painter_at(body);
        let inner = body.shrink2(egui::vec2(8.0 * scale, 6.0 * scale));
        let font = |s: f32| egui::FontId::proportional(s * scale);
        let cx = inner.center().x;
        // A line cut to the width, centred at `y`.
        let line = |y: f32, s: &str, size: f32, color: egui::Color32| {
            let mut t = s.to_owned();
            loop {
                let g = painter.layout_no_wrap(t.clone(), font(size), color);
                if g.size().x <= inner.width() || t.chars().count() < 2 {
                    painter.galley(egui::pos2(cx - g.size().x / 2.0, y), g, color);
                    return;
                }
                t = t.chars().take(t.chars().count() - 2).collect::<String>() + "…";
                t = t.replace("……", "…");
            }
        };
        let mut y = inner.top();
        let show_track = self.hovered && self.now.is_some()
            || !self.hovered && matches!(self.activity, Some((Activity::Track, _)));
        if !self.hovered {
            match self.activity.clone() {
                Some((Activity::Volume, _)) => {
                    let (level, muted, _) =
                        (*self.shared.volume.lock_safe()).unwrap_or((0.0, false, Instant::now()));
                    let label = if muted {
                        tr("Muted").to_owned()
                    } else {
                        format!("{:.0}%", level * 100.0)
                    };
                    line(y, &label, 13.0, text);
                    let bar = egui::Rect::from_min_max(
                        egui::pos2(inner.left() + 4.0 * scale, y + 24.0 * scale),
                        egui::pos2(inner.right() - 4.0 * scale, y + 30.0 * scale),
                    );
                    painter.rect_filled(
                        bar,
                        3.0,
                        egui::Color32::from_gray(60).gamma_multiply(fade),
                    );
                    let mut filled = bar;
                    filled.max.x = bar.min.x + bar.width() * if muted { 0.0 } else { level };
                    painter.rect_filled(filled, 3.0, text);
                    return;
                }
                Some((Activity::Saved(kind), _)) => {
                    let what = match kind {
                        Request::SaveReplay => tr("Clip saved"),
                        Request::Record => tr("Recording saved"),
                        Request::Screenshot => tr("Screenshot saved"),
                    };
                    painter.circle_filled(
                        egui::pos2(cx, y + 10.0 * scale),
                        8.0 * scale,
                        egui::Color32::from_rgb(52, 199, 89).gamma_multiply(fade),
                    );
                    line(y + 24.0 * scale, what, 12.5, text);
                    return;
                }
                _ => {}
            }
        }
        if show_track {
            let Some(mut now) = self.now.clone() else {
                return;
            };
            if let Some((expected, at)) = self.toggled_at {
                if now.playing == expected || at.elapsed() > Duration::from_millis(1500) {
                    self.toggled_at = None;
                } else {
                    now.playing = expected;
                }
            }
            // Never wider than the room the overlay's shape leaves: a shape
            // that flares at the edges narrows the body.
            let side = (Self::cover_side(self.narrow.unwrap_or(150.0)) * scale)
                .min(inner.width())
                .max(1.0);
            let art =
                egui::Rect::from_min_size(egui::pos2(cx - side / 2.0, y), egui::vec2(side, side));
            match self.cover_texture(ui.ctx()) {
                Some(tex) => {
                    egui::Image::new(egui::load::SizedTexture::new(tex, art.size()))
                        .corner_radius(egui::CornerRadius::same((10.0 * scale) as u8))
                        .tint(egui::Color32::WHITE.gamma_multiply(fade))
                        .paint_at(ui, art);
                }
                None => {
                    painter.rect_filled(
                        art,
                        10.0 * scale,
                        egui::Color32::from_gray(48).gamma_multiply(fade),
                    );
                    paint_glyph(
                        &painter,
                        art.center(),
                        art.width() * 0.18,
                        Glyph::Play,
                        text,
                    );
                }
            }
            y = art.bottom() + 8.0 * scale;
            line(y, &now.track.title, 13.0, text);
            y += 18.0 * scale;
            if !now.track.artist.is_empty() {
                line(y, &now.track.artist, 11.0, dim);
            }
            y += 18.0 * scale;
            if self.hovered {
                let keys = [
                    (Glyph::Previous, MediaKey::Previous),
                    (
                        if now.playing {
                            Glyph::Pause
                        } else {
                            Glyph::Play
                        },
                        MediaKey::PlayPause,
                    ),
                    (Glyph::Next, MediaKey::Next),
                ];
                let bw = 30.0 * scale;
                for (i, (glyph, key)) in keys.into_iter().enumerate() {
                    let c = egui::pos2(cx + (i as f32 - 1.0) * bw, y + bw / 2.0);
                    let r = egui::Rect::from_center_size(c, egui::vec2(bw - 2.0, bw - 2.0));
                    let resp = ui.interact(
                        r,
                        ui.scope_id().with(("island-media", i)),
                        egui::Sense::click(),
                    );
                    if resp.hovered() {
                        painter.circle_filled(c, bw / 2.0 - 1.0, egui::Color32::from_gray(52));
                    }
                    paint_glyph(&painter, c, 6.0 * scale, glyph, text);
                    if resp.clicked() {
                        media::press(key);
                        if key == MediaKey::PlayPause {
                            self.toggled_at = Some((!now.playing, Instant::now()));
                        }
                        ui.ctx().request_repaint_after(Duration::from_millis(200));
                    }
                }
                y += bw + 6.0 * scale;
            }
        } else if self.hovered {
            let clock = chrono::Local::now().format("%H:%M").to_string();
            line(y, &clock, 22.0, text);
            y += 32.0 * scale;
            line(y, tr("Nothing playing"), 11.0, dim);
            y += 22.0 * scale;
        }
        if !self.hovered {
            return;
        }
        // The quick actions as three round buttons in a row.
        let bw = 28.0 * scale;
        let gap = 8.0 * scale;
        let actions: [(&str, Request); 3] = [
            ("Save the replay", Request::SaveReplay),
            ("Record", Request::Record),
            ("Screenshot", Request::Screenshot),
        ];
        for (i, (label, req)) in actions.into_iter().enumerate() {
            let c = egui::pos2(cx + (i as f32 - 1.0) * (bw + gap), y + bw / 2.0);
            let r = egui::Rect::from_center_size(c, egui::vec2(bw, bw));
            let resp = ui
                .interact(
                    r,
                    ui.scope_id().with(("island-act", i)),
                    egui::Sense::click(),
                )
                .on_hover_text(tr(label))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let hover = ui
                .ctx()
                .animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let r = r.expand(hover * 1.5 * scale);
            glass(&painter, r, r.width() / 2.0, hover, fade);
            action_icon(&painter, c, 6.0 * scale, req, text, fade);
            if resp.clicked() {
                if let Some(l) = capture_link::get() {
                    l.request(req);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_track(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        area: egui::Rect,
        scale: f32,
        text: egui::Color32,
        dim: egui::Color32,
        controls: bool,
    ) {
        let Some(mut now) = self.now.clone() else {
            return;
        };
        if let Some((expected, at)) = self.toggled_at {
            if now.playing == expected || at.elapsed() > Duration::from_millis(1500) {
                self.toggled_at = None;
            } else {
                now.playing = expected;
            }
        }
        let side = (area.height() - 4.0 * scale).clamp(16.0, 56.0 * scale);
        let art = egui::Rect::from_min_size(
            egui::pos2(area.left(), area.center().y - side / 2.0),
            egui::vec2(side, side),
        );
        match self.cover_texture(ui.ctx()) {
            Some(tex) => {
                egui::Image::new(egui::load::SizedTexture::new(tex, art.size()))
                    .corner_radius(egui::CornerRadius::same((8.0 * scale) as u8))
                    .paint_at(ui, art);
            }
            None => {
                painter.rect_filled(
                    art,
                    egui::CornerRadius::same((8.0 * scale) as u8),
                    egui::Color32::from_gray(48),
                );
                paint_glyph(painter, art.center(), art.width() * 0.22, Glyph::Play, text);
            }
        }
        let buttons_w = if controls { 96.0 * scale } else { 0.0 };
        let text_left = art.right() + 10.0 * scale;
        let text_w = (area.right() - buttons_w - text_left).max(20.0);
        let clip = egui::Rect::from_min_size(
            egui::pos2(text_left, area.top()),
            egui::vec2(text_w, area.height()),
        );
        let p = painter.with_clip_rect(clip);
        // One line, ending in an ellipsis where it would run under the buttons.
        let one = |s: &str, size: f32, color: egui::Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                s.to_owned(),
                egui::FontId::proportional(size * scale),
                color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(text_w - 6.0 * scale);
            painter.layout_job(job)
        };
        let t = one(&now.track.title, 13.5, text);
        let a = one(&now.track.artist, 11.5, dim);
        let total = t.size().y
            + if now.track.artist.is_empty() {
                0.0
            } else {
                a.size().y + 2.0
            };
        let mut y = area.center().y - total / 2.0;
        p.galley(egui::pos2(text_left, y), t.clone(), text);
        y += t.size().y + 2.0;
        if !now.track.artist.is_empty() {
            p.galley(egui::pos2(text_left, y), a, dim);
        }
        if controls {
            let keys = [
                (Glyph::Previous, MediaKey::Previous),
                (
                    if now.playing {
                        Glyph::Pause
                    } else {
                        Glyph::Play
                    },
                    MediaKey::PlayPause,
                ),
                (Glyph::Next, MediaKey::Next),
            ];
            let bw = 30.0 * scale;
            for (i, (glyph, key)) in keys.into_iter().enumerate() {
                let c = egui::pos2(
                    area.right() - buttons_w + bw / 2.0 + i as f32 * bw + 3.0 * scale,
                    area.center().y,
                );
                let r = egui::Rect::from_center_size(c, egui::vec2(bw - 2.0, bw - 2.0));
                let resp = ui.interact(
                    r,
                    ui.scope_id().with(("island-media", i)),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    painter.circle_filled(c, bw / 2.0 - 1.0, egui::Color32::from_gray(52));
                }
                paint_glyph(painter, c, 6.0 * scale, glyph, text);
                if resp.clicked() {
                    media::press(key);
                    if key == MediaKey::PlayPause {
                        self.toggled_at = Some((!now.playing, Instant::now()));
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(200));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Glyph {
    Play,
    Pause,
    Next,
    Previous,
    Speaker,
}

/// Player and speaker glyphs, painted (the app's fonts have none).
fn paint_glyph(p: &egui::Painter, c: egui::Pos2, r: f32, g: Glyph, color: egui::Color32) {
    let tri = |pts: Vec<egui::Pos2>| egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE);
    let at = |x: f32, y: f32| c + egui::vec2(x * r, y * r);
    match g {
        Glyph::Play => {
            p.add(tri(vec![at(-0.7, -1.0), at(1.0, 0.0), at(-0.7, 1.0)]));
        }
        Glyph::Pause => {
            for x in [-0.55, 0.55] {
                p.rect_filled(
                    egui::Rect::from_center_size(at(x, 0.0), egui::vec2(r * 0.5, r * 1.9)),
                    egui::CornerRadius::same(1),
                    color,
                );
            }
        }
        Glyph::Next | Glyph::Previous => {
            let d = if matches!(g, Glyph::Next) { 1.0 } else { -1.0 };
            p.add(tri(vec![at(-d, -0.9), at(0.1 * d, 0.0), at(-d, 0.9)]));
            p.add(tri(vec![
                at(-0.1 * d, -0.9),
                at(1.0 * d, 0.0),
                at(-0.1 * d, 0.9),
            ]));
            p.rect_filled(
                egui::Rect::from_center_size(at(1.1 * d, 0.0), egui::vec2(r * 0.25, r * 1.8)),
                egui::CornerRadius::ZERO,
                color,
            );
        }
        Glyph::Speaker => {
            p.rect_filled(
                egui::Rect::from_min_max(at(-1.0, -0.4), at(-0.4, 0.4)),
                egui::CornerRadius::ZERO,
                color,
            );
            p.add(tri(vec![
                at(-0.5, -0.4),
                at(0.3, -1.0),
                at(0.3, 1.0),
                at(-0.5, 0.4),
            ]));
            p.add(egui::Shape::line(
                (0..=8)
                    .map(|i| {
                        let a = -0.8 + 1.6 * i as f32 / 8.0;
                        at(0.6 + 0.6 * a.cos(), 0.9 * a.sin())
                    })
                    .collect(),
                egui::Stroke::new(r * 0.22, color),
            ));
        }
    }
}

/// The middle square of a picture, past any black bars at its sides or
/// top and bottom.
fn square_middle(img: image::DynamicImage) -> image::DynamicImage {
    let rgb = img.to_rgb8();
    let (w, h) = rgb.dimensions();
    let dark_row = |y: u32| {
        (0..w)
            .step_by(8)
            .all(|x| rgb.get_pixel(x, y).0.iter().all(|&c| c < 24))
    };
    let dark_col = |x: u32| {
        (0..h)
            .step_by(8)
            .all(|y| rgb.get_pixel(x, y).0.iter().all(|&c| c < 24))
    };
    let (mut top, mut bottom) = (0, h);
    while top + 8 < bottom && dark_row(top) {
        top += 1;
    }
    while bottom > top + 8 && dark_row(bottom - 1) {
        bottom -= 1;
    }
    let (mut left, mut right) = (0, w);
    while left + 8 < right && dark_col(left) {
        left += 1;
    }
    while right > left + 8 && dark_col(right - 1) {
        right -= 1;
    }
    let (cw, ch) = (right - left, bottom - top);
    let side = cw.min(ch);
    img.crop_imm(left + (cw - side) / 2, top + (ch - side) / 2, side, side)
}

/// While a game is in front: sleeps until the windows on screen change,
/// and says it did. False at once when no game is in front.
#[cfg(windows)]
fn rest_in_game() -> bool {
    use std::sync::{Condvar, Mutex, OnceLock};
    static NEWS: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
    let (count, bell) = NEWS.get_or_init(|| {
        crate::hub::on_window_change(|| {
            if let Some((count, bell)) = NEWS.get() {
                *count.lock_safe() += 1;
                bell.notify_all();
            }
        });
        (Mutex::new(0), Condvar::new())
    });
    // Counted before the look, so a change in between is not missed.
    let seen = *count.lock_safe();
    if !crate::hub::front().game {
        return false;
    }
    let guard = count.lock_safe();
    let _woken = bell
        .wait_while(guard, |now| *now == seen)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    true
}

/// Watches the pointer: sets `hover` when it is in the zone.
#[cfg(windows)]
fn spawn_pointer(shared: Arc<Shared>, ctx: egui::Context) {
    let _ = std::thread::Builder::new()
        .name("island-pointer".into())
        .spawn(move || loop {
            // With a game in front the island stays away: nothing is
            // looked at until the game leaves.
            if rest_in_game() {
                if shared.hover.swap(false, Ordering::Relaxed) {
                    ctx.request_repaint();
                }
                continue;
            }
            // Nowhere to open (the island or the overlay is off): asleep
            // until there is.
            let zone = {
                let guard = shared.zone.lock_safe();
                if guard.is_none() && shared.hover.swap(false, Ordering::Relaxed) {
                    ctx.request_repaint();
                }
                *shared
                    .zone_bell
                    .wait_while(guard, |zone| zone.is_none())
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            };
            let inside = match (zone, crate::win_opacity::cursor_position()) {
                (Some([l, t, r, b]), Some([x, y])) => x >= l && x < r && y >= t && y < b,
                _ => false,
            };
            if shared.hover.swap(inside, Ordering::Relaxed) != inside {
                ctx.request_repaint();
            }
            // Quick while the island could open and the pointer is in use
            // (or on it); slow while nobody touches the PC.
            let quick = inside || crate::win_opacity::input_idle_ms() < 1000;
            std::thread::sleep(Duration::from_millis(if quick { 60 } else { 400 }));
        });
}

/// Watches the speakers' volume: a change is stamped with its time.
/// Windows tells of each change (and of another device becoming the
/// default one); nothing is asked on a timer.
#[cfg(windows)]
fn spawn_volume(shared: Arc<Shared>, ctx: egui::Context) {
    let _ = std::thread::Builder::new()
        .name("island-volume".into())
        .spawn(move || volume_watch::run(&shared, &ctx));
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod volume_watch {
    use super::Shared;
    use crate::lock_ext::LockSafe;
    use eframe::egui;
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use windows::core::{implement, Result, PCWSTR};
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    /// Called by Windows on each change of the volume or the mute.
    #[implement(IAudioEndpointVolumeCallback)]
    struct Heard {
        shared: Arc<Shared>,
        ctx: egui::Context,
    }

    impl IAudioEndpointVolumeCallback_Impl for Heard_Impl {
        fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
            // SAFETY: Windows passes a valid structure for the call (null
            // is checked).
            let Some(d) = (unsafe { data.as_ref() }) else {
                return Ok(());
            };
            if self.shared.zone.lock_safe().is_some() {
                *self.shared.volume.lock_safe() =
                    Some((d.fMasterVolume, d.bMuted.as_bool(), Instant::now()));
                self.ctx.request_repaint();
            }
            Ok(())
        }
    }

    /// Called by Windows when another device becomes the default one.
    #[implement(IMMNotificationClient)]
    struct Devices(Mutex<Sender<()>>);

    impl IMMNotificationClient_Impl for Devices_Impl {
        fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
            Ok(())
        }
        fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> Result<()> {
            if flow == eRender && role == eMultimedia {
                let _ = self.0.lock_safe().send(());
            }
            Ok(())
        }
        fn OnPropertyValueChanged(
            &self,
            _id: &PCWSTR,
            _key: &windows::Win32::Foundation::PROPERTYKEY,
        ) -> Result<()> {
            Ok(())
        }
    }

    pub(super) fn run(shared: &Arc<Shared>, ctx: &egui::Context) {
        // SAFETY: COM for this thread, for its whole life; plain COM calls
        // on objects made here; the callbacks are registered and taken
        // away on the same objects.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(devices) =
                CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return;
            };
            let (tx, another_device) = std::sync::mpsc::channel::<()>();
            let watch: IMMNotificationClient = Devices(Mutex::new(tx)).into();
            let _ = devices.RegisterEndpointNotificationCallback(&watch);
            loop {
                let heard: IAudioEndpointVolumeCallback = Heard {
                    shared: Arc::clone(shared),
                    ctx: ctx.clone(),
                }
                .into();
                let volume = devices
                    .GetDefaultAudioEndpoint(eRender, eMultimedia)
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
                    .ok();
                if let Some(v) = &volume {
                    // Where it stands now, so the first change is a change.
                    if let (Ok(level), Ok(muted)) = (v.GetMasterVolumeLevelScalar(), v.GetMute()) {
                        *shared.volume.lock_safe() = Some((level, muted.as_bool(), Instant::now()));
                    }
                    let _ = v.RegisterControlChangeNotify(&heard);
                }
                // Asleep until another device becomes the default one.
                let go_on = another_device.recv().is_ok();
                if let Some(v) = &volume {
                    let _ = v.UnregisterControlChangeNotify(&heard);
                }
                if !go_on {
                    return;
                }
                while another_device.try_recv().is_ok() {}
            }
        }
    }
}
/// A frosted button: a soft light fill, a brighter rim on top, a thin
/// edge — like glass over the island.
fn glass(p: &egui::Painter, r: egui::Rect, radius: f32, hover: f32, fade: f32) {
    let cr = egui::CornerRadius::same(radius.min(255.0) as u8);
    let base = egui::Color32::from_white_alpha((18.0 + 16.0 * hover) as u8);
    p.rect_filled(r, cr, base.gamma_multiply(fade));
    // The sheen along the top half.
    let top = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.center().y));
    p.with_clip_rect(top).rect_filled(
        r.shrink(1.0),
        cr,
        egui::Color32::from_white_alpha((10.0 + 8.0 * hover) as u8).gamma_multiply(fade),
    );
    p.rect_stroke(
        r,
        cr,
        egui::Stroke::new(
            1.0,
            egui::Color32::from_white_alpha((26.0 + 20.0 * hover) as u8).gamma_multiply(fade),
        ),
        egui::StrokeKind::Inside,
    );
}

/// The quick actions' icons, drawn crisp at any size: the replay (a
/// turning-back arrow), recording (a red dot in a ring), the screenshot
/// (a camera).
fn action_icon(
    p: &egui::Painter,
    c: egui::Pos2,
    k: f32,
    req: Request,
    text: egui::Color32,
    fade: f32,
) {
    let st = egui::Stroke::new((k * 0.26).max(1.2), text.gamma_multiply(fade));
    match req {
        Request::SaveReplay => {
            // An arc turning back, its arrowhead at the start.
            let pts: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let a = (-40.0 + i as f32 * (280.0 / 24.0)).to_radians();
                    c + egui::vec2(a.cos(), a.sin()) * k
                })
                .collect();
            let head = pts[0];
            p.add(egui::Shape::line(pts, st));
            p.line_segment([head, head + egui::vec2(-k * 0.55, -k * 0.05)], st);
            p.line_segment([head, head + egui::vec2(k * 0.05, -k * 0.6)], st);
            // The clock's hands.
            p.line_segment([c, c + egui::vec2(0.0, -k * 0.5)], st);
            p.line_segment([c, c + egui::vec2(k * 0.35, k * 0.2)], st);
        }
        Request::Record => {
            p.circle_stroke(
                c,
                k,
                egui::Stroke::new(st.width, text.gamma_multiply(0.7 * fade)),
            );
            p.circle_filled(
                c,
                k * 0.62,
                egui::Color32::from_rgb(255, 69, 58).gamma_multiply(fade),
            );
        }
        _ => {
            let body = egui::Rect::from_center_size(
                c + egui::vec2(0.0, k * 0.15),
                egui::vec2(k * 2.2, k * 1.55),
            );
            p.rect_stroke(body, k * 0.35, st, egui::StrokeKind::Middle);
            let bump = egui::Rect::from_center_size(
                egui::pos2(c.x - k * 0.35, body.top() - k * 0.12),
                egui::vec2(k * 0.8, k * 0.3),
            );
            p.rect_filled(bump, k * 0.12, text.gamma_multiply(fade));
            p.circle_stroke(body.center(), k * 0.45, st);
        }
    }
}
