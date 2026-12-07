//! VANTA's panel of small tools (Alt+W by default): a tall panel at the
//! screen's far edge — where Windows opens its own notification centre —
//! with the pieces switched on in Aesthetics › Widgets, one card each.
//!
//! Esc, the shortcut again, or a click anywhere else closes it. Closed, it
//! draws nothing and asks Windows nothing; only a running focus timer is
//! looked at, once, when its part is due to end.

use crate::TztRigApp;
use eframe::egui;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tzt_rig::display_control::{self, Monitor};
use tzt_rig::i18n::{tr, trf};
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::widgets::{
    self, calc, calendar, clipboard, desktops, launcher, prayer, radios, screen_time, shelf, timer,
    tray_icons, usb, world, Kind,
};

const ID: &str = "widgets-panel";
const TITLE: &str = "VANTA \u{2014} Widgets";
const WIDTH: f32 = 400.0;
const PAD: f32 = 14.0;
const BG: Color32 = Color32::from_rgb(28, 28, 31);
const CARD: Color32 = Color32::from_rgb(40, 40, 44);
const INSET: Color32 = Color32::from_rgb(52, 52, 58);
const LINE: Color32 = Color32::from_rgb(58, 58, 62);
const SUB: Color32 = Color32::from_rgb(150, 150, 160);
const TEXT: Color32 = Color32::from_rgb(238, 238, 242);
const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);
const GOOD: Color32 = Color32::from_rgb(48, 209, 88);
const ROW: f32 = 34.0;

/// What threads read for the panel.
#[derive(Default)]
struct Loaded {
    monitors: Option<Vec<Monitor>>,
    drives: Option<Vec<usb::Drive>>,
}

/// Panel state.
#[derive(Default)]
pub(crate) struct WidgetsPanel {
    pub open: bool,
    frames: u32,
    focused_once: bool,
    opened_at: Option<Instant>,
    reveal: super::popup::Reveal,
    query: String,
    icons: tzt_rig::app_icons::AppInfoCache,
    focus: timer::Focus,
    stopwatch: timer::Stopwatch,
    notes: String,
    notes_changed: Option<Instant>,
    loaded: Arc<Mutex<Loaded>>,
    /// A brightness the slider asked for, sent once it rests.
    brightness: Option<(isize, u32, Instant)>,
    tray: Vec<tray_icons::Icon>,
    desks: desktops::Desktops,
    day: screen_time::Day,
    /// A word on what just happened ("Copied"), for a moment.
    said: Option<(String, Instant)>,
    /// A shelf row is being dragged out.
    dragging: bool,
}

/// Where the reading side is, for rows painted by hand.
#[derive(Clone, Copy)]
struct Side {
    rtl: bool,
}

impl Side {
    fn now() -> Self {
        Self {
            rtl: tzt_rig::windows::ui_kit::rtl(),
        }
    }

    /// Text at the row's reading side, `dx` in from it.
    fn text(
        self,
        p: &egui::Painter,
        r: Rect,
        dx: f32,
        text: impl ToString,
        font: FontId,
        colour: Color32,
    ) -> Rect {
        let (x, align) = if self.rtl {
            (r.right() - dx, Align2::RIGHT_CENTER)
        } else {
            (r.left() + dx, Align2::LEFT_CENTER)
        };
        p.text(pos2(x, r.center().y), align, text, font, colour)
    }

    /// Text at the row's far side.
    fn far_text(
        self,
        p: &egui::Painter,
        r: Rect,
        dx: f32,
        text: impl ToString,
        font: FontId,
        colour: Color32,
    ) -> Rect {
        let (x, align) = if self.rtl {
            (r.left() + dx, Align2::LEFT_CENTER)
        } else {
            (r.right() - dx, Align2::RIGHT_CENTER)
        };
        p.text(pos2(x, r.center().y), align, text, font, colour)
    }

    /// The `n`th slot `w` wide from the row's far side.
    fn far_slot(self, r: Rect, w: f32, n: usize) -> Rect {
        let off = n as f32 * (w + 6.0);
        let left = if self.rtl {
            r.left() + off
        } else {
            r.right() - off - w
        };
        Rect::from_min_size(pos2(left, r.center().y - 13.0), vec2(w, 26.0))
    }
}

fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

fn row(ui: &mut egui::Ui, h: f32) -> Rect {
    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover())
        .0
}

/// A card with its piece's name over it.
fn card(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let r = row(ui, 20.0);
            Side::now().text(ui.painter(), r, 0.0, tr(title), font(11.5), SUB);
            add(ui);
        });
    ui.add_space(10.0);
}

/// A quiet line of words, where a piece has nothing to show.
fn hint(ui: &mut egui::Ui, text: &str) {
    let r = row(ui, 26.0);
    Side::now().text(ui.painter(), r, 0.0, tr(text), font(12.5), SUB);
}

/// A small button with words on it.
fn pill(
    ui: &mut egui::Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    strong: bool,
) -> bool {
    let resp = ui
        .interact(rect, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.15);
    let base = if strong { ACCENT } else { INSET };
    let fill = base.lerp_to_gamma(Color32::WHITE, 0.10 * t);
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font(12.5),
        TEXT,
    );
    resp.clicked()
}

/// A small round button with a sign on it: a cross, or an arrow.
fn round(
    ui: &mut egui::Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    cross: bool,
    tip: &str,
) -> bool {
    let resp = ui
        .interact(rect, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr(tip));
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.15);
    let c = rect.center();
    let p = ui.painter();
    p.circle_filled(c, 11.0, Color32::from_white_alpha((22.0 * t) as u8));
    let st = Stroke::new(1.5, SUB.lerp_to_gamma(TEXT, t));
    if cross {
        p.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], st);
        p.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], st);
    } else {
        p.line_segment([c + vec2(0.0, 4.0), c + vec2(0.0, -4.0)], st);
        p.line_segment([c + vec2(-3.5, -0.5), c + vec2(0.0, -4.0)], st);
        p.line_segment([c + vec2(3.5, -0.5), c + vec2(0.0, -4.0)], st);
    }
    resp.clicked()
}

/// A row that answers the pointer: its rect and whether it was clicked.
fn press_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    h: f32,
) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let t = ui
        .ctx()
        .animate_bool_with_time(ui.scope_id().with(id).with("h"), resp.hovered(), 0.15);
    if t > 0.0 {
        ui.painter().rect_filled(
            rect.expand2(vec2(6.0, 0.0)),
            8.0,
            Color32::from_white_alpha((14.0 * t) as u8),
        );
    }
    (rect, resp)
}

/// A slider drawn by hand, the same on either reading side: 0–1.
fn slider(
    ui: &mut egui::Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: f32,
) -> Option<f32> {
    let resp = ui.interact(
        rect.expand2(vec2(0.0, 8.0)),
        ui.scope_id().with(id),
        Sense::click_and_drag(),
    );
    let rtl = Side::now().rtl;
    let mut new = None;
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            new = Some(if rtl { 1.0 - t } else { t });
        }
    }
    let shown = new.unwrap_or(value).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(rect, 3.0, INSET);
    let x = if rtl {
        rect.right() - rect.width() * shown
    } else {
        rect.left() + rect.width() * shown
    };
    let filled = if rtl {
        Rect::from_min_max(pos2(x, rect.top()), rect.max)
    } else {
        Rect::from_min_max(rect.min, pos2(x, rect.bottom()))
    };
    p.rect_filled(filled, 3.0, ACCENT);
    p.circle_filled(pos2(x, rect.center().y), 7.0, Color32::WHITE);
    new
}

fn hm(seconds: u64) -> String {
    let (h, m) = screen_time::hours_minutes(seconds);
    if h > 0 {
        trf("{} h {} min", &[&h, &m])
    } else {
        trf("{} min", &[&m])
    }
}

impl TztRigApp {
    pub(crate) fn toggle_widgets_panel(&mut self) {
        if !widgets::current().on {
            return;
        }
        let p = &mut self.widgets_panel;
        p.open = !p.open;
        p.frames = 0;
        p.focused_once = false;
        p.opened_at = Some(Instant::now());
        p.query.clear();
    }

    /// The focus timer, looked at with the panel open or closed: a part
    /// that ended says so with a notification, and the next waits.
    fn step_focus(&mut self, ctx: &egui::Context) {
        let p = &mut self.widgets_panel;
        if !p.focus.running() {
            return;
        }
        let lengths = widgets::current().lengths();
        let now = Instant::now();
        match p.focus.step(lengths, now) {
            Some(ended) => {
                let (title, message) = match ended {
                    timer::Part::Work => ("Focus is over", "Time for a break."),
                    _ => ("The break is over", "Ready for the next round?"),
                };
                let _ = tzt_rig::notify::send(tr(title), tr(message));
            }
            // One look, when the part is due.
            None => {
                ctx.request_repaint_after(p.focus.left(lengths, now) + Duration::from_millis(50))
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn render_widgets_panel(&mut self, ctx: &egui::Context) {
        self.step_focus(ctx);
        if !self.widgets_panel.open {
            if self.widgets_panel.frames > 0 {
                // One hidden frame closes the window.
                ctx.show_viewport_immediate(
                    egui::ViewportId::from_hash_of(ID),
                    egui::ViewportBuilder::default().with_visible(false),
                    |_, _| {},
                );
                self.widgets_panel.frames = 0;
                self.widgets_panel.save_notes(true);
            }
            return;
        }
        let saved = widgets::current();
        if !saved.on {
            self.widgets_panel.open = false;
            return;
        }
        self.widgets_panel.frames += 1;
        if self.widgets_panel.frames == 1 {
            self.widgets_panel.reveal.start(self.dcomp_available);
            self.widgets_panel.read_all(&saved, ctx);
        }
        // Clocks and countdowns move by the second while it is open.
        ctx.request_repaint_after(Duration::from_millis(500));

        let rtl = tzt_rig::windows::ui_kit::rtl();
        // The main screen above the taskbar, where Windows opens its own.
        let screen = tzt_rig::win_opacity::work_area()
            .or_else(|| tzt_rig::geometry::monitor_rect_by_index(0))
            .unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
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
            .with_visible(!self.widgets_panel.reveal.hidden());

        let dcomp = self.dcomp_available;
        let main_hwnd = self.hwnd;
        let panel = &mut self.widgets_panel;
        let slide = panel
            .opened_at
            .map_or(1.0, |t| (t.elapsed().as_secs_f32() / 0.18).min(1.0));
        let slide = 1.0 - (1.0 - slide).powi(3);
        if slide < 1.0 {
            ctx.request_repaint();
        }
        let mut close = false;
        let mut edit: Option<widgets::Saved> = None;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            let k = vctx.pixels_per_point();
            let height = screen[3] / k;
            panel
                .reveal
                .tick(&vctx, TITLE, vec2(WIDTH, height), dcomp, main_hwnd);
            #[cfg(windows)]
            if panel.frames <= 3 {
                let hwnd = tzt_rig::win_opacity::find_hwnd(TITLE);
                // The far edge: right, or left where Windows reads right
                // to left.
                let x = if rtl {
                    screen[0]
                } else {
                    screen[0] + screen[2] - WIDTH * k
                };
                tzt_rig::win_opacity::move_window(hwnd, x as i32, screen[1] as i32);
                if panel.frames == 1 {
                    vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(WIDTH, height)));
                }
            }
            if !panel.reveal.hidden() && !panel.focused_once {
                vctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let focused = vctx.input(|i| i.viewport().focused).unwrap_or(false);
            if focused {
                panel.focused_once = true;
            } else if panel.focused_once && !panel.dragging {
                close = true;
            }
            if focused && !vctx.input(|i| i.pointer.any_down()) {
                panel.dragging = false;
            }
            if vctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if panel.query.is_empty() {
                    close = true;
                } else {
                    panel.query.clear();
                }
            }
            // Files dropped anywhere on the panel go to the shelf.
            let dropped: Vec<String> = vctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().display().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            });
            if !dropped.is_empty() && saved.has(Kind::Shelf) {
                let mut next = edit.clone().unwrap_or_else(|| saved.clone());
                shelf::add(&mut next.shelf, &dropped, widgets::SHELF_MAX);
                edit = Some(next);
            }

            let full = ui.max_rect();
            let from = if rtl { -1.0 } else { 1.0 };
            let rect = full.translate(vec2(from * (1.0 - slide) * WIDTH, 0.0));
            ui.painter().rect_filled(rect, 0.0, BG);
            let edge = if rtl {
                rect.right() - 0.5
            } else {
                rect.left() + 0.5
            };
            ui.painter().line_segment(
                [pos2(edge, rect.top()), pos2(edge, rect.bottom())],
                Stroke::new(1.0, LINE),
            );
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(PAD, 0.0)))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            content.set_clip_rect(rect);
            let ui = &mut content;
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(PAD);
            let side = Side::now();

            // The head: the day, and the way out.
            let head = row(ui, 34.0);
            let today = tzt_rig::taskbar_clock::now();
            side.text(
                ui.painter(),
                head,
                2.0,
                tr("Widgets"),
                tzt_rig::fonts::medium(18.0),
                TEXT,
            );
            if round(ui, side.far_slot(head, 26.0, 0), "close", true, "Close") {
                close = true;
            }
            if let Some((what, at)) = &panel.said {
                if at.elapsed() < Duration::from_secs(2) {
                    side.far_text(ui.painter(), head, 38.0, what, font(12.0), GOOD);
                }
            }
            let _ = today;
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for kind in saved.shown() {
                        match kind {
                            Kind::Search => panel.search(ui, &mut close),
                            Kind::Toggles => panel.toggles(ui),
                            Kind::Brightness => panel.brightness(ui),
                            Kind::Calendar => panel.calendar(ui, &saved),
                            Kind::Prayer => panel.prayer(ui, &saved),
                            Kind::World => panel.world(ui, &saved),
                            Kind::Timer => panel.timer(ui, &saved),
                            Kind::Clipboard => panel.clipboard(ui),
                            Kind::Notes => panel.notes(ui),
                            Kind::Shelf => panel.shelf(ui, &saved, &mut edit),
                            Kind::Usb => panel.usb(ui),
                            Kind::ScreenTime => panel.screen_time(ui),
                            Kind::Tray => {
                                if tzt_rig::tweaks::is_windows_11() {
                                    panel.tray(ui);
                                }
                            }
                            Kind::Desktops => panel.desktops(ui),
                        }
                    }
                    if saved.shown().is_empty() {
                        hint(
                            ui,
                            "Switch pieces on in Settings \u{203a} Aesthetics \u{203a} Widgets.",
                        );
                    }
                    ui.add_space(PAD);
                });
        });
        let panel = &mut self.widgets_panel;
        panel.send_brightness(false);
        panel.save_notes(false);
        if let Some(next) = edit {
            widgets::set(&next);
        }
        if close {
            panel.open = false;
            panel.send_brightness(true);
        }
        if !panel.open {
            // The next frame takes the window away.
            ctx.request_repaint();
        }
    }
}

impl WidgetsPanel {
    /// What a development run wants in the search field as it opens.
    #[cfg(debug_assertions)]
    pub(crate) fn type_in(&mut self, text: &str) {
        if text != "1" {
            text.clone_into(&mut self.query);
        }
    }

    fn say(&mut self, what: &str) {
        self.said = Some((tr(what).to_owned(), Instant::now()));
    }

    /// Everything the pieces show is read once as the panel opens: what
    /// takes a moment on threads, the rest here.
    fn read_all(&mut self, saved: &widgets::Saved, ctx: &egui::Context) {
        self.notes.clone_from(&saved.notes);
        self.notes_changed = None;
        if saved.has(Kind::Brightness) {
            let (loaded, ctx) = (Arc::clone(&self.loaded), ctx.clone());
            let _ = std::thread::Builder::new()
                .name("panel-screens".into())
                .spawn(move || {
                    let found = display_control::monitors();
                    loaded.lock_safe().monitors = Some(found);
                    ctx.request_repaint();
                });
        }
        if saved.has(Kind::Usb) {
            self.read_drives(ctx);
        }
        if saved.has(Kind::Toggles) {
            let ctx = ctx.clone();
            radios::refresh(move || ctx.request_repaint());
        }
        if saved.has(Kind::Tray) {
            self.tray = tray_icons::list();
        }
        if saved.has(Kind::Desktops) {
            self.desks = desktops::list();
        }
        if saved.has(Kind::ScreenTime) {
            self.day = widgets::watch::today_now();
        }
    }

    fn read_drives(&self, ctx: &egui::Context) {
        let (loaded, ctx) = (Arc::clone(&self.loaded), ctx.clone());
        let _ = std::thread::Builder::new()
            .name("panel-drives".into())
            .spawn(move || {
                let found = usb::list();
                loaded.lock_safe().drives = Some(found);
                ctx.request_repaint();
            });
    }

    /// Notes are written a moment after typing rests, and when the panel
    /// closes.
    fn save_notes(&mut self, now: bool) {
        let Some(at) = self.notes_changed else {
            return;
        };
        if now || at.elapsed() > Duration::from_millis(900) {
            let mut saved = widgets::current();
            saved.notes.clone_from(&self.notes);
            widgets::set(&saved);
            self.notes_changed = None;
        }
    }

    /// The screen is told its new brightness once the slider rests (a
    /// screen takes a moment over each change).
    fn send_brightness(&mut self, now: bool) {
        let Some((screen, value, at)) = self.brightness else {
            return;
        };
        if now || at.elapsed() > Duration::from_millis(120) {
            self.brightness = None;
            let _ = std::thread::Builder::new()
                .name("panel-brightness".into())
                .spawn(move || {
                    display_control::set_brightness(screen, value);
                });
        }
    }

    fn search(&mut self, ui: &mut egui::Ui, close: &mut bool) {
        let side = Side::now();
        let ctx = ui.ctx().clone();
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let field = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .frame(egui::Frame::NONE)
                        .hint_text(tr("Search apps, or type a sum"))
                        .text_color(TEXT)
                        .font(font(14.5))
                        .desired_width(f32::INFINITY),
                );
                if self.frames <= 4 {
                    field.request_focus();
                }
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if self.query.trim().is_empty() {
                    return;
                }
                ui.add_space(4.0);
                if let Some(value) = calc::work_out(&self.query) {
                    let shown = calc::show(value);
                    let (r, resp) = press_row(ui, "sum", 40.0);
                    side.text(
                        ui.painter(),
                        r,
                        2.0,
                        format!("\u{200e}= {shown}"),
                        tzt_rig::fonts::medium(20.0),
                        TEXT,
                    );
                    side.far_text(ui.painter(), r, 2.0, tr("Click to copy"), font(11.5), SUB);
                    if resp.clicked() || enter {
                        clipboard::copy_text(&shown);
                        self.say("Copied");
                    }
                    return;
                }
                let repaint = ctx.clone();
                let apps = launcher::apps(move || repaint.request_repaint());
                let found = launcher::search(&apps, &self.query, 6);
                if found.is_empty() {
                    hint(
                        ui,
                        if apps.is_empty() {
                            "Reading your apps…"
                        } else {
                            "Nothing by that name."
                        },
                    );
                    return;
                }
                for (i, app) in found.iter().enumerate() {
                    let (r, resp) = press_row(ui, ("app", i), ROW);
                    let icon = app.file().and_then(|f| self.icons.get(&ctx, f).1);
                    let slot = Rect::from_center_size(
                        pos2(
                            if side.rtl {
                                r.right() - 12.0
                            } else {
                                r.left() + 12.0
                            },
                            r.center().y,
                        ),
                        vec2(20.0, 20.0),
                    );
                    match icon {
                        Some(t) => {
                            ui.painter().image(
                                t.id(),
                                slot,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => {
                            ui.painter().rect_filled(slot.shrink(2.0), 4.0, ACCENT);
                        }
                    }
                    side.text(ui.painter(), r, 32.0, &app.name, font(13.5), TEXT);
                    if i == 0 {
                        side.far_text(ui.painter(), r, 2.0, "Enter", font(11.0), SUB);
                    }
                    if resp.clicked() || (enter && i == 0) {
                        launcher::open(app);
                        *close = true;
                    }
                }
            });
        ui.add_space(10.0);
    }

    fn toggles(&mut self, ui: &mut egui::Ui) {
        let now = radios::last();
        // A radio this PC doesn't have gets no tile; with neither, the
        // piece takes no room.
        let have: Vec<radios::Kind> = [radios::Kind::WiFi, radios::Kind::Bluetooth]
            .into_iter()
            .filter(|k| !now.known || now.of(*k).is_some())
            .collect();
        if have.is_empty() {
            return;
        }
        let r = row(ui, 58.0);
        let count = have.len();
        let w = (r.width() - 10.0 * (count - 1) as f32) / count as f32;
        let rtl = Side::now().rtl;
        for (i, kind) in have.into_iter().enumerate() {
            let n = if rtl { count - 1 - i } else { i };
            let tile = Rect::from_min_size(
                pos2(r.left() + n as f32 * (w + 10.0), r.top()),
                vec2(w, 58.0),
            );
            let state = now.of(kind);
            let resp = ui.interact(tile, ui.scope_id().with(("radio", i)), Sense::click());
            let on = state == Some(true);
            let t = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("on"), on, 0.18);
            let h = ui.ctx().animate_bool_with_time(
                resp.id.with("h"),
                resp.hovered() && state.is_some(),
                0.15,
            );
            let fill = CARD
                .lerp_to_gamma(ACCENT, t)
                .lerp_to_gamma(Color32::WHITE, 0.06 * h);
            ui.painter().rect_filled(tile, 12.0, fill);
            let side = Side::now();
            let top = Rect::from_min_max(tile.min, pos2(tile.right(), tile.center().y + 4.0));
            let bottom = Rect::from_min_max(pos2(tile.left(), tile.center().y - 2.0), tile.max);
            side.text(
                ui.painter(),
                top,
                12.0,
                kind.name(),
                tzt_rig::fonts::medium(13.5),
                TEXT,
            );
            let word = match state {
                Some(true) => "Switched on",
                Some(false) => "Switched off",
                None if now.known => "Not on this PC",
                None => "…",
            };
            side.text(
                ui.painter(),
                bottom,
                12.0,
                tr(word),
                font(11.5),
                TEXT.gamma_multiply(0.7),
            );
            if let Some(is_on) = state {
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    radios::switch(kind, !is_on, move || ctx.request_repaint());
                }
            }
        }
        ui.add_space(10.0);
    }

    fn brightness(&mut self, ui: &mut egui::Ui) {
        let screens: Option<Vec<Monitor>> = self.loaded.lock_safe().monitors.clone();
        card(ui, "Screen brightness", |ui| {
            let Some(screens) = screens else {
                hint(ui, "Asking the screens…");
                return;
            };
            let able: Vec<&Monitor> = screens.iter().filter(|m| m.brightness.is_some()).collect();
            if able.is_empty() {
                hint(ui, "No screen here lets its brightness be set.");
                return;
            }
            let side = Side::now();
            for (i, m) in able.iter().enumerate() {
                let Some((min, current, max)) = m.brightness else {
                    continue;
                };
                let span = max.saturating_sub(min).max(1) as f32;
                // What the slider last asked for shows until the screen is
                // read again.
                let asked = self
                    .brightness
                    .filter(|(s, _, _)| *s == m.hmonitor)
                    .map(|(_, v, _)| v);
                let value = ui
                    .ctx()
                    .data(|d| d.get_temp::<u32>(egui::Id::unique(("panel-bright", m.hmonitor))))
                    .or(asked)
                    .unwrap_or(current);
                let r = row(ui, ROW);
                if able.len() > 1 {
                    side.text(ui.painter(), r, 0.0, &m.name, font(12.0), SUB);
                }
                let pct = ((value.saturating_sub(min)) as f32 / span * 100.0).round();
                side.far_text(ui.painter(), r, 0.0, format!("{pct:.0}%"), font(12.0), TEXT);
                let lead = if able.len() > 1 { 110.0 } else { 0.0 };
                let bar = if side.rtl {
                    Rect::from_min_max(
                        pos2(r.left() + 44.0, r.center().y - 3.0),
                        pos2(r.right() - lead, r.center().y + 3.0),
                    )
                } else {
                    Rect::from_min_max(
                        pos2(r.left() + lead, r.center().y - 3.0),
                        pos2(r.right() - 44.0, r.center().y + 3.0),
                    )
                };
                if let Some(t) = slider(
                    ui,
                    bar,
                    ("bright", i),
                    (value.saturating_sub(min)) as f32 / span,
                ) {
                    let v = min + (t * span).round() as u32;
                    if v != value {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::unique(("panel-bright", m.hmonitor)), v)
                        });
                        self.brightness = Some((m.hmonitor, v, Instant::now()));
                        ui.ctx().request_repaint_after(Duration::from_millis(130));
                    }
                }
            }
        });
    }

    fn calendar(&mut self, ui: &mut egui::Ui, saved: &widgets::Saved) {
        let ctx = ui.ctx().clone();
        let state = calendar::coming(&saved.calendar, 4, move || ctx.request_repaint());
        card(ui, "Calendar", |ui| match state {
            calendar::State::Unset => hint(
                ui,
                "Choose a calendar in Settings \u{203a} Aesthetics \u{203a} Widgets.",
            ),
            calendar::State::Reading => hint(ui, "Reading the calendar…"),
            calendar::State::Failed => hint(ui, "The calendar couldn't be read."),
            calendar::State::Ready(events) if events.is_empty() => hint(ui, "Nothing coming up."),
            calendar::State::Ready(events) => {
                let side = Side::now();
                let hour24 = tzt_rig::taskbar_clock::current().clock.hour24;
                for e in &events {
                    let r = row(ui, 40.0);
                    let (day, minute) = calendar::when(e);
                    let day_word = match day {
                        d if d < 0 => tr("Now").to_owned(),
                        0 => tr("Today").to_owned(),
                        1 => tr("Tomorrow").to_owned(),
                        d => trf("In {} days", &[&d]),
                    };
                    let when = if e.all_day || day < 0 {
                        day_word
                    } else {
                        format!(
                            "{day_word} \u{00b7} {}",
                            prayer::clock(minute as f64, hour24)
                        )
                    };
                    let bar_x = if side.rtl {
                        r.right() - 1.5
                    } else {
                        r.left() + 1.5
                    };
                    ui.painter().line_segment(
                        [pos2(bar_x, r.top() + 6.0), pos2(bar_x, r.bottom() - 6.0)],
                        Stroke::new(3.0, ACCENT),
                    );
                    let top = Rect::from_min_max(r.min, pos2(r.right(), r.center().y + 3.0));
                    let bottom = Rect::from_min_max(pos2(r.left(), r.center().y - 1.0), r.max);
                    let title = clipboard::preview(
                        if e.title.is_empty() {
                            tr("Event")
                        } else {
                            &e.title
                        },
                        38,
                    );
                    side.text(ui.painter(), top, 12.0, title, font(13.5), TEXT);
                    let place = if e.place.is_empty() {
                        when
                    } else {
                        format!("{when} \u{00b7} {}", clipboard::preview(&e.place, 22))
                    };
                    side.text(ui.painter(), bottom, 12.0, place, font(11.5), SUB);
                }
            }
        });
    }

    fn prayer(&mut self, ui: &mut egui::Ui, saved: &widgets::Saved) {
        card(ui, "Prayer times", |ui| {
            let Some(city) = tzt_rig::weather::current().city else {
                hint(ui, "Choose the weather's city first: the times are for it.");
                return;
            };
            use chrono::{Datelike, Offset, Timelike};
            let now = chrono::Local::now();
            let offset = now.offset().fix().local_minus_utc() / 60;
            let Some(times) = prayer::times(
                (now.year(), now.month(), now.day()),
                city.latitude,
                city.longitude,
                offset,
                saved.prayer,
                saved.hanafi,
            ) else {
                hint(ui, "The times can't be worked out this far north or south.");
                return;
            };
            let minute = f64::from(now.hour() * 60 + now.minute()) + f64::from(now.second()) / 60.0;
            let (next, wait) = times.next(minute);
            let (h, m) = prayer::away(wait);
            let side = Side::now();
            let head = row(ui, 30.0);
            side.text(
                ui.painter(),
                head,
                0.0,
                tr(next),
                tzt_rig::fonts::medium(16.0),
                TEXT,
            );
            let away = if h > 0 {
                trf("in {} h {} min", &[&h, &m])
            } else {
                trf("in {} min", &[&m])
            };
            side.far_text(
                ui.painter(),
                head,
                0.0,
                away,
                font(12.5),
                ACCENT.lerp_to_gamma(Color32::WHITE, 0.3),
            );
            let hour24 = tzt_rig::taskbar_clock::current().clock.hour24;
            let r = row(ui, 44.0);
            let list = times.list();
            let w = r.width() / list.len() as f32;
            for (i, (name, at)) in list.into_iter().enumerate() {
                let n = if side.rtl { list.len() - 1 - i } else { i };
                let cell = Rect::from_min_size(
                    pos2(r.left() + n as f32 * w, r.top()),
                    vec2(w, r.height()),
                );
                let is_next = name == next;
                if is_next {
                    ui.painter()
                        .rect_filled(cell.shrink2(vec2(2.0, 0.0)), 8.0, INSET);
                }
                ui.painter().text(
                    pos2(cell.center().x, cell.top() + 13.0),
                    Align2::CENTER_CENTER,
                    tr(name),
                    font(11.0),
                    if is_next { TEXT } else { SUB },
                );
                ui.painter().text(
                    pos2(cell.center().x, cell.bottom() - 13.0),
                    Align2::CENTER_CENTER,
                    prayer::clock(at, hour24),
                    font(12.5),
                    TEXT,
                );
            }
            let foot = row(ui, 20.0);
            side.text(
                ui.painter(),
                foot,
                0.0,
                format!("{} \u{00b7} {}", city.name, tr(saved.prayer.name())),
                font(11.0),
                SUB,
            );
        });
    }

    fn world(&mut self, ui: &mut egui::Ui, saved: &widgets::Saved) {
        card(ui, "World clocks", |ui| {
            if saved.cities.is_empty() {
                hint(
                    ui,
                    "Choose cities in Settings \u{203a} Aesthetics \u{203a} Widgets.",
                );
                return;
            }
            let side = Side::now();
            let hour24 = tzt_rig::taskbar_clock::current().clock.hour24;
            for name in &saved.cities {
                let Some(there) = world::find(name).and_then(|c| world::now_in(c.zone)) else {
                    continue;
                };
                let r = row(ui, 38.0);
                let top = Rect::from_min_max(r.min, pos2(r.right(), r.center().y + 3.0));
                let bottom = Rect::from_min_max(pos2(r.left(), r.center().y - 1.0), r.max);
                side.text(ui.painter(), top, 0.0, tr(name), font(13.5), TEXT);
                let (way, h, m) = world::gap(there.ahead);
                let mut gap = match way {
                    std::cmp::Ordering::Equal => tr("Same time").to_owned(),
                    std::cmp::Ordering::Greater if m == 0 => trf("{} h ahead", &[&h]),
                    std::cmp::Ordering::Greater => trf("{} h {} min ahead", &[&h, &m]),
                    std::cmp::Ordering::Less if m == 0 => trf("{} h behind", &[&h]),
                    std::cmp::Ordering::Less => trf("{} h {} min behind", &[&h, &m]),
                };
                match there.day {
                    1 => gap = format!("{} \u{00b7} {gap}", tr("Tomorrow")),
                    -1 => gap = format!("{} \u{00b7} {gap}", tr("Yesterday")),
                    _ => {}
                }
                side.text(ui.painter(), bottom, 0.0, gap, font(11.5), SUB);
                side.far_text(
                    ui.painter(),
                    r,
                    0.0,
                    prayer::clock(f64::from(there.hour * 60 + there.minute), hour24),
                    tzt_rig::fonts::medium(18.0),
                    TEXT,
                );
            }
        });
    }

    fn timer(&mut self, ui: &mut egui::Ui, saved: &widgets::Saved) {
        let lengths = saved.lengths();
        let now = Instant::now();
        card(ui, "Focus timer and stopwatch", |ui| {
            let side = Side::now();
            let r = row(ui, 46.0);
            let left = self.focus.left(lengths, now);
            let top = Rect::from_min_max(r.min, pos2(r.right(), r.center().y));
            let bottom = Rect::from_min_max(pos2(r.left(), r.center().y), r.max);
            side.text(
                ui.painter(),
                top,
                0.0,
                tr(self.focus.part.name()),
                font(11.5),
                SUB,
            );
            side.text(
                ui.painter(),
                bottom,
                0.0,
                timer::clock(left),
                tzt_rig::fonts::medium(22.0),
                TEXT,
            );
            let label = if self.focus.running() {
                "Pause"
            } else {
                "Start"
            };
            if pill(
                ui,
                side.far_slot(r, 64.0, 0),
                "focus-go",
                tr(label),
                !self.focus.running(),
            ) {
                if self.focus.running() {
                    self.focus.pause(now);
                } else {
                    self.focus.start(now);
                }
            }
            if pill(
                ui,
                side.far_slot(r, 64.0, 1),
                "focus-skip",
                tr("Skip"),
                false,
            ) {
                self.focus.skip();
            }
            if pill(
                ui,
                side.far_slot(r, 64.0, 2),
                "focus-reset",
                tr("Reset"),
                false,
            ) {
                self.focus.reset();
            }
            // How far the part has come.
            let bar = row(ui, 8.0);
            let track = Rect::from_min_max(
                pos2(bar.left(), bar.center().y - 1.5),
                pos2(bar.right(), bar.center().y + 1.5),
            );
            ui.painter().rect_filled(track, 1.5, INSET);
            let done = track.width() * self.focus.progress(lengths, now);
            let filled = if side.rtl {
                Rect::from_min_max(pos2(track.right() - done, track.top()), track.max)
            } else {
                Rect::from_min_max(track.min, pos2(track.left() + done, track.bottom()))
            };
            ui.painter().rect_filled(filled, 1.5, ACCENT);
            ui.add_space(6.0);

            let r = row(ui, 36.0);
            let shown = self.stopwatch.shown(now);
            side.text(
                ui.painter(),
                r,
                0.0,
                timer::clock(shown),
                tzt_rig::fonts::medium(18.0),
                TEXT,
            );
            let label = if self.stopwatch.running() {
                "Stop"
            } else {
                "Start"
            };
            if pill(ui, side.far_slot(r, 64.0, 0), "watch-go", tr(label), false) {
                self.stopwatch.toggle(now);
            }
            if pill(
                ui,
                side.far_slot(r, 64.0, 1),
                "watch-reset",
                tr("Reset"),
                false,
            ) {
                self.stopwatch.reset();
            }
        });
    }

    fn clipboard(&mut self, ui: &mut egui::Ui) {
        let items = clipboard::list();
        let mut said = None;
        card(ui, "Clipboard history", |ui| {
            if items.is_empty() {
                hint(ui, "What you copy from now on shows here.");
                return;
            }
            let side = Side::now();
            for (i, text) in items.iter().enumerate().take(8) {
                let (r, resp) = press_row(ui, ("clip", i), ROW);
                let cross = side.far_slot(r, 26.0, 0);
                side.text(
                    ui.painter(),
                    r,
                    2.0,
                    clipboard::preview(text, 40),
                    font(13.0),
                    TEXT,
                );
                if round(ui, cross, ("clip-x", i), true, "Forget this") {
                    clipboard::forget(i);
                } else if resp.clicked() && clipboard::copy(i) {
                    said = Some("Copied");
                }
            }
            let foot = row(ui, 30.0);
            if pill(
                ui,
                side.far_slot(foot, 84.0, 0),
                "clip-clear",
                tr("Forget all"),
                false,
            ) {
                clipboard::clear();
            }
        });
        if let Some(what) = said {
            self.say(what);
        }
    }

    fn notes(&mut self, ui: &mut egui::Ui) {
        card(ui, "Quick notes", |ui| {
            egui::Frame::new()
                .fill(INSET)
                .corner_radius(8)
                .inner_margin(8)
                .show(ui, |ui| {
                    let edit = ui.add(
                        egui::TextEdit::multiline(&mut self.notes)
                            .frame(egui::Frame::NONE)
                            .hint_text(tr("Jot something down…"))
                            .text_color(TEXT)
                            .font(font(13.5))
                            .desired_rows(4)
                            .char_limit(widgets::NOTES_MAX / 4)
                            .desired_width(f32::INFINITY),
                    );
                    if edit.changed() {
                        self.notes_changed = Some(Instant::now());
                        ui.ctx().request_repaint_after(Duration::from_secs(1));
                    }
                });
            ui.add_space(4.0);
        });
    }

    fn shelf(
        &mut self,
        ui: &mut egui::Ui,
        saved: &widgets::Saved,
        edit: &mut Option<widgets::Saved>,
    ) {
        let mut remove: Option<usize> = None;
        let mut drag: Option<String> = None;
        card(ui, "File shelf", |ui| {
            if saved.shelf.is_empty() {
                hint(ui, "Drop files here; drag them out where they are wanted.");
                return;
            }
            let side = Side::now();
            for (i, path) in saved.shelf.iter().enumerate() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let body = if side.rtl {
                    Rect::from_min_max(pos2(r.left() + 34.0, r.top()), r.max)
                } else {
                    Rect::from_min_max(r.min, pos2(r.right() - 34.0, r.bottom()))
                };
                let resp = ui
                    .interact(
                        body,
                        ui.scope_id().with(("shelf", i)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text(path);
                if resp.hovered() {
                    ui.painter().rect_filled(
                        r.expand2(vec2(6.0, 0.0)),
                        8.0,
                        Color32::from_white_alpha(14),
                    );
                }
                let here = std::path::Path::new(path).exists();
                side.text(
                    ui.painter(),
                    r,
                    2.0,
                    clipboard::preview(&shelf::name(path), 40),
                    font(13.0),
                    if here { TEXT } else { SUB },
                );
                if round(
                    ui,
                    side.far_slot(r, 26.0, 0),
                    ("shelf-x", i),
                    true,
                    "Take off the shelf",
                ) {
                    remove = Some(i);
                }
                if resp.drag_started() && here {
                    drag = Some(path.clone());
                }
                if resp.double_clicked() && here {
                    tzt_rig::capture_link::open_path(std::path::Path::new(path));
                }
            }
        });
        if let Some(path) = drag {
            // The drag is Windows' own from here; the panel must not take
            // the pointer leaving it for a click elsewhere.
            self.dragging = shelf::drag(vec![path]);
        }
        if let Some(i) = remove {
            let mut next = edit.clone().unwrap_or_else(|| saved.clone());
            if i < next.shelf.len() {
                next.shelf.remove(i);
            }
            *edit = Some(next);
        }
    }

    fn usb(&mut self, ui: &mut egui::Ui) {
        let drives = self.loaded.lock_safe().drives.clone();
        let mut eject: Option<usb::Drive> = None;
        card(ui, "Eject drives", |ui| {
            let Some(drives) = drives else {
                hint(ui, "Looking for drives…");
                return;
            };
            if drives.is_empty() {
                hint(ui, "No drive to remove.");
                return;
            }
            let side = Side::now();
            for (i, d) in drives.iter().enumerate() {
                let r = row(ui, 40.0);
                let top = Rect::from_min_max(r.min, pos2(r.right(), r.center().y + 3.0));
                let bottom = Rect::from_min_max(pos2(r.left(), r.center().y - 1.0), r.max);
                let label = if d.label.is_empty() {
                    tr("Drive").to_owned()
                } else {
                    clipboard::preview(&d.label, 26)
                };
                side.text(
                    ui.painter(),
                    top,
                    0.0,
                    format!("{label} ({})", d.letter),
                    font(13.5),
                    TEXT,
                );
                side.text(
                    ui.painter(),
                    bottom,
                    0.0,
                    trf("{} free of {}", &[&usb::size(d.free), &usb::size(d.total)]),
                    font(11.5),
                    SUB,
                );
                if pill(
                    ui,
                    side.far_slot(r, 70.0, 0),
                    ("eject", i),
                    tr("Eject"),
                    false,
                ) {
                    eject = Some(d.clone());
                }
            }
        });
        if let Some(d) = eject {
            match usb::eject(&d.id) {
                Ok(()) => self.say("Safe to remove"),
                Err(usb::Refused::InUse) => self.say("In use: close what is open on it"),
                Err(usb::Refused::Gone) => {}
            }
            self.loaded.lock_safe().drives = None;
            self.read_drives(ui.ctx());
        }
    }

    fn screen_time(&mut self, ui: &mut egui::Ui) {
        let day = self.day.clone();
        card(ui, "Screen time", |ui| {
            let side = Side::now();
            let head = row(ui, 32.0);
            side.text(
                ui.painter(),
                head,
                0.0,
                hm(day.total()),
                tzt_rig::fonts::medium(18.0),
                TEXT,
            );
            side.far_text(ui.painter(), head, 0.0, tr("Today"), font(11.5), SUB);
            let most = day.most_used();
            let Some(top) = most.first().map(|(_, s)| *s).filter(|s| *s > 0) else {
                hint(ui, "Counting starts now.");
                return;
            };
            for (exe, seconds) in most.into_iter().take(5) {
                let r = row(ui, 30.0);
                side.text(
                    ui.painter(),
                    r,
                    0.0,
                    clipboard::preview(&screen_time::title(exe), 24),
                    font(12.5),
                    TEXT,
                );
                side.far_text(ui.painter(), r, 0.0, hm(seconds), font(11.5), SUB);
                let track = Rect::from_min_max(
                    pos2(r.left(), r.bottom() - 4.0),
                    pos2(r.right(), r.bottom() - 1.0),
                );
                ui.painter().rect_filled(track, 1.5, INSET);
                let w = track.width() * (seconds as f32 / top as f32);
                let filled = if side.rtl {
                    Rect::from_min_max(pos2(track.right() - w, track.top()), track.max)
                } else {
                    Rect::from_min_max(track.min, pos2(track.left() + w, track.bottom()))
                };
                ui.painter().rect_filled(filled, 1.5, ACCENT);
            }
        });
    }

    fn tray(&mut self, ui: &mut egui::Ui) {
        let dc = tzt_rig::theme::DialogColors::dark();
        let mut switched: Option<(usize, bool)> = None;
        card(ui, "Hidden tray icons", |ui| {
            if self.tray.is_empty() {
                hint(ui, "No tray icons to show.");
                return;
            }
            let side = Side::now();
            for (i, icon) in self.tray.iter().enumerate().take(14) {
                let r = row(ui, ROW);
                side.text(
                    ui.painter(),
                    r,
                    0.0,
                    clipboard::preview(&icon.name, 34),
                    font(13.0),
                    TEXT,
                );
                let slot = side.far_slot(r, 40.0, 0);
                let mut on = icon.shown;
                let mut child =
                    ui.new_child(egui::UiBuilder::new().max_rect(slot.expand2(vec2(0.0, 0.0))));
                if tzt_rig::windows::ui_kit::toggle(&mut child, &dc, &mut on).changed() {
                    switched = Some((i, on));
                }
            }
            let foot = row(ui, 22.0);
            side.text(
                ui.painter(),
                foot,
                0.0,
                tr("On: kept out on the taskbar."),
                font(11.0),
                SUB,
            );
        });
        if let Some((i, on)) = switched {
            if let Some(icon) = self.tray.get_mut(i) {
                if tray_icons::show_all(&icon.ids, on) {
                    icon.shown = on;
                }
            }
        }
    }

    fn desktops(&mut self, ui: &mut egui::Ui) {
        let mut go: Option<usize> = None;
        let mut add = false;
        card(ui, "Virtual desktops", |ui| {
            let side = Side::now();
            let r = row(ui, 40.0);
            let count = self.desks.names.len().min(8);
            let w = 40.0;
            for i in 0..=count {
                let x = if side.rtl {
                    r.right() - (i as f32 + 1.0) * (w + 6.0) + 6.0
                } else {
                    r.left() + i as f32 * (w + 6.0)
                };
                let chip = Rect::from_min_size(pos2(x, r.center().y - 15.0), vec2(w, 30.0));
                if i == count {
                    if pill(ui, chip, "desk-add", "+", false) {
                        add = true;
                    }
                    continue;
                }
                let name = &self.desks.names[i];
                let label = (i + 1).to_string();
                let current = i == self.desks.current;
                let resp = ui
                    .interact(chip, ui.scope_id().with(("desk", i)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if name.is_empty() {
                        trf("Desktop {}", &[&(i + 1)])
                    } else {
                        name.clone()
                    });
                let t = ui
                    .ctx()
                    .animate_bool_with_time(resp.id.with("on"), current, 0.18);
                ui.painter()
                    .rect_filled(chip, 8.0, INSET.lerp_to_gamma(ACCENT, t));
                ui.painter().text(
                    chip.center(),
                    Align2::CENTER_CENTER,
                    label,
                    font(13.0),
                    TEXT,
                );
                if resp.clicked() && !current {
                    go = Some(i);
                }
            }
        });
        if go.is_some() || add {
            // The keys go to Windows from a thread: they take a moment
            // each, and the panel closes as the desktop slides.
            let _ = std::thread::Builder::new()
                .name("desktops".into())
                .spawn(move || {
                    if let Some(i) = go {
                        desktops::go(i);
                    } else {
                        desktops::add();
                    }
                });
            self.open = false;
        }
    }
}
