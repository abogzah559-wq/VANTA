//! The Aesthetics page's pictures, drawn here: a model desktop (a wallpaper,
//! a window, the taskbar with made-up apps) that follows the options as
//! they are chosen. Nothing in it is a picture of anybody's PC: it reads the
//! same on every machine and stays sharp at any size.
//!
//! Everything is laid out in the taskbar's own units (a taskbar is 48 high)
//! and scaled by `Desk::zoom` points per unit, so one drawing serves the
//! large preview at the top of a section and the small ones on its options.

use crate::taskbar_look::{wash, Back, Button, Mark, TaskbarLook};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind};

/// What is open on the model desktop, above the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Open {
    /// Only the desktop.
    Nothing,
    /// An app's window.
    #[default]
    Window,
    /// The Start menu, laid on this.
    Start(Sheet),
    /// Quick settings, laid on this.
    Panel(Sheet),
    /// A File Explorer window with its bars like this.
    Files(Wash),
    /// The Settings app with its pages laid on this.
    Settings(Wash),
}

/// What a menu of Windows is laid on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sheet {
    #[default]
    Windows,
    Clear,
    Glass,
    Midnight,
}

/// What a window's bars or pages are washed with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Wash {
    #[default]
    Windows,
    /// One surface with the window's own material.
    Seamless,
    /// VANTA's glass (`Desk::glass`).
    Glass,
    Accent,
    Midnight,
}

/// The line round a window.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Edge {
    #[default]
    Windows,
    Hidden,
    Colour(Color32),
}

/// What a window's title bar is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Title {
    #[default]
    Windows,
    DeepMica,
    Acrylic,
}

/// The size of the apps' icons on the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Icons {
    Small,
    #[default]
    Windows,
    Large,
}

/// The model desktop: everything the options change.
#[derive(Clone, Debug)]
pub struct Desk {
    /// Points per unit of the taskbar's own measure.
    pub zoom: f32,
    pub open: Open,
    /// The taskbar and Start are dark; so are the apps' windows.
    pub dark: bool,
    pub dark_apps: bool,
    /// Windows' own see-through surfaces.
    pub transparency: bool,
    pub accent: Color32,
    pub accent_titles: bool,
    pub bar: TaskbarLook,
    pub centre: bool,
    /// 0 icons only, 1 names when there is room, 2 always names.
    pub combine: u32,
    /// 0 hidden, 1 icon, 2 box, 3 icon and label.
    pub search: u32,
    pub task_view: bool,
    pub seconds: bool,
    pub hide_start: bool,
    pub icons: Icons,
    /// The room between the apps' buttons, in units (Windows' own is 0).
    pub gap: f32,
    pub desktop_icons: bool,
    pub arrows: bool,
    /// The clock: its time and date sizes (units), weights and colours;
    /// `None` leaves each as Windows draws it.
    pub clock: ClockText,
    /// VANTA's own clock stands in place of Windows': the room it takes, in
    /// units (0: Windows' clock is drawn). Its picture is laid over
    /// [`own_clock_slot`] by whoever draws the scene.
    pub own_clock: f32,
    /// The same for VANTA's own weather, over [`own_weather_slot`].
    pub own_weather: f32,
    /// The weather on the taskbar's far side: shown at all, its picture,
    /// its words, and how faint they are.
    pub weather: bool,
    pub weather_icon: bool,
    pub weather_text: bool,
    pub weather_soft: bool,
    /// A window's corners (units), the line round it and its title bar.
    pub win_corner: f32,
    pub win_edge: Edge,
    pub win_title: Title,
    /// The app under the pointer grows, as on a dock.
    pub grow: bool,
    /// Lines a dragged window sticks to: 0 none, 1 the screen's edges, 2
    /// other windows too.
    pub snap: u8,
    /// What the "glass" menus and windows are made of.
    pub glass: crate::glass::Glass,
}

/// How Windows' own clock is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockText {
    pub time_size: f32,
    pub date_size: f32,
    pub bold: bool,
    pub date: bool,
    pub time_colour: Option<Color32>,
    pub date_colour: Option<Color32>,
    /// The date is fainter than the time.
    pub soft_date: bool,
}

impl Default for ClockText {
    fn default() -> Self {
        ClockText {
            time_size: 12.0,
            date_size: 12.0,
            bold: false,
            date: true,
            time_colour: None,
            date_colour: None,
            soft_date: false,
        }
    }
}

impl Default for Desk {
    fn default() -> Self {
        Desk {
            zoom: 0.6,
            open: Open::Window,
            dark: true,
            dark_apps: true,
            transparency: true,
            accent: Color32::from_rgb(76, 194, 255),
            accent_titles: false,
            bar: TaskbarLook::default(),
            centre: true,
            combine: 0,
            search: 1,
            task_view: true,
            seconds: false,
            hide_start: false,
            icons: Icons::Windows,
            gap: 0.0,
            desktop_icons: true,
            arrows: true,
            clock: ClockText::default(),
            own_clock: 0.0,
            own_weather: 0.0,
            weather: true,
            weather_icon: true,
            weather_text: true,
            weather_soft: false,
            win_corner: 8.0,
            win_edge: Edge::Windows,
            win_title: Title::Windows,
            grow: false,
            snap: 0,
            glass: crate::glass::Glass::default(),
        }
    }
}

/// The taskbar's height in its own units.
pub const BAR: f32 = 48.0;

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn rgba(alpha: u8, c: [u8; 3]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], alpha)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// The wallpaper's colour at a place of the screen (`u`, `v` from 0 to 1):
/// a deep evening sky with three soft lights. Smooth everywhere, so it can
/// be drawn at any size from a coarse grid.
fn sky(u: f32, v: f32) -> Color32 {
    let base = mix(
        Color32::from_rgb(16, 20, 38),
        Color32::from_rgb(34, 30, 58),
        (u * 0.6 + v * 0.7).clamp(0.0, 1.0),
    );
    let glow = |c: Color32, cx: f32, cy: f32, r: f32, amount: f32, from: Color32| {
        let d = ((u - cx).powi(2) * 2.4 + (v - cy).powi(2)).sqrt() / r;
        let k = (1.0 - d).clamp(0.0, 1.0);
        mix(from, c, k * k * amount)
    };
    let c = glow(Color32::from_rgb(64, 96, 190), 0.22, 0.30, 0.70, 0.85, base);
    let c = glow(Color32::from_rgb(196, 92, 150), 0.80, 0.78, 0.62, 0.75, c);
    glow(Color32::from_rgb(52, 168, 172), 0.62, 0.12, 0.50, 0.55, c)
}

/// The wallpaper over `r`, as a part (`clip`) of a screen `screen`. `sharp`
/// adds its fine lines; without them it is the wallpaper seen through
/// frosted glass.
fn wallpaper(p: &Painter, screen: Rect, clip: Rect, sharp: bool) {
    let p = p.with_clip_rect(clip.intersect(p.clip_rect()));
    const NX: usize = 28;
    const NY: usize = 14;
    let mut mesh = egui::Mesh::default();
    for j in 0..=NY {
        for i in 0..=NX {
            let (u, v) = (i as f32 / NX as f32, j as f32 / NY as f32);
            mesh.colored_vertex(
                pos2(
                    screen.left() + u * screen.width(),
                    screen.top() + v * screen.height(),
                ),
                sky(u, v),
            );
        }
    }
    let row = (NX + 1) as u32;
    for j in 0..NY as u32 {
        for i in 0..NX as u32 {
            let a = j * row + i;
            mesh.add_triangle(a, a + 1, a + row + 1);
            mesh.add_triangle(a, a + row + 1, a + row);
        }
    }
    p.add(mesh);
    // Long thin bands of light across it: what glass blurs away.
    let bands: [(f32, f32, f32); 5] = [
        (0.06, 0.92, 0.10),
        (0.22, 1.02, 0.06),
        (0.48, 0.84, 0.08),
        (0.70, 0.96, 0.05),
        (0.86, 0.80, 0.07),
    ];
    for (x, y, strength) in bands {
        let from = pos2(
            screen.left() + x * screen.width(),
            screen.top() + y * screen.height(),
        );
        let to = from + vec2(screen.width() * 0.34, -screen.height() * 0.62);
        if sharp {
            p.line_segment(
                [from, to],
                Stroke::new(
                    (screen.height() * 0.006).max(1.0),
                    Color32::from_white_alpha((strength * 255.0) as u8),
                ),
            );
        } else {
            // The same light, spread out.
            p.line_segment(
                [from, to],
                Stroke::new(
                    screen.height() * 0.07,
                    Color32::from_white_alpha((strength * 40.0) as u8),
                ),
            );
        }
    }
}

/// The four made-up apps as textures (made once per run).
fn app_icons(ctx: &egui::Context) -> [egui::TextureId; 4] {
    let id = egui::Id::unique("preview-draw-apps");
    if let Some(kept) = ctx.data(|d| d.get_temp::<[egui::TextureHandle; 4]>(id)) {
        return kept.map(|t| t.id());
    }
    let made = crate::sample_icons::all().clone().map(|img| {
        ctx.load_texture(
            "preview-app",
            egui::ColorImage::from_rgba_unmultiplied(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        )
    });
    let ids = made.clone().map(|t| t.id());
    ctx.data_mut(|d| d.insert_temp(id, made));
    ids
}

const UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

/// The words on the taskbar, light or dark by what they lie on.
fn ink(d: &Desk) -> Color32 {
    let light_bar = d.bar.back == Back::Windows && !d.dark;
    if light_bar {
        Color32::from_gray(28)
    } else {
        Color32::from_gray(245)
    }
}

/// What the bar is laid on, drawn over `bar` (the wallpaper is under it).
fn bar_back(p: &Painter, screen: Rect, bar: Rect, d: &Desk) {
    let z = d.zoom;
    let look = &d.bar;
    let inset = f32::from(look.bar_inset.min(12)) * z;
    let plate = Rect::from_min_max(
        pos2(bar.left() + inset, bar.top() + inset / 2.0),
        pos2(bar.right() - inset, bar.bottom() - inset / 2.0),
    );
    let corner = f32::from(look.bar_corner.min(20)) * z;
    let fill = |colour: Color32| p.rect_filled(plate, corner, colour);
    match look.back {
        Back::Windows => {
            let solid = if d.dark {
                Color32::from_rgb(28, 28, 30)
            } else {
                Color32::from_rgb(238, 238, 240)
            };
            if d.transparency {
                // Windows' own see-through bar: the wallpaper, softened,
                // under most of its colour.
                wallpaper(p, screen, plate, false);
                fill(solid.gamma_multiply(0.80));
            } else {
                fill(solid);
            }
        }
        Back::Clear => {
            let (a, c) = wash([0, 0, 0], 0, look.back_dim);
            if a > 0 {
                fill(rgba(a, c));
            }
        }
        Back::Glass => {
            wallpaper(p, screen, plate, false);
            // Glass keeps a veil of its own even with no tint.
            fill(Color32::from_black_alpha(46));
            let (a, c) = wash(look.back_colour, look.back_strength, look.back_dim);
            fill(rgba(a, c));
        }
        Back::Colour => {
            let (a, c) = wash(look.back_colour, look.back_strength, look.back_dim);
            fill(rgba(a, c));
        }
        Back::Gradient => {
            let (a1, c1) = wash(look.back_colour, look.back_strength, look.back_dim);
            let (a2, c2) = wash(look.back_colour2, look.back_strength, look.back_dim);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(plate.left_top(), rgba(a1, c1));
            mesh.colored_vertex(plate.right_top(), rgba(a2, c2));
            mesh.colored_vertex(plate.right_bottom(), rgba(a2, c2));
            mesh.colored_vertex(plate.left_bottom(), rgba(a1, c1));
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.with_clip_rect(plate.intersect(p.clip_rect())).add(mesh);
        }
    }
    // The thin line along its edge (Windows' own bar always has it).
    let lined = match look.back {
        Back::Windows => true,
        _ => look.line,
    };
    if lined && look.bar_inset == 0 {
        p.line_segment(
            [bar.left_top(), bar.right_top()],
            Stroke::new(1.0, ink(d).gamma_multiply(0.10)),
        );
    }
}

/// What lies behind one app's button. `active` is the app in front,
/// `running` one that is open behind it.
fn button_back(p: &Painter, slot: Rect, d: &Desk, active: bool) {
    let z = d.zoom;
    let look = &d.bar;
    let plate = slot.shrink2(vec2(2.0 * z, 4.0 * z));
    let colour = look.button_colour.unwrap_or([255, 255, 255]);
    let shown = (f32::from(look.button_opacity.min(100)) * 2.55).round() as u8;
    match look.button {
        Button::Windows => {
            if active {
                p.rect_filled(plate, 4.0 * z, ink(d).gamma_multiply(0.09));
                p.rect_stroke(
                    plate,
                    4.0 * z,
                    Stroke::new(1.0, ink(d).gamma_multiply(0.07)),
                    StrokeKind::Inside,
                );
            }
        }
        Button::None => {}
        Button::Square | Button::Pill => {
            let corner = if look.button == Button::Pill {
                plate.height() / 2.0
            } else {
                f32::from(look.button_corner.min(16)) * z
            };
            p.rect_filled(plate, corner, rgba(shown, colour));
            if look.button_border > 0 {
                p.rect_stroke(
                    plate,
                    corner,
                    Stroke::new(
                        (f32::from(look.button_border.min(3)) * z).max(1.0),
                        rgba(shown.saturating_add(40), colour),
                    ),
                    StrokeKind::Inside,
                );
            }
        }
        Button::Outline => {
            let corner = f32::from(look.button_corner.min(16)) * z;
            p.rect_filled(plate, corner, rgba(shown / 4, colour));
            p.rect_stroke(
                plate,
                corner,
                Stroke::new(
                    (f32::from(look.button_border.clamp(1, 3)) * z).max(1.0),
                    rgba(shown, colour),
                ),
                StrokeKind::Inside,
            );
        }
    }
}

/// The mark under a running app.
fn running_mark(p: &Painter, slot: Rect, d: &Desk, active: bool) {
    if d.bar.mark == Mark::Hidden {
        return;
    }
    let z = d.zoom;
    let colour = match (d.bar.mark_colour, active) {
        (Some(c), _) => rgb(c),
        (None, true) => d.accent,
        (None, false) => ink(d).gamma_multiply(0.55),
    };
    let w = if active { 16.0 } else { 6.0 } * z;
    let line = Rect::from_center_size(
        pos2(slot.center().x, slot.bottom() - 2.5 * z),
        vec2(w, (3.0 * z).max(1.5)),
    );
    p.rect_filled(line, line.height() / 2.0, colour);
}

/// Windows' mark: four squares.
fn start_mark(p: &Painter, c: Pos2, side: f32, d: &Desk) {
    let s = side * 0.46;
    let gap = side * 0.08;
    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let min = pos2(
            c.x - side / 2.0 + dx * (s + gap),
            c.y - side / 2.0 + dy * (s + gap),
        );
        p.rect_filled(
            Rect::from_min_size(min, vec2(s, s)),
            side * 0.05,
            mix(d.accent, Color32::from_rgb(40, 120, 255), 0.35),
        );
    }
}

fn magnifier(p: &Painter, c: Pos2, r: f32, colour: Color32, z: f32) {
    let st = Stroke::new((1.6 * z).max(1.0), colour);
    p.circle_stroke(c + vec2(-r * 0.15, -r * 0.15), r * 0.62, st);
    p.line_segment(
        [c + vec2(r * 0.32, r * 0.32), c + vec2(r * 0.85, r * 0.85)],
        st,
    );
}

/// Where VANTA's own clock goes on the taskbar of `screen`: the far end,
/// the taskbar's whole height.
pub fn own_clock_slot(screen: Rect, d: &Desk) -> Rect {
    let z = d.zoom;
    Rect::from_min_max(
        pos2(screen.right() - d.own_clock * z, screen.bottom() - BAR * z),
        screen.max,
    )
}

/// Where VANTA's own weather goes on the taskbar of `screen`: the near end,
/// where Windows' weather is.
pub fn own_weather_slot(screen: Rect, d: &Desk) -> Rect {
    let z = d.zoom;
    Rect::from_min_max(
        pos2(screen.left(), screen.bottom() - BAR * z),
        pos2(screen.left() + d.own_weather * z, screen.bottom()),
    )
}

/// The taskbar along the bottom of `screen`.
pub fn taskbar(p: &Painter, screen: Rect, d: &Desk) {
    let z = d.zoom;
    let bar = Rect::from_min_max(pos2(screen.left(), screen.bottom() - BAR * z), screen.max);
    let p = &p.with_clip_rect(screen.intersect(p.clip_rect()));
    bar_back(p, screen, bar, d);
    let ink = ink(d);
    let cy = bar.center().y;
    let icon = match d.icons {
        Icons::Small => 18.0,
        Icons::Windows => 24.0,
        Icons::Large => 32.0,
    } * z;
    let slot_w = 44.0 * z;
    let gap = d.gap * 2.0 * z;
    let label_w = if d.combine == 2 { 96.0 * z } else { 0.0 };
    let apps = app_icons(p.ctx());

    // What stands before the apps, with the room each takes.
    let start_w = if d.hide_start { 0.0 } else { slot_w };
    let search_w = match d.search {
        1 => slot_w,
        2 => 200.0 * z,
        3 => 104.0 * z,
        _ => 0.0,
    };
    let view_w = if d.task_view { slot_w } else { 0.0 };
    let apps_w = apps.len() as f32 * (slot_w + label_w + gap);
    let total = start_w + search_w + view_w + apps_w;
    let mut x = if d.centre {
        bar.center().x - total / 2.0
    } else {
        bar.left() + 8.0 * z
    };

    if start_w > 0.0 {
        start_mark(p, pos2(x + slot_w / 2.0, cy), 20.0 * z, d);
        x += start_w;
    }
    match d.search {
        1 => magnifier(p, pos2(x + slot_w / 2.0, cy), 9.0 * z, ink, z),
        2 | 3 => {
            let field = Rect::from_min_max(
                pos2(x + 4.0 * z, cy - 16.0 * z),
                pos2(x + search_w - 4.0 * z, cy + 16.0 * z),
            );
            p.rect_filled(field, field.height() / 2.0, ink.gamma_multiply(0.09));
            p.rect_stroke(
                field,
                field.height() / 2.0,
                Stroke::new(1.0, ink.gamma_multiply(0.10)),
                StrokeKind::Inside,
            );
            magnifier(p, pos2(field.left() + 20.0 * z, cy), 8.0 * z, ink, z);
            p.text(
                pos2(field.left() + 36.0 * z, cy),
                Align2::LEFT_CENTER,
                "Search",
                egui::FontId::proportional((13.0 * z).max(6.0)),
                ink.gamma_multiply(0.75),
            );
        }
        _ => {}
    }
    x += search_w;
    if d.task_view {
        let c = pos2(x + slot_w / 2.0, cy);
        let st = Stroke::new((1.5 * z).max(1.0), ink);
        p.rect_stroke(
            Rect::from_center_size(c + vec2(-2.5 * z, 2.0 * z), vec2(13.0 * z, 11.0 * z)),
            2.0 * z,
            st,
            StrokeKind::Middle,
        );
        p.rect_filled(
            Rect::from_center_size(c + vec2(3.0 * z, -2.5 * z), vec2(13.0 * z, 11.0 * z)),
            2.0 * z,
            ink.gamma_multiply(0.35),
        );
        x += view_w;
    }

    // The apps: the first is in front, the second open behind it.
    let names = ["Browser", "Music", "Chat", "Game"];
    for (i, tex) in apps.iter().enumerate() {
        x += gap / 2.0;
        let slot = Rect::from_min_max(pos2(x, bar.top()), pos2(x + slot_w + label_w, bar.bottom()));
        let (active, running) = (i == 0, i < 2);
        button_back(p, slot, d, active);
        // With "grow", the third app is the one under the pointer.
        let grown = if d.grow && i == 2 { 1.3 } else { 1.0 };
        let at = Rect::from_center_size(
            pos2(x + slot_w / 2.0, cy - (grown - 1.0) * icon * 0.25),
            vec2(icon * grown, icon * grown),
        );
        p.image(*tex, at, UV, Color32::WHITE);
        if label_w > 0.0 {
            p.text(
                pos2(x + slot_w, cy),
                Align2::LEFT_CENTER,
                names[i],
                egui::FontId::proportional((12.0 * z).max(6.0)),
                ink.gamma_multiply(if running { 0.95 } else { 0.7 }),
            );
        }
        if running {
            running_mark(p, slot, d, active);
        }
        x += slot_w + label_w + gap / 2.0;
    }

    // The far side: the tray, then the clock at the very end.
    let end = bar.right() - 14.0 * z;
    let time = if d.seconds { "12:30:45" } else { "12:30" };
    let c = &d.clock;
    let time_font = if c.bold {
        crate::fonts::medium((c.time_size * z).max(6.0))
    } else {
        egui::FontId::proportional((c.time_size * z).max(6.0))
    };
    let time_ink = c.time_colour.unwrap_or(ink);
    let date_ink = c
        .date_colour
        .unwrap_or(ink)
        .gamma_multiply(if c.soft_date { 0.7 } else { 1.0 });
    let lines = if c.date { 2.0 } else { 1.0 };
    let block = (c.time_size + if c.date { c.date_size + 3.0 } else { 0.0 }) * z;
    let top = cy - block / 2.0;
    let own = d.own_clock > 0.0;
    let time_w = if own {
        0.0
    } else {
        p.text(pos2(end, top), Align2::RIGHT_TOP, time, time_font, time_ink)
            .width()
    };
    let mut clock_w = if own {
        (d.own_clock - 14.0).max(0.0) * z
    } else {
        time_w
    };
    if lines > 1.0 && !own {
        let w = p
            .text(
                pos2(end, top + (c.time_size + 3.0) * z),
                Align2::RIGHT_TOP,
                "6/12/2026",
                egui::FontId::proportional((c.date_size * z).max(5.0)),
                date_ink,
            )
            .width();
        clock_w = clock_w.max(w);
    }
    // Sound, network and the small arrow, as plain marks.
    let mut tx = end - clock_w - 22.0 * z;
    let st = Stroke::new((1.5 * z).max(1.0), ink);
    // Sound: a small speaker.
    p.rect_filled(
        Rect::from_center_size(pos2(tx - 3.0 * z, cy), vec2(4.0 * z, 6.0 * z)),
        1.0,
        ink,
    );
    p.line_segment(
        [
            pos2(tx + 3.0 * z, cy - 4.0 * z),
            pos2(tx + 3.0 * z, cy + 4.0 * z),
        ],
        st,
    );
    tx -= 24.0 * z;
    // Network: three arcs as bars.
    for k in 0..3 {
        let h = (4.0 + 3.5 * k as f32) * z;
        p.rect_filled(
            Rect::from_min_max(
                pos2(tx - 6.0 * z + k as f32 * 5.0 * z, cy + 6.0 * z - h),
                pos2(tx - 3.0 * z + k as f32 * 5.0 * z, cy + 6.0 * z),
            ),
            1.0,
            ink,
        );
    }
    tx -= 26.0 * z;
    p.line_segment(
        [pos2(tx - 4.0 * z, cy + 2.0 * z), pos2(tx, cy - 2.0 * z)],
        st,
    );
    p.line_segment(
        [pos2(tx, cy - 2.0 * z), pos2(tx + 4.0 * z, cy + 2.0 * z)],
        st,
    );

    // The weather, on the near side when the apps are in the middle.
    if d.weather && d.centre && d.own_weather <= 0.0 {
        let wx = bar.left() + 16.0 * z;
        let faint = if d.weather_soft { 0.55 } else { 1.0 };
        let mut tx = wx;
        if d.weather_icon {
            p.circle_filled(
                pos2(wx + 10.0 * z, cy),
                8.0 * z,
                Color32::from_rgb(255, 196, 64),
            );
            tx += 26.0 * z;
        }
        if d.weather_text {
            p.text(
                pos2(tx, cy - 7.0 * z),
                Align2::LEFT_CENTER,
                "24°",
                egui::FontId::proportional((12.0 * z).max(6.0)),
                ink.gamma_multiply(faint),
            );
            p.text(
                pos2(tx, cy + 8.0 * z),
                Align2::LEFT_CENTER,
                "Sunny",
                egui::FontId::proportional((11.0 * z).max(5.0)),
                ink.gamma_multiply(0.7 * faint),
            );
        }
    }
}

/// A shortcut on the desktop: an app's icon, its arrow, its name as a line.
fn shortcut(p: &Painter, c: Pos2, tex: egui::TextureId, d: &Desk) {
    let z = d.zoom;
    let side = 44.0 * z;
    let at = Rect::from_center_size(c, vec2(side, side));
    p.image(tex, at, UV, Color32::WHITE);
    if d.arrows {
        let a = Rect::from_min_size(
            pos2(at.left(), at.bottom() - side * 0.36),
            vec2(side * 0.36, side * 0.36),
        );
        p.rect_filled(a, 2.0 * z, Color32::WHITE);
        let st = Stroke::new((1.6 * z).max(1.0), Color32::from_rgb(20, 110, 235));
        let (from, tip) = (
            a.left_bottom() + vec2(a.width() * 0.25, -a.height() * 0.25),
            a.right_top() + vec2(-a.width() * 0.25, a.height() * 0.25),
        );
        p.line_segment([from, tip], st);
        p.line_segment([tip, tip + vec2(-a.width() * 0.34, 0.0)], st);
        p.line_segment([tip, tip + vec2(0.0, a.height() * 0.34)], st);
    }
    p.rect_filled(
        Rect::from_center_size(
            c + vec2(0.0, side * 0.78),
            vec2(side * 0.9, (4.0 * z).max(2.0)),
        ),
        2.0,
        Color32::from_white_alpha(210),
    );
}

/// An app's window, as Windows draws one: a title bar with its three
/// buttons, a side list and lines of text.
pub fn window(p: &Painter, screen: Rect, r: Rect, d: &Desk) {
    let z = d.zoom;
    let corner = d.win_corner * z;
    for (grow, alpha) in [(18.0, 10u8), (10.0, 16), (4.0, 26)] {
        p.rect_filled(
            r.expand(grow * z).translate(vec2(0.0, grow * z * 0.5)),
            corner + grow * z,
            Color32::from_black_alpha(alpha),
        );
    }
    let body = if d.dark_apps {
        Color32::from_rgb(32, 32, 36)
    } else {
        Color32::from_rgb(249, 249, 251)
    };
    if d.transparency {
        // The window's own material lets a little of the desktop through.
        let pc = p.with_clip_rect(r.intersect(p.clip_rect()));
        wallpaper(&pc, screen, r, false);
        p.rect_filled(r, corner, body.gamma_multiply(0.88));
    } else {
        p.rect_filled(r, corner, body);
    }
    let title = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 32.0 * z));
    let top = CornerRadius {
        nw: corner as u8,
        ne: corner as u8,
        sw: 0,
        se: 0,
    };
    match d.win_title {
        Title::Windows => {}
        // A deeper tint of the desktop behind it.
        Title::DeepMica => {
            wallpaper(
                &p.with_clip_rect(title.intersect(p.clip_rect())),
                screen,
                title,
                false,
            );
            p.rect_filled(title, top, body.gamma_multiply(0.62));
        }
        // Frosted glass: the desktop shows through more.
        Title::Acrylic => {
            wallpaper(
                &p.with_clip_rect(title.intersect(p.clip_rect())),
                screen,
                title,
                false,
            );
            p.rect_filled(title, top, body.gamma_multiply(0.30));
        }
    }
    match d.win_edge {
        Edge::Hidden => {}
        Edge::Windows => {
            p.rect_stroke(
                r,
                corner,
                Stroke::new(1.0, Color32::from_gray(128).gamma_multiply(0.45)),
                StrokeKind::Inside,
            );
        }
        Edge::Colour(c) => {
            p.rect_stroke(
                r,
                corner,
                Stroke::new((1.6 * z).max(1.2), c),
                StrokeKind::Inside,
            );
        }
    }
    if d.accent_titles {
        p.rect_filled(
            title,
            CornerRadius {
                nw: corner as u8,
                ne: corner as u8,
                sw: 0,
                se: 0,
            },
            d.accent,
        );
    }
    let ink = if d.dark_apps || d.accent_titles {
        Color32::from_gray(238)
    } else {
        Color32::from_gray(32)
    };
    let text = if d.dark_apps {
        Color32::from_gray(225)
    } else {
        Color32::from_gray(40)
    };
    // Minimise, maximise, close.
    let st = Stroke::new((1.2 * z).max(1.0), ink);
    let by = title.center().y;
    let bx = |n: f32| title.right() - (22.0 + n * 34.0) * z;
    let h = 4.5 * z;
    p.line_segment([pos2(bx(0.0) - h, by - h), pos2(bx(0.0) + h, by + h)], st);
    p.line_segment([pos2(bx(0.0) - h, by + h), pos2(bx(0.0) + h, by - h)], st);
    p.rect_stroke(
        Rect::from_center_size(pos2(bx(1.0), by), vec2(h * 2.0, h * 2.0)),
        1.0,
        st,
        StrokeKind::Middle,
    );
    p.line_segment([pos2(bx(2.0) - h, by), pos2(bx(2.0) + h, by)], st);
    // A side list and the page beside it.
    let side = Rect::from_min_max(
        pos2(r.left(), title.bottom()),
        pos2(r.left() + r.width() * 0.26, r.bottom()),
    );
    p.rect_filled(
        side,
        CornerRadius {
            nw: 0,
            ne: 0,
            sw: corner as u8,
            se: 0,
        },
        text.gamma_multiply(0.05),
    );
    for i in 0..5 {
        let y = side.top() + (18.0 + 26.0 * i as f32) * z;
        if y > side.bottom() - 10.0 * z {
            break;
        }
        if i == 1 {
            p.rect_filled(
                Rect::from_min_max(
                    pos2(side.left() + 8.0 * z, y - 10.0 * z),
                    pos2(side.right() - 8.0 * z, y + 10.0 * z),
                ),
                4.0 * z,
                text.gamma_multiply(0.09),
            );
            p.rect_filled(
                Rect::from_center_size(
                    pos2(side.left() + 9.5 * z, y),
                    vec2((3.0 * z).max(1.5), 12.0 * z),
                ),
                1.5,
                d.accent,
            );
        }
        p.rect_filled(
            Rect::from_min_size(
                pos2(side.left() + 18.0 * z, y - 2.0 * z),
                vec2(
                    side.width() * (0.42 + 0.09 * ((i * 3) % 4) as f32),
                    (4.0 * z).max(2.0),
                ),
            ),
            2.0,
            text.gamma_multiply(if i == 1 { 0.9 } else { 0.5 }),
        );
    }
    let page = Rect::from_min_max(pos2(side.right(), title.bottom()), r.max).shrink(18.0 * z);
    p.rect_filled(
        Rect::from_min_size(page.min, vec2(page.width() * 0.44, (9.0 * z).max(3.0))),
        3.0,
        text.gamma_multiply(0.9),
    );
    for (i, w) in [0.92f32, 0.78, 0.86, 0.55].iter().enumerate() {
        let y = page.top() + (30.0 + 18.0 * i as f32) * z;
        if y > page.bottom() {
            break;
        }
        p.rect_filled(
            Rect::from_min_size(
                pos2(page.left(), y),
                vec2(page.width() * w, (4.0 * z).max(2.0)),
            ),
            2.0,
            text.gamma_multiply(0.38),
        );
    }
}

/// The whole model desktop inside `r`: the screen with round corners and a
/// soft shadow, as a picture standing on the page.
pub fn desktop(p: &Painter, r: Rect, d: &Desk) {
    for (grow, alpha) in [(12.0, 10u8), (6.0, 16), (2.0, 26)] {
        p.rect_filled(
            r.expand(grow).translate(vec2(0.0, grow * 0.5)),
            14.0 + grow,
            Color32::from_black_alpha(alpha),
        );
    }
    scene(p, r, d);
    // The screen's own round corners, cut by a frame in the page's colour
    // being impossible here, a thin bright rim stands for its glass edge.
    p.rect_stroke(
        r,
        12.0,
        Stroke::new(1.0, Color32::from_white_alpha(34)),
        StrokeKind::Inside,
    );
}

/// The model desktop filling `r` edge to edge (no frame): for small
/// pictures and for [`desktop`].
pub fn scene(p: &Painter, r: Rect, d: &Desk) {
    let pc = p.with_clip_rect(r.intersect(p.clip_rect()));
    let z = d.zoom;
    wallpaper(&pc, r, r, true);
    if d.desktop_icons {
        let apps = app_icons(p.ctx());
        for (i, tex) in apps.iter().take(3).enumerate() {
            let c = pos2(r.left() + 46.0 * z, r.top() + (46.0 + 88.0 * i as f32) * z);
            if c.y + 50.0 * z < r.bottom() - BAR * z {
                shortcut(&pc, c, *tex, d);
            }
        }
    }
    let room = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - BAR * z));
    match d.open {
        Open::Nothing => {}
        Open::Window | Open::Files(_) | Open::Settings(_) => {
            let size = vec2(
                (room.width() * 0.50).min(620.0 * z),
                (room.height() * 0.72).min(380.0 * z),
            );
            if size.y > 60.0 * z {
                let mut win = Rect::from_center_size(
                    room.center() + vec2(room.width() * 0.06, -room.height() * 0.02),
                    size,
                );
                if d.snap > 0 {
                    // Held against the screen's edge, where it sticks.
                    win = win.translate(vec2(room.right() - win.right(), 0.0));
                }
                window(&pc, r, win, d);
                match d.open {
                    Open::Files(wash) => files_bars(&pc, r, win, d, wash),
                    Open::Settings(wash) => settings_page(&pc, r, win, d, wash),
                    _ => {}
                }
                if d.snap > 0 {
                    let st = Stroke::new((2.0 * z).max(1.2), d.accent);
                    pc.line_segment(
                        [
                            pos2(room.right() - 1.0, room.top()),
                            pos2(room.right() - 1.0, room.bottom()),
                        ],
                        st,
                    );
                    if d.snap > 1 {
                        // Another window it lines up with.
                        let other = Rect::from_min_max(
                            pos2(room.left() + 70.0 * z, win.top()),
                            pos2(win.left() - 2.0, win.top() + win.height() * 0.62),
                        );
                        if other.width() > 60.0 * z {
                            let plain = Desk {
                                snap: 0,
                                ..d.clone()
                            };
                            window(&pc, r, other, &plain);
                            pc.line_segment([other.right_top(), other.right_bottom()], st);
                        }
                    }
                }
            }
        }
        Open::Start(sheet) => {
            let size = vec2(
                (room.width() * 0.46).min(560.0 * z),
                (room.height() * 0.84).min(600.0 * z),
            );
            let at = Rect::from_min_size(
                pos2(
                    room.center().x - size.x / 2.0,
                    room.bottom() - size.y - 10.0 * z,
                ),
                size,
            );
            menu_sheet(&pc, r, at, d, sheet);
            start_content(&pc, at, d);
        }
        Open::Panel(sheet) => {
            let size = vec2(
                (room.width() * 0.34).min(360.0 * z),
                (room.height() * 0.76).min(380.0 * z),
            );
            let at = Rect::from_min_size(
                pos2(
                    room.right() - size.x - 12.0 * z,
                    room.bottom() - size.y - 10.0 * z,
                ),
                size,
            );
            menu_sheet(&pc, r, at, d, sheet);
            panel_content(&pc, at, d);
        }
    }
    taskbar(&pc, r, d);
}

/// What a menu of Windows (Start, quick settings) is laid on.
fn menu_sheet(p: &Painter, screen: Rect, at: Rect, d: &Desk, sheet: Sheet) {
    let z = d.zoom;
    let corner = 8.0 * z;
    for (grow, alpha) in [(14.0, 10u8), (7.0, 16), (3.0, 24)] {
        p.rect_filled(
            at.expand(grow * z).translate(vec2(0.0, grow * z * 0.5)),
            corner + grow * z,
            Color32::from_black_alpha(alpha),
        );
    }
    let pc = p.with_clip_rect(at.intersect(p.clip_rect()));
    match sheet {
        // Windows' own: its acrylic, mostly its own colour.
        Sheet::Windows => {
            wallpaper(&pc, screen, at, false);
            let solid = if d.dark {
                Color32::from_rgb(36, 36, 40)
            } else {
                Color32::from_rgb(243, 243, 245)
            };
            p.rect_filled(
                at,
                corner,
                solid.gamma_multiply(if d.transparency { 0.86 } else { 1.0 }),
            );
        }
        Sheet::Clear => {
            p.rect_filled(at, corner, Color32::from_black_alpha(51));
        }
        Sheet::Glass => glass_pane(&pc, screen, at, corner, d),
        Sheet::Midnight => {
            p.rect_filled(at, corner, Color32::BLACK);
        }
    }
    let rim = if sheet == Sheet::Glass && d.glass.edge {
        61
    } else if sheet == Sheet::Glass {
        0
    } else {
        28
    };
    if rim > 0 {
        p.rect_stroke(
            at,
            corner,
            Stroke::new(1.0, Color32::from_white_alpha(rim)),
            StrokeKind::Inside,
        );
    }
}

/// VANTA's glass over `at`: the wallpaper softened, the tint as strong as
/// chosen, and darkened as chosen.
fn glass_pane(p: &Painter, screen: Rect, at: Rect, corner: f32, d: &Desk) {
    wallpaper(p, screen, at, false);
    let tint = rgb(d.glass.tint);
    p.rect_filled(
        at,
        corner,
        tint.gamma_multiply(0.16 + 0.70 * d.glass.tint_share()),
    );
    let dim = d.glass.light_share() - 0.2;
    if dim > 0.0 {
        p.rect_filled(at, corner, Color32::from_black_alpha((dim * 150.0) as u8));
    }
}

/// The words and marks on a menu, by what it is laid on.
fn menu_ink(d: &Desk, sheet_is_windows: bool) -> Color32 {
    if sheet_is_windows && !d.dark {
        Color32::from_gray(30)
    } else {
        Color32::from_gray(240)
    }
}

/// The Start menu's own things: a search field, a grid of apps, the user.
fn start_content(p: &Painter, at: Rect, d: &Desk) {
    let z = d.zoom;
    let ink = menu_ink(d, matches!(d.open, Open::Start(Sheet::Windows)));
    let inner = at.shrink(22.0 * z);
    let field = Rect::from_min_size(inner.min, vec2(inner.width(), 30.0 * z));
    p.rect_filled(field, field.height() / 2.0, ink.gamma_multiply(0.08));
    magnifier(
        p,
        pos2(field.left() + 18.0 * z, field.center().y),
        7.0 * z,
        ink,
        z,
    );
    let apps = app_icons(p.ctx());
    let (cols, rows) = (6usize, 3usize);
    let cell = inner.width() / cols as f32;
    let top = field.bottom() + 26.0 * z;
    for row in 0..rows {
        for col in 0..cols {
            let c = pos2(
                inner.left() + (col as f32 + 0.5) * cell,
                top + (row as f32 + 0.5) * cell * 0.92,
            );
            if c.y + 26.0 * z > at.bottom() - 46.0 * z {
                continue;
            }
            let side = 30.0 * z;
            p.image(
                apps[(row * 5 + col) % apps.len()],
                Rect::from_center_size(c, vec2(side, side)),
                UV,
                Color32::WHITE,
            );
            p.rect_filled(
                Rect::from_center_size(
                    c + vec2(0.0, side * 0.86),
                    vec2(side * 1.1, (3.5 * z).max(2.0)),
                ),
                2.0,
                ink.gamma_multiply(0.55),
            );
        }
    }
    // The foot: who is signed in, and the power button.
    let foot = at.bottom() - 26.0 * z;
    p.circle_filled(
        pos2(inner.left() + 12.0 * z, foot),
        11.0 * z,
        ink.gamma_multiply(0.30),
    );
    p.rect_filled(
        Rect::from_min_size(
            pos2(inner.left() + 32.0 * z, foot - 2.0 * z),
            vec2(70.0 * z, (4.0 * z).max(2.0)),
        ),
        2.0,
        ink.gamma_multiply(0.7),
    );
    p.circle_stroke(
        pos2(inner.right() - 10.0 * z, foot),
        7.0 * z,
        Stroke::new((1.5 * z).max(1.0), ink),
    );
}

/// Quick settings' own things: six switches and two sliders.
fn panel_content(p: &Painter, at: Rect, d: &Desk) {
    let z = d.zoom;
    let ink = menu_ink(d, matches!(d.open, Open::Panel(Sheet::Windows)));
    let inner = at.shrink(18.0 * z);
    let cell = vec2((inner.width() - 20.0 * z) / 3.0, 44.0 * z);
    for i in 0..6 {
        let at = Rect::from_min_size(
            pos2(
                inner.left() + (i % 3) as f32 * (cell.x + 10.0 * z),
                inner.top() + (i / 3) as f32 * (cell.y + 26.0 * z),
            ),
            cell,
        );
        let on = matches!(i, 0 | 1 | 4);
        p.rect_filled(
            at,
            5.0 * z,
            if on {
                d.accent
            } else {
                ink.gamma_multiply(0.09)
            },
        );
        p.rect_filled(
            Rect::from_center_size(
                pos2(at.center().x, at.bottom() + 11.0 * z),
                vec2(cell.x * 0.6, (3.5 * z).max(2.0)),
            ),
            2.0,
            ink.gamma_multiply(0.6),
        );
    }
    for k in 0..2 {
        let y = inner.top() + 2.0 * (cell.y + 26.0 * z) + (18.0 + 34.0 * k as f32) * z;
        if y > at.bottom() - 14.0 * z {
            break;
        }
        let line = Rect::from_min_max(
            pos2(inner.left() + 30.0 * z, y - 2.0 * z),
            pos2(inner.right(), y + 2.0 * z),
        );
        p.rect_filled(line, 2.0, ink.gamma_multiply(0.22));
        let fill = Rect::from_min_max(
            line.min,
            pos2(
                line.left() + line.width() * (0.7 - 0.25 * k as f32),
                line.bottom(),
            ),
        );
        p.rect_filled(fill, 2.0, d.accent);
        p.circle_filled(fill.right_center(), 7.0 * z, d.accent);
        p.circle_stroke(
            pos2(inner.left() + 10.0 * z, y),
            6.0 * z,
            Stroke::new((1.5 * z).max(1.0), ink),
        );
    }
}

/// File Explorer's three bars (tabs, address, buttons) over a window
/// already drawn at `win`.
fn files_bars(p: &Painter, screen: Rect, win: Rect, d: &Desk, wash: Wash) {
    let z = d.zoom;
    let text = if d.dark_apps {
        Color32::from_gray(225)
    } else {
        Color32::from_gray(40)
    };
    let top = win.top() + 32.0 * z;
    let bars = Rect::from_min_max(pos2(win.left(), top), pos2(win.right(), top + 62.0 * z));
    let pc = p.with_clip_rect(bars.intersect(p.clip_rect()));
    match wash {
        // Windows' own: each bar a plate of its own.
        Wash::Windows => {
            pc.rect_filled(bars, 0.0, text.gamma_multiply(0.07));
            pc.line_segment(
                [
                    pos2(bars.left(), bars.center().y),
                    pos2(bars.right(), bars.center().y),
                ],
                Stroke::new(1.0, text.gamma_multiply(0.10)),
            );
        }
        Wash::Seamless | Wash::Midnight => {
            wallpaper(&pc, screen, bars, false);
            let body = if d.dark_apps {
                Color32::from_rgb(32, 32, 36)
            } else {
                Color32::from_rgb(249, 249, 251)
            };
            pc.rect_filled(bars, 0.0, body.gamma_multiply(0.78));
        }
        Wash::Glass => {
            wallpaper(&pc, screen, bars, false);
            let body = if d.dark_apps {
                Color32::from_rgb(32, 32, 36)
            } else {
                Color32::from_rgb(249, 249, 251)
            };
            pc.rect_filled(bars, 0.0, body.gamma_multiply(0.62));
            pc.rect_filled(
                bars,
                0.0,
                rgb(d.glass.tint).gamma_multiply(0.45 * d.glass.tint_share()),
            );
        }
        Wash::Accent => {
            pc.rect_filled(bars, 0.0, d.accent.gamma_multiply(0.22));
        }
    }
    // The address field and a row of buttons.
    let field = Rect::from_min_max(
        pos2(bars.left() + 70.0 * z, bars.top() + 6.0 * z),
        pos2(bars.right() - 90.0 * z, bars.top() + 26.0 * z),
    );
    pc.rect_filled(field, 4.0 * z, text.gamma_multiply(0.08));
    for i in 0..3 {
        pc.circle_filled(
            pos2(bars.left() + (16.0 + 18.0 * i as f32) * z, field.center().y),
            4.0 * z,
            text.gamma_multiply(0.5),
        );
    }
    for i in 0..6 {
        pc.rect_filled(
            Rect::from_center_size(
                pos2(
                    bars.left() + (22.0 + 30.0 * i as f32) * z,
                    bars.bottom() - 15.0 * z,
                ),
                vec2(14.0 * z, 14.0 * z),
            ),
            3.0 * z,
            text.gamma_multiply(0.45),
        );
    }
}

/// What the Settings app's pages are laid on, over a window already drawn.
fn settings_page(p: &Painter, screen: Rect, win: Rect, d: &Desk, wash: Wash) {
    let z = d.zoom;
    let page = Rect::from_min_max(pos2(win.left(), win.top() + 32.0 * z), win.max);
    let bottom = CornerRadius {
        nw: 0,
        ne: 0,
        sw: (d.win_corner * z) as u8,
        se: (d.win_corner * z) as u8,
    };
    match wash {
        Wash::Windows | Wash::Seamless => {}
        Wash::Glass => {
            let pc = p.with_clip_rect(page.intersect(p.clip_rect()));
            glass_pane(&pc, screen, page, 0.0, d);
        }
        Wash::Midnight => {
            p.rect_filled(page, bottom, Color32::from_black_alpha(215));
        }
        Wash::Accent => {
            p.rect_filled(page, bottom, d.accent.gamma_multiply(0.22));
        }
    }
}

/// Which end of the taskbar a close view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Where the apps are (the middle, or the near end when they start
    /// there).
    Apps,
    /// The far end: the tray and the clock.
    Clock,
    /// The near end: the weather.
    Weather,
}

/// A close view of the taskbar in `r`: the bar and the strip of desktop
/// above it, at `d.zoom`. The taskbar is that of a whole screen; `part`
/// says which of it is in view.
pub fn bar_strip(p: &Painter, r: Rect, d: &Desk, part: Part) {
    let pc = p.with_clip_rect(r.intersect(p.clip_rect()));
    // A screen at least as wide as a real one at this zoom, and three
    // times as tall as the strip, so the wallpaper under the bar is its
    // lower part.
    let w = r.width().max(1180.0 * d.zoom);
    let h = r.height().max(1.0) * 3.0;
    let left = match part {
        Part::Apps if d.centre => r.center().x - w / 2.0,
        Part::Apps | Part::Weather => r.left(),
        Part::Clock => r.right() - w,
    };
    let screen = Rect::from_min_size(pos2(left, r.bottom() - h), vec2(w, h));
    wallpaper(&pc, screen, r, true);
    taskbar(&pc, screen, d);
}

/// A close view of a window's upper corner in `r`, for what changes there
/// (its corners, the line round it, its title bar).
pub fn window_corner(p: &Painter, r: Rect, d: &Desk) {
    let pc = p.with_clip_rect(r.intersect(p.clip_rect()));
    let screen = r.expand2(vec2(r.width() * 0.8, r.height() * 0.8));
    wallpaper(&pc, screen, r, true);
    let win = Rect::from_min_max(
        pos2(r.left() - r.width() * 0.9, r.top() + r.height() * 0.20),
        pos2(r.right() - r.width() * 0.10, r.bottom() + r.height() * 1.2),
    );
    window(&pc, screen, win, d);
}

/// How an option's picture is framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// A close view of one end of the taskbar.
    Bar(Part),
    /// A window's upper corner.
    Corner,
    /// The icons on the desktop, close.
    Icons,
    /// The whole screen.
    Screen,
}

/// How large an option's picture is on the page, in points.
pub fn picture_size(name: &str) -> egui::Vec2 {
    match name.rsplit_once('-').map_or("", |(kind, _)| kind) {
        "startmenu" | "panel" | "files" | "settings" | "transparency" | "snap" | "apps" => {
            vec2(232.0, 132.0)
        }
        "win-corners" | "win-border" | "win-title" | "arrows" => vec2(200.0, 92.0),
        _ => vec2(300.0, 72.0),
    }
}

/// Rounds off a picture drawn square in `r`: its corners are covered in
/// `around`, the colour it stands on, and a thin line is drawn round it.
pub fn round_off(p: &Painter, r: Rect, radius: f32, around: Color32, line: Stroke) {
    // The tip of a square corner is 0.42 of the radius outside the round
    // one, so a line this wide outside it covers the tip.
    p.rect_stroke(
        r,
        radius,
        Stroke::new(radius * 0.5 + 0.5, around),
        StrokeKind::Outside,
    );
    p.rect_stroke(r, radius, line, StrokeKind::Inside);
}

/// A close view of the desktop's icons in `r`.
pub fn icons_close(p: &Painter, r: Rect, d: &Desk) {
    let pc = p.with_clip_rect(r.intersect(p.clip_rect()));
    let screen = r.expand2(vec2(r.width() * 0.6, r.height() * 0.6));
    wallpaper(&pc, screen, r, true);
    let apps = app_icons(p.ctx());
    let step = r.width() / 3.0;
    for (i, tex) in apps.iter().take(3).enumerate() {
        let c = pos2(
            r.left() + step * (i as f32 + 0.5),
            r.center().y - 8.0 * d.zoom,
        );
        shortcut(&pc, c, *tex, d);
    }
}

/// Puts one option on the model (`kind` "startmenu", `value` "glass"…) and
/// says how its picture is framed; `None` for a kind or a theme that is
/// nobody's.
pub fn put(d: &mut Desk, kind: &str, value: &str) -> Option<View> {
    Some(match kind {
        "theme" => {
            d.bar = crate::taskbar_look::theme(value)?;
            View::Bar(Part::Apps)
        }
        "align" => {
            d.centre = value == "1";
            View::Bar(Part::Apps)
        }
        "combine" => {
            d.combine = value.parse().unwrap_or(0);
            View::Bar(Part::Apps)
        }
        "search" => {
            d.search = value.parse().unwrap_or(0);
            View::Bar(Part::Apps)
        }
        "taskview" => {
            d.task_view = value == "1";
            View::Bar(Part::Apps)
        }
        "start" => {
            d.hide_start = value == "hidden";
            View::Bar(Part::Apps)
        }
        "system" => {
            d.dark = value == "0";
            // Windows' own bar, which is what turns light or dark.
            d.bar = TaskbarLook::default();
            View::Bar(Part::Apps)
        }
        "icons" => {
            d.icons = match value {
                "small" => Icons::Small,
                "large" => Icons::Large,
                _ => Icons::Windows,
            };
            View::Bar(Part::Apps)
        }
        "spacing" => {
            d.gap = match value {
                "tight" => -3.0,
                "wide" => 6.0,
                _ => 0.0,
            };
            View::Bar(Part::Apps)
        }
        "dock" => {
            d.grow = value == "1";
            View::Bar(Part::Apps)
        }
        "seconds" => {
            d.seconds = value == "1";
            View::Bar(Part::Clock)
        }
        "clock" => {
            d.clock = match value {
                "bold" => ClockText {
                    time_size: 13.0,
                    date_size: 11.0,
                    bold: true,
                    ..d.clock
                },
                "big" => ClockText {
                    time_size: 17.0,
                    date_size: 10.0,
                    bold: true,
                    ..d.clock
                },
                "time" => ClockText {
                    time_size: 15.0,
                    bold: true,
                    date: false,
                    ..d.clock
                },
                "light" => ClockText {
                    time_size: 14.0,
                    soft_date: true,
                    ..d.clock
                },
                _ => d.clock,
            };
            View::Bar(Part::Clock)
        }
        "weather" => {
            d.weather = value != "hidden";
            d.weather_soft = value == "soft";
            d.weather_text = value != "icon";
            d.weather_icon = value != "text";
            d.centre = true;
            View::Bar(Part::Weather)
        }
        "arrows" => {
            d.arrows = value == "1";
            d.desktop_icons = true;
            View::Icons
        }
        "apps" => {
            d.dark_apps = value == "1";
            d.open = Open::Window;
            View::Screen
        }
        // Windows 10's taskbar, which VANTA lays on something else itself.
        "style" => {
            d.centre = false;
            d.bar = match value {
                "clear" => TaskbarLook {
                    back: Back::Clear,
                    line: false,
                    ..TaskbarLook::default()
                },
                "blur" => TaskbarLook {
                    back: Back::Glass,
                    back_colour: [20, 20, 24],
                    back_strength: 20,
                    ..TaskbarLook::default()
                },
                "acrylic" => TaskbarLook {
                    back: Back::Glass,
                    back_colour: [36, 30, 64],
                    back_strength: 55,
                    ..TaskbarLook::default()
                },
                _ => TaskbarLook::default(),
            };
            View::Bar(Part::Apps)
        }
        "transparency" => {
            d.transparency = value == "1";
            d.bar = TaskbarLook::default();
            d.open = Open::Window;
            View::Screen
        }
        "startmenu" => {
            d.open = Open::Start(match value {
                "clear" => Sheet::Clear,
                "glass" => Sheet::Glass,
                "midnight" => Sheet::Midnight,
                _ => Sheet::Windows,
            });
            View::Screen
        }
        "panel" => {
            d.open = Open::Panel(match value {
                "glass" => Sheet::Glass,
                "midnight" => Sheet::Midnight,
                _ => Sheet::Windows,
            });
            View::Screen
        }
        "files" => {
            d.open = Open::Files(match value {
                "seamless" => Wash::Seamless,
                "glass" => Wash::Glass,
                "accent" => Wash::Accent,
                _ => Wash::Windows,
            });
            View::Screen
        }
        "settings" => {
            d.open = Open::Settings(match value {
                "glass" => Wash::Glass,
                "midnight" => Wash::Midnight,
                "accent" => Wash::Accent,
                _ => Wash::Windows,
            });
            View::Screen
        }
        "snap" => {
            d.open = Open::Window;
            d.snap = match value {
                "edges" => 1,
                "windows" => 2,
                _ => 0,
            };
            View::Screen
        }
        "win-corners" => {
            d.win_corner = match value {
                "small" => 4.0,
                "square" => 0.0,
                _ => 8.0,
            };
            View::Corner
        }
        "win-border" => {
            d.win_edge = match value {
                "hidden" => Edge::Hidden,
                "accent" => Edge::Colour(d.accent),
                // "My colour": whatever the caller put in the base.
                "colour" => match d.win_edge {
                    Edge::Colour(c) => Edge::Colour(c),
                    _ => Edge::Colour(Color32::from_rgb(255, 122, 168)),
                },
                _ => Edge::Windows,
            };
            View::Corner
        }
        "win-title" => {
            d.win_title = match value {
                "micaalt" => Title::DeepMica,
                "acrylic" => Title::Acrylic,
                _ => Title::Windows,
            };
            View::Corner
        }
        _ => return None,
    })
}

/// The picture of one option, by the option's name ("theme-pills",
/// "search-2", "win-corners-square"…): the model as `base` has it, with
/// that one option as named. `false` when the name is nobody's.
pub fn named(p: &Painter, r: Rect, name: &str, base: &Desk) -> bool {
    let Some((kind, value)) = name.rsplit_once('-').filter(|(kind, _)| !kind.is_empty()) else {
        return false;
    };
    let mut d = base.clone();
    // Close enough to read at a card's size.
    let bar_zoom = (r.height() / (BAR * 2.2)).clamp(0.30, 1.2);
    let screen_zoom = (r.width() / 960.0).clamp(0.12, 1.0);
    let Some(view) = put(&mut d, kind, value) else {
        return false;
    };
    match view {
        View::Bar(part) => {
            d.zoom = bar_zoom;
            // Names beside the icons need more of the bar in view.
            if d.combine == 2 && part == Part::Apps {
                d.zoom = (bar_zoom * 0.62).max(0.25);
            }
            bar_strip(p, r, &d, part);
        }
        View::Corner => {
            d.zoom = (r.height() / 110.0).clamp(0.4, 1.4);
            window_corner(p, r, &d);
        }
        View::Icons => {
            d.zoom = (r.height() / 120.0).clamp(0.3, 1.2);
            icons_close(p, r, &d);
        }
        View::Screen => {
            d.zoom = screen_zoom;
            d.desktop_icons = false;
            scene(p, r, &d);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every option the pages show has its picture, drawn without a panic
    /// at a card's size and at a tiny one.
    #[test]
    fn every_options_picture_is_drawn() {
        let names = [
            "align-0",
            "align-1",
            "combine-0",
            "combine-1",
            "combine-2",
            "search-0",
            "search-1",
            "search-2",
            "search-3",
            "seconds-0",
            "seconds-1",
            "start-hidden",
            "start-shown",
            "system-0",
            "system-1",
            "taskview-0",
            "taskview-1",
            "clock-",
            "clock-bold",
            "clock-big",
            "clock-time",
            "clock-light",
            "weather-",
            "weather-soft",
            "weather-icon",
            "weather-text",
            "weather-hidden",
            "dock-0",
            "dock-1",
            "icons-",
            "icons-small",
            "icons-large",
            "spacing-",
            "spacing-tight",
            "spacing-wide",
            "startmenu-",
            "startmenu-clear",
            "startmenu-glass",
            "startmenu-midnight",
            "panel-",
            "panel-glass",
            "panel-midnight",
            "files-",
            "files-seamless",
            "files-accent",
            "settings-",
            "settings-midnight",
            "settings-accent",
            "transparency-0",
            "transparency-1",
            "snap-off",
            "snap-edges",
            "snap-windows",
            "win-corners-windows",
            "win-corners-small",
            "win-corners-square",
            "win-border-windows",
            "win-border-hidden",
            "win-border-accent",
            "win-border-colour",
            "win-title-windows",
            "win-title-micaalt",
            "win-title-acrylic",
            "arrows-0",
            "arrows-1",
            "apps-0",
            "apps-1",
            "style-normal",
            "style-clear",
            "style-blur",
            "style-acrylic",
            "files-glass",
            "settings-glass",
        ];
        let themes: Vec<String> = crate::taskbar_look::THEMES
            .iter()
            .map(|(id, _)| format!("theme-{id}"))
            .collect();
        let ctx = egui::Context::default();
        let mut drawn = 0;
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| {
            let p = &ctx.layer_painter(egui::LayerId::background());
            for size in [vec2(190.0, 84.0), vec2(12.0, 6.0), vec2(760.0, 300.0)] {
                let r = Rect::from_min_size(pos2(10.0, 10.0), size);
                for name in names
                    .iter()
                    .copied()
                    .chain(themes.iter().map(String::as_str))
                {
                    assert!(named(p, r, name, &Desk::default()), "{name}");
                    drawn += 1;
                }
                desktop(p, r, &Desk::default());
            }
            // A name that is nobody's is said so, not drawn as something.
            let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 50.0));
            for odd in ["", "-", "nothing", "theme-nope", "bogus-1", "-x"] {
                assert!(!named(p, r, odd, &Desk::default()), "{odd}");
            }
        });
        out.textures_delta.clear();
        assert_eq!(drawn, 3 * (names.len() + themes.len()));
    }

    #[test]
    fn the_wallpaper_is_smooth_and_never_out_of_range() {
        // Neighbouring places differ by little: no step a coarse grid shows.
        let mut worst = 0i32;
        for j in 0..=40 {
            for i in 0..40 {
                let (a, b) = (
                    sky(i as f32 / 40.0, j as f32 / 40.0),
                    sky((i + 1) as f32 / 40.0, j as f32 / 40.0),
                );
                for (x, y) in [(a.r(), b.r()), (a.g(), b.g()), (a.b(), b.b())] {
                    worst = worst.max((i32::from(x) - i32::from(y)).abs());
                }
            }
        }
        assert!(worst <= 14, "a step of {worst}");
        // Outside the screen it still answers.
        let _ = sky(-3.0, 9.0);
    }
}
