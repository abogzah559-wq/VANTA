//! The app's window: the sidebar lists every page — an Overview of the PC
//! right now, the VANTA look (Overlay, Desktop, Alerts — `profile_look.rs`)
//! and the app-wide pages (Capture, Aesthetics, Tweaks, Display, Shortcuts,
//! General). Built from `ui_kit` and the dialog contract in
//! `docs/ui-design-system.md`. Every change applies and is saved at once.

mod overview;

use crate::lock_ext::LockSafe;
use crate::theme::DialogColors;
use crate::windows::profile_look::{self, LookEditor, LookLink};
use crate::windows::ui_kit::{self, Icon};
use overview::overview_page;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Overview,
    Overlay,
    Capture,
    Tweaks,
    Aesthetics,
    Apps,
    Alerts,
    Desktop,
    Display,
    Shortcuts,
    General,
}

/// What the app-wide pages need besides the look: the settings being
/// edited and where they go. Every change applies and is saved at once.
pub struct SettingsLink<'a> {
    pub state: &'a Arc<std::sync::Mutex<crate::windows::settings::SettingsWindow>>,
    pub dcomp_available: bool,
    /// The latest readings, for the Overview's live cards.
    pub latest: &'a crate::PollStats,
}

/// The window's own state: the page shown and the look being edited.
#[derive(Default)]
pub struct ControlUi {
    tab: Page,
    look: LookEditor,
    /// What is typed in the sidebar's search box.
    search: String,
}

impl ControlUi {
    /// Shows `page` the next time the window renders (a link from Settings).
    pub fn open_page(&mut self, page: Page) {
        self.tab = page;
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    main_ctx: &egui::Context,
    open: &Arc<AtomicBool>,
    needs_focus: &Arc<AtomicBool>,
    dc: &DialogColors,
    ui_state: &mut ControlUi,
    look_link: &LookLink,
    settings_link: &SettingsLink,
) {
    let ctx = &ui.ctx().clone();
    dc.apply_to_ctx(ctx);
    if needs_focus.swap(false, Ordering::Relaxed) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }
    ui_state.look.sync(None, look_link);
    // The look applies and is kept at once, like every app-wide setting.
    if ui_state.look.dirty() {
        ui_state.look.save(look_link);
    }

    ui_kit::resize_edges(ui, dc);
    ui_kit::title_bar(ui, dc, "control", |_| {});

    // The welcome tour takes the whole window until it is done or skipped.
    let touring = crate::windows::tour::showing();
    if touring {
        egui::CentralPanel::default()
            .frame(ui_kit::dialog_frame(dc).inner_margin(egui::Margin::symmetric(24, 8)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let avail = ui.available_rect_before_wrap();
                        let w = avail.width().min(760.0);
                        let rect = egui::Rect::from_min_size(
                            egui::pos2((avail.center().x - w / 2.0).round(), avail.top()),
                            egui::vec2(w, avail.height().max(1.0)),
                        );
                        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                            crate::windows::tour::show(ui, dc);
                        });
                    });
            });
    }
    if !touring {
        // ── Sidebar: every page of the app ───────────────────────────────────
        crate::windows::ui_kit::side_panel("control_nav")
            .resizable(false)
            .exact_size(ui_kit::SIDEBAR_W)
            .frame(ui_kit::dialog_frame(dc).inner_margin(egui::Margin::same(10)))
            .show(ui, |ui| {
                // Search: Ctrl+F goes to the box, Enter opens the first
                // result, Esc clears it.
                let box_id = egui::Id::unique("control_search");
                // A development build can open with something typed:
                // TZT_RIG_SEARCH=<text>.
                if cfg!(debug_assertions) {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| {
                        if let Ok(text) = std::env::var("TZT_RIG_SEARCH") {
                            ui_state.search = text;
                        }
                    });
                }
                let field =
                    ui_kit::search_field(ui, dc, box_id, &mut ui_state.search, "Search settings");
                if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                    field.request_focus();
                }
                if field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ui_state.search.clear();
                }
                let hits = crate::windows::search::find(&ui_state.search, 14);
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut go: Option<crate::windows::search::Hit> =
                    entered.then(|| hits.first().cloned()).flatten();
                // A development build can open the first result by itself
                // (TZT_RIG_SEARCH_GO=1), as Enter does.
                if cfg!(debug_assertions) && !hits.is_empty() {
                    static ONCE: std::sync::Once = std::sync::Once::new();
                    ONCE.call_once(|| {
                        if std::env::var_os("TZT_RIG_SEARCH_GO").is_some() {
                            go = hits.first().cloned();
                        }
                    });
                }
                ui.add_space(6.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if !ui_state.search.trim().is_empty() {
                        if hits.is_empty() {
                            ui_kit::nav_header(ui, dc, "Nothing found");
                        }
                        for hit in &hits {
                            let page = crate::windows::search::page_name(hit.page);
                            if ui_kit::result_item(ui, dc, &hit.title, page).clicked() {
                                go = Some(hit.clone());
                            }
                        }
                        return;
                    }
                    ui.add_space(4.0);
                    for &(page, icon, label) in PAGES {
                        if let Some(header) = nav_section(page) {
                            ui_kit::nav_header(ui, dc, header);
                        }
                        if ui_kit::nav_item(ui, dc, icon, label, ui_state.tab == page).clicked() {
                            ui_state.tab = page;
                        }
                    }
                });
                if let Some(hit) = go {
                    ui_state.tab = hit.page;
                    if let Some(section) = hit.section {
                        crate::windows::aesthetics_page::open_section(section);
                    }
                    ui_state.search.clear();
                }
            });

        // ── The page ─────────────────────────────────────────────────────────
        egui::CentralPanel::default()
            .frame(ui_kit::dialog_frame(dc).inner_margin(egui::Margin {
                left: 24,
                // The rest of this side's room is the scroll bar's own
                // (`SCROLL_GUTTER`).
                right: 24 - SCROLL_GUTTER as i8,
                top: 18,
                bottom: 8,
            }))
            .show(ui, |ui| {
                let profile_name = crate::i18n::tr("this profile");
                let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
                // Debug builds only: `TZT_RIG_SCROLL=<px>` holds the page
                // scrolled there, for screenshots of its lower parts.
                if cfg!(debug_assertions) {
                    if let Some(y) = std::env::var("TZT_RIG_SCROLL")
                        .ok()
                        .and_then(|v| v.parse::<f32>().ok())
                    {
                        area = area.vertical_scroll_offset(y);
                    }
                }
                area.show(ui, |ui| {
                    // Which page shows, for its fade-in.
                    let key = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        format!("{:?}", ui_state.tab).hash(&mut h);
                        h.finish()
                    };
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::unique("page_shown_key"), key));
                    centered_column(ui, |ui| match ui_state.tab {
                        Page::Overview => overview_page(ui, dc, settings_link.latest),
                        Page::Overlay => {
                            profile_look::overlay_page(
                                ui,
                                dc,
                                profile_name,
                                &mut ui_state.look,
                                look_link,
                            );
                            ui.add_space(8.0);
                            ui_kit::skip_next_page_header(ui);
                            settings_section(
                                ui,
                                dc,
                                crate::windows::settings::Page::Overlay,
                                look_link,
                                settings_link,
                            );
                        }
                        Page::Desktop => {
                            profile_look::desktop_page(
                                ui,
                                dc,
                                profile_name,
                                &mut ui_state.look,
                                look_link,
                            );
                            ui.add_space(8.0);
                            ui_kit::skip_next_page_header(ui);
                            settings_section(
                                ui,
                                dc,
                                crate::windows::settings::Page::Background,
                                look_link,
                                settings_link,
                            );
                        }
                        Page::Alerts => {
                            // The master switch and what it lets through first,
                            // then the levels that raise an alert.
                            settings_section(
                                ui,
                                dc,
                                crate::windows::settings::Page::Notifications,
                                look_link,
                                settings_link,
                            );
                            ui.add_space(8.0);
                            ui_kit::skip_next_page_header(ui);
                            profile_look::alerts_page(
                                ui,
                                dc,
                                profile_name,
                                &mut ui_state.look,
                                look_link,
                            );
                        }
                        Page::Display => crate::windows::display_page::page(ui, dc),
                        Page::Tweaks => settings_section(
                            ui,
                            dc,
                            crate::windows::settings::Page::Tweaks,
                            look_link,
                            settings_link,
                        ),
                        Page::Aesthetics => settings_section(
                            ui,
                            dc,
                            crate::windows::settings::Page::Aesthetics,
                            look_link,
                            settings_link,
                        ),
                        Page::Apps => crate::windows::apps_page::page(ui, dc),
                        Page::Capture => settings_section(
                            ui,
                            dc,
                            crate::windows::settings::Page::Capture,
                            look_link,
                            settings_link,
                        ),
                        Page::Shortcuts => settings_section(
                            ui,
                            dc,
                            crate::windows::settings::Page::Shortcuts,
                            look_link,
                            settings_link,
                        ),
                        Page::General => settings_section(
                            ui,
                            dc,
                            crate::windows::settings::Page::General,
                            look_link,
                            settings_link,
                        ),
                    });
                });
            });
    }

    // The app-wide settings: applied and saved as they change.
    crate::windows::settings::apply_live(
        ui.ctx(),
        main_ctx,
        settings_link.state,
        look_link.settings,
        look_link.reload,
        look_link.dir,
        ui_state.tab == Page::Shortcuts,
    );

    if ctx.input(|i| i.viewport().close_requested()) {
        crate::windows::settings::close_live(
            settings_link.state,
            look_link.settings,
            look_link.dir,
        );
        open.store(false, Ordering::Relaxed);
        main_ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// The pages, in sidebar order.
const PAGES: &[(Page, Icon, &str)] = &[
    (Page::Overview, Icon::Overview, "Overview"),
    (Page::Overlay, Icon::Overlay, "Overlay"),
    (Page::Capture, Icon::Capture, "Capture"),
    (Page::Aesthetics, Icon::Aesthetics, "Aesthetics"),
    (Page::Apps, Icon::Apps, "Apps"),
    (Page::Tweaks, Icon::Tweaks, "Tweaks"),
    (Page::Desktop, Icon::Desktop, "Desktop"),
    (Page::Display, Icon::Lighting, "Screen light and colour"),
    (Page::Alerts, Icon::Alerts, "Alerts"),
    (Page::Shortcuts, Icon::Keyboard, "Shortcuts"),
    (Page::General, Icon::General, "General"),
];

/// One of the app-wide pages, drawn from the settings being edited.
fn settings_section(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    page: crate::windows::settings::Page,
    look_link: &LookLink,
    settings_link: &SettingsLink,
) {
    let mut st = settings_link.state.lock_safe();
    crate::windows::settings::page(
        ui,
        dc,
        page,
        &mut st,
        look_link.settings,
        look_link.reload,
        look_link.dir,
        settings_link.dcomp_available,
        look_link.open,
    );
}

/// The sidebar section a page starts, if it starts one.
fn nav_section(page: Page) -> Option<&'static str> {
    match page {
        Page::Overlay => Some("VANTA"),
        Page::Display => Some("Screen"),
        Page::Shortcuts => Some("App"),
        _ => None,
    }
}

/// The widest a page's content gets: on a big window it sits in the
/// middle instead of stretching across the screen.
const MAX_PAGE_WIDTH: f32 = 920.0;

/// Lays a page out in a centred column at most [`MAX_PAGE_WIDTH`] wide.
/// Room kept free beside the page for its scroll bar, so the bar never
/// lies over a title or a card's edge.
const SCROLL_GUTTER: f32 = 14.0;

fn centered_column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    // A new page fades in and rises into place, so moving between pages
    // feels like one app rather than a redraw.
    let page = ui
        .ctx()
        .data(|d| d.get_temp::<u64>(egui::Id::unique("page_shown_key")));
    let t = ui_kit::motion::entered(ui.ctx(), egui::Id::unique("page_in"), page.unwrap_or(0));
    let mut avail = ui.available_rect_before_wrap();
    avail.max.x -= SCROLL_GUTTER;
    let w = avail.width().min(MAX_PAGE_WIDTH);
    let rect = egui::Rect::from_min_size(
        egui::pos2(
            (avail.center().x - w / 2.0).round(),
            avail.top() + (1.0 - t) * ui_kit::motion::RISE,
        ),
        egui::vec2(w, avail.height().max(1.0)),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_opacity(t);
        add(ui);
    });
}
