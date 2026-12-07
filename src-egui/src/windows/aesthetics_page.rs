//! The Aesthetics page: how the taskbar, the menus, the windows and the
//! desktop look. Its sections are listed down the side; each opens with a
//! drawn model of the desktop that follows every choice (and the option
//! under the pointer), and stays in view while the section scrolls. Every
//! option carries a small drawing of itself. Nothing shown is a picture of
//! anybody's PC.
//!
//! Windows' own settings are chosen first and put in place together by
//! "Apply"; what VANTA's engine draws inside Windows is on as soon as it
//! is picked.

use crate::aesthetics::{self, For, Looks};
use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use crate::windows::preview_draw::{self, Desk};
use crate::windows::{aesthetics_shell as shell, ui_kit};
use egui::{pos2, vec2, Color32, CornerRadius, Rect, Stroke};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tzt_core::settings;

/// The page's sections, by number (what a search result opens).
pub mod sec {
    pub const TASKBAR: usize = 0;
    pub const MENUS: usize = 1;
    pub const WINDOWS: usize = 2;
    pub const FILES: usize = 3;
    pub const CLOCK: usize = 4;
    pub const WEATHER: usize = 5;
    pub const DESKTOP: usize = 6;
    pub const KITS: usize = 7;
    pub const EXTRAS: usize = 8;
    pub const WIDGETS: usize = 9;
}

/// Each section: its number, its name, and whether it is only for
/// Windows 11 (hidden entirely on Windows 10).
const SECTIONS: &[(usize, &str, bool)] = &[
    (sec::TASKBAR, "Taskbar", false),
    (sec::MENUS, "Start and panels", true),
    (sec::WINDOWS, "Windows and colours", false),
    (sec::FILES, "Explorer and Settings", true),
    (sec::CLOCK, "Clock", true),
    (sec::WEATHER, "Weather", true),
    (sec::DESKTOP, "Desktop", false),
    (sec::KITS, "Kits", true),
    (sec::WIDGETS, "Widgets", false),
    (sec::EXTRAS, "Handy extras", false),
];

/// The list of sections: its width, the room between it and the section,
/// and an item's height and step.
const NAV_W: f32 = 168.0;
const NAV_GAP: f32 = 24.0;
const NAV_ITEM: f32 = 34.0;
const NAV_STEP: f32 = 38.0;

/// How short the preview gets while it is held at the top of a section
/// that scrolled.
const PREVIEW_HELD: f32 = 128.0;

#[derive(Default)]
struct State {
    /// What Windows has, as last read.
    have: Option<Looks>,
    read_at: Option<Instant>,
    /// What is chosen, before "Apply".
    want: Option<Looks>,
    /// The taskbar look chosen (applied by the app itself).
    style: Option<String>,
    /// Applied changes that show after Explorer starts again.
    restart: bool,
    /// Which edge the taskbar is on (Windows 10), as last read.
    edge: Option<u8>,
    /// The section shown, one of [`sec`].
    category: usize,
    /// Which of a section's two things the preview shows (the Start menu
    /// or quick settings; File Explorer or Settings).
    focus: u8,
    /// The page goes back to its top on the next frame (another section
    /// was picked).
    to_top: bool,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

const ACCENT: Color32 = Color32::from_rgb(124, 108, 255);

fn desk_id() -> egui::Id {
    egui::Id::unique("aesthetics-desk")
}

/// The model desktop as the page has it now: what every option's picture
/// starts from, so a picture shows that option on the user's own choices.
fn base_desk(ctx: &egui::Context) -> Desk {
    ctx.data(|d| d.get_temp::<Desk>(desk_id()))
        .unwrap_or_default()
}

/// The options as a list of rows, the way System Settings shows choices:
/// each row with its mark and name, and a drawing of Windows with that
/// option on at its far end. Returns the option the pointer rests on, when
/// it isn't the chosen one (it can be tried live, see `live_preview`).
pub(super) fn picture_options<T: PartialEq + Clone>(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    key: &str,
    value: &mut T,
    options: &[(T, &str, &str)],
) -> Option<T> {
    let base = base_desk(ui.ctx());
    let mut over = None;
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let n = options.len();
        for (i, (v, name, picture)) in options.iter().enumerate() {
            let w = ui.available_width();
            // The picture at its own size, smaller only if it must be.
            let size = preview_draw::picture_size(picture);
            let k = ((w * 0.52).max(120.0) / size.x).min(1.0);
            let (pw, ph) = (size.x * k, size.y * k);
            let row_h = (ph + 20.0).max(52.0);
            let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = *value == *v;
            if resp.hovered() && !chosen {
                over = Some(v.clone());
            }
            if resp.clicked() {
                *value = v.clone();
            }
            // Rows out of view cost nothing.
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let hover = ui
                .ctx()
                .animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            let ring = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("chosen"), chosen, 0.18);
            let p = ui.painter().clone();
            if hover > 0.0 {
                p.rect_filled(
                    rect.shrink2(vec2(4.0, 2.0)),
                    8.0,
                    Color32::from_white_alpha((10.0 * hover) as u8),
                );
            }
            if i + 1 < n {
                p.line_segment(
                    [
                        pos2(rect.left() + 16.0, rect.bottom() - 0.5),
                        pos2(rect.right() - 16.0, rect.bottom() - 0.5),
                    ],
                    Stroke::new(1.0, dc.card_border),
                );
            }
            let rtl = ui_kit::rtl();
            let mark_x = if rtl {
                rect.right() - 26.0
            } else {
                rect.left() + 26.0
            };
            let c = pos2(mark_x, rect.center().y);
            p.circle_stroke(
                c,
                8.5,
                Stroke::new(1.5, dc.muted.gamma_multiply(1.0 - ring)),
            );
            if ring > 0.0 {
                p.circle_filled(c, 9.0, ACCENT.gamma_multiply(ring));
                p.circle_filled(c, 3.5 * ring, Color32::WHITE);
            }
            let (tx, align) = if rtl {
                (mark_x - 20.0, egui::Align2::RIGHT_CENTER)
            } else {
                (mark_x + 20.0, egui::Align2::LEFT_CENTER)
            };
            p.text(
                pos2(tx, rect.center().y),
                align,
                tr(name),
                crate::fonts::medium(14.0),
                dc.muted.lerp_to_gamma(dc.title, ring),
            );
            let px = if rtl {
                rect.left() + 16.0
            } else {
                rect.right() - 16.0 - pw
            };
            let r = Rect::from_min_size(pos2(px, rect.center().y - ph / 2.0), vec2(pw, ph));
            if preview_draw::named(&p, r, picture, &base) {
                // What the picture stands on: the card, lit a little under
                // the pointer.
                let around = dc.card.lerp_to_gamma(Color32::WHITE, 10.0 * hover / 255.0);
                preview_draw::round_off(
                    &p,
                    r,
                    7.0,
                    around,
                    Stroke::new(1.0 + ring, dc.card_border.lerp_to_gamma(ACCENT, ring)),
                );
            }
        }
    });
    over
}

/// The list of sections down the side, its first item at `at`; the chosen
/// one is marked by a highlight that slides to it. Returns the section
/// picked.
fn nav(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    shown: &[(usize, &str)],
    cat: usize,
    at: egui::Pos2,
) -> Option<usize> {
    let rtl = ui_kit::rtl();
    let slot = |i: usize| {
        Rect::from_min_size(
            pos2(at.x, at.y + i as f32 * NAV_STEP),
            vec2(NAV_W, NAV_ITEM),
        )
    };
    let chosen = shown.iter().position(|(id, _)| *id == cat).unwrap_or(0);
    let y = ui.ctx().animate_value_with_time(
        egui::Id::unique("aesthetics-nav"),
        chosen as f32 * NAV_STEP,
        0.2,
    );
    let p = ui.painter().clone();
    let pill = Rect::from_min_size(pos2(at.x, at.y + y), vec2(NAV_W, NAV_ITEM));
    p.rect_filled(pill, 8.0, dc.tab_active.gamma_multiply(0.20));
    let bar_x = if rtl {
        pill.right() - 1.5
    } else {
        pill.left() + 1.5
    };
    p.line_segment(
        [
            pos2(bar_x, pill.center().y - 8.0),
            pos2(bar_x, pill.center().y + 8.0),
        ],
        Stroke::new(3.0, dc.tab_active),
    );
    let mut picked = None;
    for (i, (id, name)) in shown.iter().enumerate() {
        let r = slot(i);
        let resp = ui
            .interact(
                r,
                ui.scope_id().with(("aesthetics-nav", *id)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let hover = ui
            .ctx()
            .animate_bool_with_time(resp.id, resp.hovered() && i != chosen, 0.15);
        if hover > 0.0 {
            p.rect_filled(r, 8.0, dc.inner.gamma_multiply(hover));
        }
        let (tx, align) = if rtl {
            (r.right() - 14.0, egui::Align2::RIGHT_CENTER)
        } else {
            (r.left() + 14.0, egui::Align2::LEFT_CENTER)
        };
        p.text(
            pos2(tx, r.center().y),
            align,
            tr(name),
            crate::fonts::medium(13.5),
            if i == chosen { dc.title } else { dc.text },
        );
        if resp.clicked() && i != chosen {
            picked = Some(*id);
        }
    }
    picked
}

/// The model desktop for a section's preview: Windows' own settings as
/// chosen, VANTA's add-ons as chosen (or as the option under the pointer
/// would make them), and open on it what the section is about.
fn model(
    want: &Looks,
    style: &str,
    mods: Option<&crate::shell_mods::Mods>,
    cat: usize,
    focus: u8,
) -> Desk {
    use crate::window_look::{Border, Corners, TitleBar};
    let win11 = For::Eleven.here();
    let [r, g, b] = crate::window_look::accent_colour();
    let mut d = Desk {
        centre: win11 && want.align == 1,
        combine: want.combine,
        search: want.search,
        task_view: want.task_view,
        seconds: want.seconds,
        dark: want.dark_system,
        dark_apps: want.dark_apps,
        transparency: want.transparency,
        accent_titles: want.accent_titles,
        desktop_icons: want.desktop_icons,
        arrows: want.arrows,
        accent: Color32::from_rgb(r, g, b),
        weather: win11,
        ..Desk::default()
    };
    if !win11 {
        preview_draw::put(&mut d, "style", style);
    }
    if let Some(m) = mods {
        d.bar = m.taskbar.clone();
        d.glass = m.glass;
        d.hide_start = m.hide_start;
        preview_draw::put(&mut d, "icons", &m.icon_size);
        preview_draw::put(&mut d, "spacing", &m.spacing);
        d.grow = m.dock_hover;
        preview_draw::put(&mut d, "clock", &m.clock_style);
        d.clock.time_colour = shell::hex_colour(&m.time_color);
        d.clock.date_colour = shell::hex_colour(&m.date_color);
        // The weather's own picture is framed with the apps in the
        // middle; here they stay where they are.
        let centre = d.centre;
        preview_draw::put(&mut d, "weather", &m.weather_style);
        d.centre = centre;
    }
    if win11 {
        let look = crate::window_look::current();
        d.win_corner = match look.corners {
            Corners::Windows => 8.0,
            Corners::Small => 4.0,
            Corners::Square => 0.0,
        };
        d.win_edge = match look.border {
            Border::Windows => preview_draw::Edge::Windows,
            Border::Hidden => preview_draw::Edge::Hidden,
            Border::Accent => preview_draw::Edge::Colour(d.accent),
            Border::Colour => {
                let [r, g, b] = look.border_colour;
                preview_draw::Edge::Colour(Color32::from_rgb(r, g, b))
            }
        };
        d.win_title = match look.title_bar {
            TitleBar::Windows => preview_draw::Title::Windows,
            TitleBar::DeepMica => preview_draw::Title::DeepMica,
            TitleBar::Acrylic => preview_draw::Title::Acrylic,
        };
    }
    // What is open, last: some of the above open a window for their own
    // pictures.
    d.open = preview_draw::Open::Window;
    d.snap = 0;
    match (cat, mods) {
        (sec::MENUS, Some(m)) if focus == 0 => {
            preview_draw::put(&mut d, "startmenu", &m.start_theme);
        }
        (sec::MENUS, Some(m)) => {
            preview_draw::put(&mut d, "panel", &m.panel_theme);
        }
        (sec::FILES, Some(m)) if focus == 0 => {
            preview_draw::put(&mut d, "files", &m.files_theme);
        }
        (sec::FILES, Some(m)) => {
            preview_draw::put(&mut d, "settings", &m.settings_theme);
        }
        (sec::DESKTOP, _) => d.open = preview_draw::Open::Nothing,
        _ => {}
    }
    d
}

/// How much of a screen (in the taskbar's own units) a section's preview
/// shows across: the sections about the taskbar look closer.
fn span(cat: usize) -> f32 {
    match cat {
        sec::TASKBAR | sec::CLOCK | sec::WEATHER | sec::KITS => 940.0,
        _ => 1240.0,
    }
}

/// Paints a section's preview: in its place at the section's top, and held
/// at the top of the view (shorter) once the section scrolled past it.
fn preview(ui: &mut egui::Ui, dc: &DialogColors, slot: Rect, lowest: f32, d: &Desk, span: f32) {
    let clip = ui.clip_rect();
    let top = slot.top().max(clip.top());
    let bottom = slot
        .bottom()
        .max(top + PREVIEW_HELD)
        .min(lowest.max(top + 1.0));
    let r = Rect::from_min_max(pos2(slot.left(), top), pos2(slot.right(), bottom));
    if !ui.is_rect_visible(r) {
        return;
    }
    let p = ui.painter().clone();
    if top > slot.top() {
        // Held: what scrolls under it is covered, and can't be clicked
        // through it.
        let cover = Rect::from_min_max(
            pos2(slot.left() - 2.0, clip.top()),
            pos2(slot.right() + 2.0, r.bottom() + 10.0),
        );
        ui.interact(
            cover,
            egui::Id::unique("aesthetics-preview-cover"),
            egui::Sense::click(),
        );
        p.rect_filled(cover, 0.0, dc.bg);
        // The page fades out under it.
        for i in 0..8u8 {
            let y = cover.bottom() + f32::from(i) * 1.5;
            p.rect_filled(
                Rect::from_min_max(pos2(cover.left(), y), pos2(cover.right(), y + 1.5)),
                0.0,
                dc.bg.gamma_multiply(1.0 - f32::from(i + 1) / 9.0),
            );
        }
    }
    let mut d = d.clone();
    d.zoom = r.width() / span.max(1.0);
    // VANTA's own clock, when it is the one on the taskbar: as it is set.
    let saved = crate::taskbar_clock::current();
    let own = saved
        .on
        .then(|| {
            super::clock_ui::clock_picture_at_right(ui.ctx(), "aesthetics-preview", &saved.clock)
        })
        .flatten();
    if let Some((t, _)) = &own {
        d.own_clock = t.size_vec2().x / ui.ctx().pixels_per_point();
    }
    // And VANTA's own weather, where Windows' is.
    let sky = crate::weather::current();
    let own_sky = (sky.style != crate::weather::Style::Hidden)
        .then(|| super::weather_ui::picture_in(ui.ctx(), "aesthetics-preview-weather", &sky))
        .flatten();
    if let Some((t, _)) = &own_sky {
        d.own_weather = t.size_vec2().x / ui.ctx().pixels_per_point();
    }
    preview_draw::scene(&p, r, &d);
    if let Some((t, _)) = &own_sky {
        p.with_clip_rect(r.intersect(p.clip_rect())).image(
            t.id(),
            preview_draw::own_weather_slot(r, &d),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    if let Some((t, _)) = &own {
        let slot = preview_draw::own_clock_slot(r, &d);
        p.with_clip_rect(r.intersect(p.clip_rect())).image(
            t.id(),
            slot,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    preview_draw::round_off(
        &p,
        r,
        12.0,
        dc.bg,
        Stroke::new(1.0, Color32::from_white_alpha(34)),
    );
}

/// A titled block on the page holding tiles.
fn block(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    block_of(ui, dc, title, sub, false, add);
}

/// A [`block`] of something VANTA's engine draws inside Windows: it shows
/// only while VANTA runs, and its title says so.
pub(super) fn live_block(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    add: impl FnOnce(&mut egui::Ui),
) {
    block_of(ui, dc, title, sub, true, add);
}

fn block_of(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    sub: &str,
    needs_vanta: bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    ui_kit::card_frame(dc).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(ui_kit::text_layout(), |ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 22.0),
                ui_kit::row_layout(),
                |ui| {
                    ui.label(
                        egui::RichText::new(tr(title))
                            .font(crate::fonts::medium(15.0))
                            .color(dc.title),
                    );
                    if needs_vanta {
                        ui.add_space(8.0);
                        ui_kit::needs_vanta_badge(ui, dc);
                    }
                },
            );
            if !sub.is_empty() {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(tr(sub)).size(12.5).color(dc.muted));
            }
        });
        ui.add_space(12.0);
        add(ui);
        ui.add_space(4.0);
    });
    ui.add_space(16.0);
}

/// Opens the page at one of its sections (see [`sec`]) the next time it
/// shows: a search result.
pub fn open_section(section: usize) {
    let mut st = state().lock_safe();
    st.category = section;
    st.to_top = true;
}

pub fn page(ui: &mut egui::Ui, dc: &DialogColors, draft: &mut settings::Settings) {
    let page_top = ui.cursor().top();
    ui_kit::page_header(
        ui,
        dc,
        "Aesthetics",
        "How the taskbar, the menus, the windows and the desktop look. The preview follows every choice.",
    );
    let win11 = For::Eleven.here();
    let mut st = state().lock_safe();
    if st
        .read_at
        .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        && st.want == st.have
    {
        let looks = aesthetics::read();
        st.read_at = Some(Instant::now());
        if st.want.is_none() || st.want == st.have {
            st.want = Some(looks.clone());
        }
        st.have = Some(looks);
        if st.edge.is_none() {
            st.edge = crate::tweaks::taskbar_edge();
        }
    }
    let have = st.have.clone().unwrap_or_default();
    let mut want = st.want.clone().unwrap_or_else(|| have.clone());
    let mut style = st
        .style
        .clone()
        .unwrap_or_else(|| draft.taskbar_style.clone());
    // A development build can open at a section: TZT_RIG_SECTION=0..8.
    if cfg!(debug_assertions) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Some(n) = std::env::var("TZT_RIG_SECTION")
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
            {
                st.category = n;
            }
        });
    }
    let shown: Vec<(usize, &str)> = SECTIONS
        .iter()
        .filter(|(_, _, eleven)| win11 || !eleven)
        .map(|(id, name, _)| (*id, *name))
        .collect();
    let mut cat = st.category;
    if !shown.iter().any(|(id, _)| *id == cat) {
        cat = sec::TASKBAR;
    }
    let focus = st.focus;
    let to_top = std::mem::take(&mut st.to_top);
    drop(st);

    ui_kit::conflict_notes(ui, dc);

    // ── The sections down the side, the chosen one beside them ───────────
    let rtl = ui_kit::rtl();
    let full = ui.available_rect_before_wrap();
    let clip = ui.clip_rect();
    if to_top {
        ui.scroll_to_rect(
            Rect::from_min_size(pos2(full.left(), page_top), vec2(1.0, 1.0)),
            Some(egui::Align::TOP),
        );
    }
    let (nav_left, content) = if rtl {
        (
            full.right() - NAV_W,
            Rect::from_min_max(
                full.min,
                pos2(full.right() - NAV_W - NAV_GAP, full.bottom()),
            ),
        )
    } else {
        (
            full.left(),
            Rect::from_min_max(pos2(full.left() + NAV_W + NAV_GAP, full.top()), full.max),
        )
    };
    // The list stays in view while the section scrolls.
    let nav_at = pos2(nav_left, full.top().max(clip.top() + 4.0));
    if let Some(picked) = nav(ui, dc, &shown, cat, nav_at) {
        cat = picked;
        let mut st = state().lock_safe();
        st.category = picked;
        st.to_top = true;
    }

    // VANTA's own add-ons (Windows 11), read once for the whole page.
    let mut edit = win11.then(shell::begin);
    // Windows' settings as the option under the pointer would make them.
    let mut tried: Option<Looks> = None;
    // Where the preview stands at the section's top.
    let mut slot: Option<Rect> = None;

    let used = ui
        .scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
            ui.set_width(content.width());
            if cat != sec::EXTRAS {
                let h = (content.width() * 0.42).clamp(170.0, 300.0);
                let (r, _) =
                    ui.allocate_exact_size(vec2(content.width(), h), egui::Sense::hover());
                slot = Some(r);
                ui.add_space(20.0);
            }
            // Another section fades in and rises into place.
            ui_kit::motion::enter(ui, egui::Id::unique("aesthetics-section-in"), cat as u64);
            if win11
                && matches!(
                    cat,
                    sec::TASKBAR | sec::MENUS | sec::FILES | sec::CLOCK | sec::WEATHER | sec::KITS
                )
            {
                shell::notes(ui, dc);
            }

            if cat == sec::TASKBAR {
                // Windows 10: the app itself lays the taskbar on something
                // else.
                if !win11 {
                    block(
                        ui,
                        dc,
                        "Taskbar look",
                        "Clear shows the desktop through it; blur and acrylic frost it",
                        |ui| {
                            picture_options(
                                ui,
                                dc,
                                "style",
                                &mut style,
                                &[
                                    ("normal".to_owned(), "Normal", "style-normal"),
                                    ("clear".to_owned(), "Clear", "style-clear"),
                                    ("blur".to_owned(), "Blur", "style-blur"),
                                    ("acrylic".to_owned(), "Acrylic", "style-acrylic"),
                                ],
                            );
                        },
                    );
                }
                if let Some(e) = edit.as_mut() {
                    shell::taskbar_theme(ui, dc, e);
                    shell::taskbar_parts(ui, dc, e);
                }
                if win11 {
                    block(ui, dc, "Taskbar alignment", "", |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "align",
                            &mut want.align,
                            &[(0u32, "Left", "align-0"), (1, "Centre", "align-1")],
                        ) {
                            tried = Some(Looks {
                                align: v,
                                ..want.clone()
                            });
                        }
                    });
                }
                block(
                    ui,
                    dc,
                    "Taskbar buttons",
                    "Combined into one icon, or each window with its name",
                    |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "combine",
                            &mut want.combine,
                            &[
                                (0u32, "Always combine", "combine-0"),
                                (1, "When it fills up", "combine-1"),
                                (2, "Never: show names", "combine-2"),
                            ],
                        ) {
                            tried = Some(Looks {
                                combine: v,
                                ..want.clone()
                            });
                        }
                    },
                );
                if win11 {
                    block(ui, dc, "Search on the taskbar", "", |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "search",
                            &mut want.search,
                            &[
                                (0u32, "Hidden", "search-0"),
                                (1, "Icon", "search-1"),
                                (3, "Icon and label", "search-3"),
                                (2, "Search box", "search-2"),
                            ],
                        ) {
                            tried = Some(Looks {
                                search: v,
                                ..want.clone()
                            });
                        }
                    });
                    block(ui, dc, "Task view button", "", |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "taskview",
                            &mut want.task_view,
                            &[
                                (true, "Shown", "taskview-1"),
                                (false, "Hidden", "taskview-0"),
                            ],
                        ) {
                            tried = Some(Looks {
                                task_view: v,
                                ..want.clone()
                            });
                        }
                    });
                }
                if let Some(e) = edit.as_mut() {
                    shell::taskbar_more(ui, dc, e);
                }
                ui_kit::group(ui, dc, Some("More for the taskbar"), None, |g| {
                    if !win11 {
                        g.row("Task view button", None, |ui| {
                            ui_kit::toggle(ui, dc, &mut want.task_view);
                        });
                    }
                    g.row(
                        "Hide the taskbar by itself",
                        Some("It slides away and comes back when the pointer reaches the edge"),
                        |ui| {
                            ui_kit::toggle(ui, dc, &mut want.auto_hide);
                        },
                    );
                    if !win11 {
                        g.row("Seconds on the clock", None, |ui| {
                            ui_kit::toggle(ui, dc, &mut want.seconds);
                        });
                        g.row("Small taskbar", None, |ui| {
                            ui_kit::toggle(ui, dc, &mut want.small_icons);
                        });
                        let st_edge = state().lock_safe().edge;
                        g.row(
                            "Taskbar position",
                            Some(
                                "Which edge of the screen the taskbar sits on (Explorer restarts for a moment)",
                            ),
                            |ui| {
                                let mut edge = st_edge.unwrap_or(3);
                                let before = edge;
                                ui_kit::segmented(
                                    ui,
                                    dc,
                                    &mut edge,
                                    &[(3u8, "Bottom"), (1, "Top"), (0, "Left"), (2, "Right")],
                                );
                                if edge != before && crate::tweaks::set_taskbar_edge(edge) {
                                    state().lock_safe().edge = Some(edge);
                                }
                            },
                        );
                        g.row(
                            "Hide the Start button",
                            Some("The taskbar starts with your apps; the Windows key still opens Start"),
                            |ui| {
                                ui_kit::toggle(ui, dc, &mut draft.tweak_hide_start);
                            },
                        );
                    }
                });
            }

            if cat == sec::MENUS {
                if let Some(e) = edit.as_mut() {
                    shell::menus(ui, dc, e);
                }
            }

            if cat == sec::WINDOWS {
                block(ui, dc, "Apps", "Light or dark windows", |ui| {
                    if let Some(v) = picture_options(
                        ui,
                        dc,
                        "apps",
                        &mut want.dark_apps,
                        &[(false, "Light", "apps-0"), (true, "Dark", "apps-1")],
                    ) {
                        tried = Some(Looks {
                            dark_apps: v,
                            ..want.clone()
                        });
                    }
                });
                block(ui, dc, "Taskbar and Start", "Light or dark", |ui| {
                    if let Some(v) = picture_options(
                        ui,
                        dc,
                        "system",
                        &mut want.dark_system,
                        &[(false, "Light", "system-1"), (true, "Dark", "system-0")],
                    ) {
                        tried = Some(Looks {
                            dark_system: v,
                            ..want.clone()
                        });
                    }
                });
                block(
                    ui,
                    dc,
                    "Transparency effects",
                    "Start, the taskbar and some windows let a little of the desktop through",
                    |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "transparency",
                            &mut want.transparency,
                            &[
                                (true, "On", "transparency-1"),
                                (false, "Off", "transparency-0"),
                            ],
                        ) {
                            tried = Some(Looks {
                                transparency: v,
                                ..want.clone()
                            });
                        }
                    },
                );
                super::accent_ui::group(ui, dc);
                ui.add_space(14.0);
                ui_kit::group(ui, dc, Some("Windows"), None, |g| {
                    g.row("Accent colour on title bars", None, |ui| {
                        ui_kit::toggle(ui, dc, &mut want.accent_titles);
                    });
                });
                if win11 {
                    super::window_look_ui::blocks(ui, dc);
                }
            }

            if cat == sec::FILES {
                if let Some(e) = edit.as_mut() {
                    shell::files(ui, dc, e);
                }
            }

            if cat == sec::CLOCK {
                if let Some(e) = edit.as_mut() {
                    shell::clock(ui, dc, e);
                }
                block(ui, dc, "Seconds on the clock", "", |ui| {
                    if let Some(v) = picture_options(
                        ui,
                        dc,
                        "seconds",
                        &mut want.seconds,
                        &[
                            (false, "Hours and minutes", "seconds-0"),
                            (true, "With seconds", "seconds-1"),
                        ],
                    ) {
                        tried = Some(Looks {
                            seconds: v,
                            ..want.clone()
                        });
                    }
                });
            }

            if cat == sec::WEATHER {
                if let Some(e) = edit.as_mut() {
                    shell::weather(ui, dc, e);
                }
            }

            if cat == sec::DESKTOP {
                block(
                    ui,
                    dc,
                    "Shortcut arrows",
                    "The small arrow Windows puts on every shortcut on the desktop",
                    |ui| {
                        if let Some(v) = picture_options(
                            ui,
                            dc,
                            "arrows",
                            &mut want.arrows,
                            &[
                                (true, "With arrows", "arrows-1"),
                                (false, "Without arrows", "arrows-0"),
                            ],
                        ) {
                            tried = Some(Looks {
                                arrows: v,
                                ..want.clone()
                            });
                        }
                    },
                );
                ui_kit::group(ui, dc, Some("Desktop"), None, |g| {
                    g.row("Icons on the desktop", None, |ui| {
                        ui_kit::toggle(ui, dc, &mut want.desktop_icons);
                    });
                    g.row(
                        "Double-click hides the icons",
                        Some("Double-click an empty spot of the desktop to clear it, and again to bring the icons back (while VANTA runs)"),
                        |ui| {
                            ui_kit::toggle(ui, dc, &mut draft.tweak_desktop_double);
                        },
                    );
                });
            }

            if cat == sec::KITS && win11 {
                live_block(
                    ui,
                    dc,
                    "Kits",
                    "A taskbar theme, a clock and a look for your apps, together with one click",
                    |ui| super::kits_ui::cards(ui, dc),
                );
            }

            if cat == sec::WIDGETS {
                super::widgets_ui::section(ui, dc, draft);
            }

            if cat == sec::EXTRAS {
                dock_group(ui, dc);
                ui.add_space(14.0);
                // ── Behaviour (done by the app itself) ───────────────────────────
                ui_kit::group(
                ui,
                dc,
                Some("Handy extras"),
                Some("Done by VANTA while it runs; nothing in Windows is changed, and turning them off is instant."),
                |g| {
                    g.row("Volume on the taskbar", Some("Scroll the mouse wheel over the taskbar to turn the volume up or down"), |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_volume_wheel);
                    });
                    g.row("Middle click closes the app", Some("Click a running app on the taskbar with the wheel to close its window, instead of opening another one"), |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_middle_close);
                    });
                    g.row("Taskbar hides for full windows", Some("The taskbar stays in view and slides away only while a window fills the screen"), |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_hide_filled);
                    });
                    g.row("Alt + drag moves windows", Some("Hold Alt and drag anywhere in a window to move it"), |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_alt_drag);
                    });
                    g.row("Ctrl + Shift + wheel: see-through windows", Some("Over a window, makes it more or less see-through"), |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.tweak_wheel_opacity);
                    });
                    let pin = draft
                        .shortcuts
                        .get(tzt_core::shortcut::Action::PinOnTop)
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| tr("Off").to_owned());
                    g.row(
                        "Keep a window on top",
                        Some("The window in front stays above the others; press again to let it go (change the key in Shortcuts)"),
                        |ui| {
                            ui.label(egui::RichText::new(pin).size(12.5).strong().color(dc.title));
                        },
                    );
                },
            );
            }

            // ── Apply ─────────────────────────────────────────────────────────
            let changed = want != have || style != draft.taskbar_style;
            let mut st = state().lock_safe();
            st.want = Some(want.clone());
            st.style = Some(style.clone());
            if changed || st.restart {
                let count = usize::from(want.align != have.align)
                    + usize::from(want.combine != have.combine)
                    + usize::from(want.search != have.search)
                    + usize::from(want.task_view != have.task_view)
                    + usize::from(want.auto_hide != have.auto_hide)
                    + usize::from(want.small_icons != have.small_icons)
                    + usize::from(want.seconds != have.seconds)
                    + usize::from(want.arrows != have.arrows)
                    + usize::from(want.desktop_icons != have.desktop_icons)
                    + usize::from(want.dark_apps != have.dark_apps)
                    + usize::from(want.dark_system != have.dark_system)
                    + usize::from(want.transparency != have.transparency)
                    + usize::from(want.accent_titles != have.accent_titles)
                    + usize::from(style != draft.taskbar_style);
                egui::Frame::NONE
                    .fill(dc.card)
                    .stroke(Stroke::new(1.0, ACCENT))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui_kit::row(ui, |ui| {
                            if changed {
                                ui.label(
                                    egui::RichText::new(trf("Changes to apply: {}", &[&count]))
                                        .font(crate::fonts::medium(14.0))
                                        .color(dc.title),
                                );
                                if theme::dialog_btn_primary(ui, tr("Apply")).clicked() {
                                    if let Some(dir) = crate::windows::aesthetics_page::data_dir() {
                                        crate::system_reset::remember_looks(&dir);
                                    }
                                    st.restart |= aesthetics::apply(&have, &want);
                                    draft.taskbar_style.clone_from(&style);
                                    st.have = Some(want.clone());
                                    st.read_at = None;
                                }
                                if theme::dialog_btn_secondary(ui, tr("Cancel"), dc).clicked() {
                                    st.want = Some(have.clone());
                                    st.style = Some(draft.taskbar_style.clone());
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new(tr(
                                        "Shortcut arrows go once Explorer starts again.",
                                    ))
                                    .color(dc.title),
                                );
                                if theme::dialog_btn_primary(ui, tr("Restart Explorer")).clicked() {
                                    std::thread::spawn(tzt_core::tweaks::restart_explorer);
                                    st.restart = false;
                                }
                                if theme::dialog_btn_secondary(ui, tr("Later"), dc).clicked() {
                                    st.restart = false;
                                }
                            }
                        });
                    });
            }
        })
        .response
        .rect;
    // The page is at least as tall as the list beside it.
    let nav_bottom = full.top() + shown.len() as f32 * NAV_STEP;
    if used.bottom() < nav_bottom {
        ui.add_space(nav_bottom - used.bottom());
    }

    // ── The preview, last: it follows what was just chosen or pointed at ──
    let focus = match edit.as_ref().and_then(|e| e.focus) {
        Some(f) => {
            state().lock_safe().focus = f;
            f
        }
        None => focus,
    };
    let looks = tried.as_ref().unwrap_or(&want);
    let desk = model(looks, &style, edit.as_ref().map(shell::shown), cat, focus);
    // Every option's picture starts from the model as chosen (not as
    // pointed at), on the next frame.
    let chosen = model(&want, &style, edit.as_ref().map(|e| &e.m), cat, focus);
    ui.ctx().data_mut(|d| d.insert_temp(desk_id(), chosen));
    if let Some(slot) = slot {
        preview(ui, dc, slot, used.bottom(), &desk, span(cat));
    }
    if let Some(e) = edit {
        shell::finish(ui, e);
    }
}

/// The app's data folder (where the looks from before VANTA are kept).
pub fn data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("com.vanta.app"))
}

/// VANTA Dock: on or off, and how it looks. On, it runs on its own and
/// starts with Windows, so it stays with VANTA closed.
fn dock_group(ui: &mut egui::Ui, dc: &DialogColors) {
    use crate::dock_link;
    let id = egui::Id::unique("aesthetics-dock");
    let (mut on, mut s) = ui.ctx().data_mut(|d| {
        d.get_temp::<(bool, dock_link::DockSettings)>(id)
            .unwrap_or_else(|| (dock_link::enabled(), dock_link::read_settings()))
    });
    let before = (on, s.clone());
    ui_kit::group(
        ui,
        dc,
        Some("Dock"),
        Some("A row of your programs along the bottom of the screen. Drop a program on it to pin it; right-click an icon for more. It keeps working with VANTA closed."),
        |g| {
            g.row("Show the dock", Some("Starts with Windows while it's on"), |ui| {
                ui_kit::toggle(ui, dc, &mut on);
            });
            if on {
                g.row("Icon size", None, |ui| {
                    let mut v = s.size.round() as i32;
                    if ui_kit::slider_range(ui, dc, &mut v, 32..=72, 2, " px").changed() {
                        s.size = v as f32;
                    }
                });
                g.row("Grow under the pointer", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.magnify);
                });
                g.row("Hide until the pointer reaches the bottom", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.autohide);
                });
                g.row("Hide during full-screen games and videos", None, |ui| {
                    ui_kit::toggle(ui, dc, &mut s.hide_fullscreen);
                });
            }
        },
    );
    if before.1 != s {
        // Pins may have changed in the dock since this page read them.
        let mut now = dock_link::read_settings();
        now.size = s.size;
        now.magnify = s.magnify;
        now.autohide = s.autohide;
        now.hide_fullscreen = s.hide_fullscreen;
        dock_link::write_settings(&now);
        s = now;
    }
    if before.0 != on && !dock_link::set_enabled(on) {
        on = dock_link::enabled();
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, (on, s)));
}
