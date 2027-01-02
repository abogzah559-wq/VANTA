//! The VANTA app (`01` §4, `03` F2.1): one copy at a time, an icon in the
//! notification area, and the settings window when asked for.
//!
//! Everything runs on one thread. At rest only the icon's hidden window is
//! there, waiting for messages: no UI is made (no compositor, no device,
//! no fonts). The pointer resting on the icon, its menu, or the settings
//! window make the UI; the settings window is hidden when closed and
//! destroyed [`RELEASE_AFTER`] later, and once nothing shows and it is gone
//! the UI goes too, [`RELEASE_AFTER`] after the last thing closed.
//!
//! The UI's language is the settings' (`auto`, `ar` or `en`), read at
//! start and changed while it runs by [`App::set_language`] (`03` F3.1);
//! so is its typography, font and digits, each time the UI is made and by
//! [`App::set_typography`] (F3.3); its colours follow Windows' mode for
//! apps, and change with it.
//!
//! The VANTA bar ([`bar`], `04` S1.1), when it is on, keeps the UI made;
//! its apps are [`bar_apps`] (`04` S1.3). So does the clock over Windows'
//! taskbar while the bar is off ([`clock_free`], `04` S2). The overlay
//! ([`overlay`], `04` S5) keeps it while it is on, and with it the island
//! that rests on its plate ([`island`], `04` S4).

// The Apps page (`07` P1).
#[cfg(windows)]
pub mod appearance;
#[cfg(windows)]
pub mod apps;
#[cfg(windows)]
pub mod apps_editor;
pub mod apps_library;
#[cfg(windows)]
pub mod apps_looks;
pub mod apps_packs;
pub mod apps_suggest;
#[cfg(windows)]
pub mod bar;
#[cfg(windows)]
pub mod bar_apps;
#[cfg(windows)]
pub mod bar_drop;
#[cfg(windows)]
pub mod bar_edit;
#[cfg(windows)]
pub mod bar_flight;
#[cfg(windows)]
pub mod bar_full;
#[cfg(windows)]
pub mod bar_ground;
#[cfg(windows)]
pub mod bar_hide;
#[cfg(windows)]
pub mod bar_layout;
mod bar_looks;
#[cfg(windows)]
pub mod bar_magnify;
#[cfg(windows)]
pub mod bar_menu;
#[cfg(windows)]
pub mod bar_motion;
#[cfg(windows)]
pub mod bar_parts;
#[cfg(windows)]
pub mod bar_preview;
#[cfg(windows)]
pub mod bar_previews;
#[cfg(windows)]
mod bar_stand;
#[cfg(windows)]
pub mod bar_system;
#[cfg(windows)]
pub mod calibrate;
// The Capture page and how the recorder is asked to make videos (`05`).
#[cfg(windows)]
pub mod capture_apps;
pub mod capture_check;
mod capture_choice;
pub mod capture_control;
pub mod capture_files;
#[cfg(windows)]
pub mod capture_frames;
#[cfg(windows)]
pub mod capture_gallery;
pub mod capture_host;
#[cfg(windows)]
pub mod capture_inside;
pub mod capture_over;
pub mod capture_page;
#[cfg(windows)]
pub mod capture_panel;
#[cfg(windows)]
pub mod capture_part;
#[cfg(windows)]
pub mod capture_player;
pub mod capture_quiet;
pub mod capture_replay;
#[cfg(windows)]
pub mod capture_shelf;
pub mod capture_shots;
#[cfg(windows)]
pub mod capture_signs;
#[cfg(windows)]
pub mod capture_sound;
#[cfg(windows)]
pub mod capture_sources;
#[cfg(windows)]
pub mod capture_test;
#[cfg(windows)]
pub mod capture_tile;
#[cfg(windows)]
pub mod capture_timeline;
pub mod capture_video;
#[cfg(windows)]
pub mod changed;
// The conflicts table on the settings window's rows (`07` P0).
#[cfg(windows)]
pub mod clock;
pub mod clock_face;
#[cfg(windows)]
pub mod clock_free;
#[cfg(windows)]
pub mod conflicts;
#[cfg(windows)]
pub mod display;
#[cfg(windows)]
pub mod game_frame;
#[cfg(windows)]
pub mod general;
#[cfg(windows)]
pub mod general_about;
#[cfg(windows)]
pub mod general_backup;
#[cfg(windows)]
pub mod general_diagnostics;
#[cfg(windows)]
pub mod general_look;
#[cfg(windows)]
pub mod general_parts;
#[cfg(windows)]
pub mod general_updates;
#[cfg(windows)]
pub mod heard;
#[cfg(windows)]
pub mod island;
#[cfg(windows)]
mod island_discord;
#[cfg(windows)]
pub mod island_page;
#[cfg(windows)]
pub mod island_pages;
#[cfg(windows)]
pub mod island_parts;
#[cfg(windows)]
pub mod island_rest;
#[cfg(windows)]
pub mod island_stage;
#[cfg(windows)]
mod island_tint;
#[cfg(windows)]
pub mod island_words;
#[cfg(windows)]
pub mod keys;
#[cfg(windows)]
pub mod menu;
#[cfg(windows)]
mod microphone_cards;
mod microphone_file;
mod microphone_help;
mod microphone_knobs;
pub mod microphone_meters;
pub mod microphone_mute;
pub mod microphone_page;
mod microphone_sound;
mod microphone_studio;
mod microphone_tone;
mod microphone_try;
pub mod options;
#[cfg(windows)]
pub mod overlay;
#[cfg(windows)]
pub mod overlay_check;
pub mod overlay_face;
#[cfg(windows)]
pub mod overlay_page;
#[cfg(windows)]
pub mod overlay_stage;
#[cfg(windows)]
pub mod overview;
#[cfg(windows)]
pub mod page;
#[cfg(windows)]
pub mod page_sheet;
#[cfg(windows)]
pub mod pages;
#[cfg(windows)]
pub mod self_test;
#[cfg(windows)]
pub mod settings;
#[cfg(windows)]
pub mod shortcuts;
#[cfg(windows)]
pub mod theme;
#[cfg(windows)]
pub mod theme_crop;
#[cfg(windows)]
pub mod theme_media;
#[cfg(windows)]
pub mod theme_picker;
#[cfg(windows)]
pub mod theme_sample;
pub mod tokens;
#[cfg(windows)]
pub mod tray;
// The Tweaks page (`07` P2).
#[cfg(windows)]
pub mod tweaks;
// The Desktop page (`07` P3).
#[cfg(windows)]
pub mod desktop;
#[cfg(windows)]
#[cfg(windows)]
pub mod typography;
#[cfg(windows)]
pub mod weather;
#[cfg(windows)]
pub mod weather_icons;
#[cfg(windows)]
pub mod weather_pop;

#[cfg(windows)]
pub mod aesthetics;
// The Alerts page (`07` P6), what raises them and their toasts.
#[cfg(windows)]
pub mod aesthetics_advanced;
#[cfg(windows)]
mod aesthetics_clock;
#[cfg(windows)]
pub mod aesthetics_desktop;
#[cfg(windows)]
pub mod aesthetics_kits;
#[cfg(windows)]
mod aesthetics_look;
#[cfg(windows)]
pub mod aesthetics_off;
#[cfg(windows)]
pub mod aesthetics_weather;
#[cfg(windows)]
pub mod aesthetics_widgets;
#[cfg(windows)]
pub mod aesthetics_windows;
#[cfg(windows)]
pub mod alert_watch;
#[cfg(windows)]
pub mod alerts;
pub mod clean_desktop;
#[cfg(windows)]
pub mod extras;
#[cfg(windows)]
pub mod fade;
// The Device health page (`07` P7).
#[cfg(windows)]
pub mod health;
#[cfg(windows)]
pub mod health_battery;
#[cfg(windows)]
pub mod health_clean;
#[cfg(windows)]
pub mod health_drivers;
#[cfg(windows)]
pub mod health_heat;
#[cfg(windows)]
pub mod health_integrity;
#[cfg(windows)]
pub mod health_memory;
#[cfg(windows)]
pub mod health_network;
pub mod health_report;
pub mod health_score;
#[cfg(windows)]
pub mod health_startup;
pub mod health_weekly;
#[cfg(windows)]
pub mod kits;
#[cfg(windows)]
pub mod later;
#[cfg(windows)]
pub mod mouse;
#[cfg(windows)]
pub mod parts;
#[cfg(windows)]
pub mod starts;
#[cfg(windows)]
pub mod toasts;
#[cfg(windows)]
pub mod tour;
#[cfg(windows)]
pub mod updates;
#[cfg(windows)]
pub mod widgets_panel;

#[cfg(windows)]
pub use run::{direction, run, windows_theme, App};

/// The app's UI, made when it is not there yet; without the app (the
/// tests), the one there is.
#[cfg(windows)]
fn ui_now() -> windows::core::Result<Option<std::rc::Rc<vanta_ui::Ui>>> {
    match App::running() {
        Some(app) => app.for_a_window().map(Some),
        None => Ok(vanta_ui::Ui::current()),
    }
}

/// The options of the pages made so far, for the settings window.
#[cfg(windows)]
pub fn content() -> settings::Content {
    let (general, aesthetics, apps) = (general::content(), aesthetics::content(), apps::content());
    let (tweaks, desktop, display) = (tweaks::content(), desktop::content(), display::content());
    let (alerts, shortcuts, health) = (alerts::content(), shortcuts::content(), health::content());
    let (overlay, island) = (overlay_page::content(), island_page::content());
    let (capture, microphone) = (capture_page::content(), microphone_page::content());
    std::rc::Rc::new(move |b, frames, index| {
        aesthetics(b, frames, index)?;
        apps(b, frames, index)?;
        desktop(b, frames, index)?;
        display(b, frames, index)?;
        overlay(b, frames, index)?;
        island(b, frames, index)?;
        capture(b, frames, index)?;
        microphone(b, frames, index)?;
        tweaks(b, frames, index)?;
        health(b, frames, index)?;
        alerts(b, frames, index)?;
        shortcuts(b, frames, index)?;
        general(b, frames, index)
    })
}

// `allow(unsafe_code)`: the message loop at rest is Win32 calls with no safe
// wrapper.
#[cfg(windows)]
#[allow(unsafe_code)]
mod run {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use vanta_ui::layout::Direction;
    use vanta_ui::tokens::Theme;
    use vanta_ui::ui::Ui;
    use windows::core::Result;
    use windows::Win32::System::Threading::INFINITE;
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW,
        TranslateMessage, ASFW_ANY, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
    };

    use super::menu::{Pick, TrayMenu};
    use super::settings::{Content, Place, SettingsWindow};
    use super::tokens::RELEASE_AFTER;
    use super::tray::{Event, Tray};
    use crate::i18n::is_arabic;

    /// How long the UI's loop waits at most before it looks again (it wakes
    /// for what arrives: this only bounds the wait).
    const LONGEST_WAIT: Duration = Duration::from_secs(3600);

    /// How much longer what was hidden `hidden_for` ago waits before it
    /// goes `after` it was hidden: none within 5 ms of it.
    pub(super) fn still_to_wait(hidden_for: Duration, after: Duration) -> Option<Duration> {
        after
            .checked_sub(hidden_for)
            .filter(|rest| *rest > Duration::from_millis(5))
    }

    /// The compositor has let go of a window that went within this.
    const GONE_AFTER: Duration = Duration::from_secs(2);

    /// Gives Windows back what `ui`'s texts, its glass, its devices and the
    /// heaps keep of what was drawn and is gone; the heaps' alone when the UI
    /// went too.
    pub(super) fn give_back(ui: Option<&Ui>) {
        if let Some(ui) = ui {
            crate::log::failed("memory", ui.text().map(|text| text.forget()));
            if let Some(glass) = ui.glass_made() {
                glass.forget();
            }
            crate::log::failed("memory", ui.device().trim());
        }
        crate::log::failed("memory", vanta_ui::give_memory_back());
    }

    /// Gives back what a window that went leaves behind, and draws what stays
    /// of `ui` again apart from it: what the bar drew while the window was
    /// there lay among the window's drawings, and kept their textures
    /// ([`vanta_ui::surface::Surfaces::gather`]). Painting takes memory of
    /// its own: [`give_back`] once more when the compositor has let go of the
    /// window.
    pub(super) fn window_gone(ui: Option<&Ui>) {
        give_back(ui);
        if let Some(ui) = ui {
            crate::log::failed("memory", ui.surfaces().gather());
        }
    }

    /// Gives `ui`'s text the font and digits stored as `font` and
    /// `digits`; true when they changed.
    fn apply_typography(ui: &Ui, font: &str, digits: &str) -> Result<bool> {
        let text = ui.text()?;
        let font = super::typography::font(font, text.fonts());
        text.set_typography(&font, super::typography::digits(digits))
    }

    /// Whether the user started VANTA themselves: not Windows, which starts
    /// it quietly, the installer, or the guard after a crash. Its window
    /// opens then (0.1.0's).
    fn by_hand(args: &[String]) -> bool {
        !args.iter().any(|a| {
            a == vanta_core::sign_in::BACKGROUND
                || a == vanta_core::guard::RECOVERED
                || a.starts_with(super::updates::JUST_UPDATED)
        })
    }

    /// Starts VANTA with `args` (without the program), or shows the copy
    /// that runs; returns when it quits.
    pub fn run(args: &[String]) -> Result<()> {
        // Started again to take a backup in: after the one before it.
        crate::backup::wait_for_the_one_before();
        if let Some(dir) = vanta_core::paths::data_dir() {
            crate::i18n::set_language(&vanta_core::settings::load_settings(&dir).language);
        }
        let by_hand = by_hand(args);
        if crate::single_instance::ensure_single_instance(by_hand) {
            return Ok(());
        }
        crate::log::info(concat!("VANTA ", env!("CARGO_PKG_VERSION"), " started"));
        // A restored backup goes in before anything reads its file.
        let restored = crate::backup::at_start();
        if restored.is_some() {
            if let Some(dir) = vanta_core::paths::data_dir() {
                crate::i18n::set_language(&vanta_core::settings::load_settings(&dir).language);
            }
        }
        let updated = super::updates::was_updated(args);
        if updated {
            super::general_updates::tell_news();
        }
        // 0.1.0's start with Windows taken over, off this thread: the Task
        // Scheduler answers in its own time.
        let settled = std::thread::Builder::new()
            .name("vanta-sign-in".into())
            .spawn(|| {
                if let Err(e) = vanta_core::sign_in::settle() {
                    crate::log::error("start with Windows", &e);
                }
            });
        if let Err(e) = settled {
            crate::log::error("start with Windows", &e);
        }
        // Screens an older version named by their place in a list.
        crate::screens::adopt_saved();
        App::start(super::content(), RELEASE_AFTER)?;
        super::overview::provide(
            super::overview::Slot::Bar,
            std::rc::Rc::new(super::bar::Feature),
        );
        super::overview::provide(
            super::overview::Slot::Overlay,
            std::rc::Rc::new(super::overlay::Feature),
        );
        let Some(app) = App::running() else {
            return Ok(());
        };
        // The processor's temperature and power, while the user lets the
        // driver be used (`07` P8).
        super::general_parts::follow();
        if vanta_core::paths::data_dir()
            .is_some_and(|dir| vanta_core::settings::load_settings(&dir).vanta_bar)
        {
            app.show_bar(true)?;
        }
        app.follow_clock();
        app.follow_overlay();
        app.follow_icon_look();
        // The alerts' watch, while they are on (`07` P6).
        app.follow_alerts();
        // What starts with Windows measured once, 90 s after sign-in
        // (`07` P7).
        super::health_startup::follow_sign_in();
        // The weekly health check, while it is on (`07` P7).
        app.follow_weekly_check();
        // The daily look for updates, while it is on (`07` P8).
        app.follow_updates();
        // The accent while it is the wallpaper's: another may have come.
        app.follow_wallpaper();
        // The app windows' look, the desktop's double click (`04` S7) and
        // the handy extras (`07` P2), while VANTA runs.
        crate::window_look::start();
        super::extras::follow();
        // The video on the desktop (`07` P3.1), while VANTA runs.
        if let Some(dir) = vanta_core::paths::data_dir() {
            crate::video_supervisor::follow(dir);
        }
        // The widgets panel's listeners and its shortcut (`04` S7).
        crate::widgets::follow(&crate::widgets::current());
        super::widgets_panel::hold();
        // What a thread without a window has to say.
        if let Some(tray) = app.tray.borrow().as_ref() {
            super::toasts::follow(tray.alerter());
        }
        // The recorder, for the instant replay and what is asked of it
        // (`05` C5).
        if let Some(wake) = app.alerter() {
            super::capture_host::start(wake);
        }
        // Whether the microphone still goes through VANTA, while it should
        // (`06` M1).
        super::microphone_page::start();
        // Explorer's own looks, when the experimental styling is on
        // (`01` §9).
        crate::shell_mods::start_explorer();
        app.hold_shortcuts();
        super::keys::tell(&app);
        if let Some(tray) = app.tray.borrow().as_ref() {
            crate::single_instance::listen_for_show(tray.poster());
            crate::single_instance::listen_for_quit(tray.closer());
            if let Some(guard) = crate::guarded::get() {
                guard.on_panic(tray.hider());
            }
        }
        // Started by the user, or by the installer after an update: its
        // window.
        if by_hand || super::updates::just_updated(args) {
            app.open_by_hand()?;
        }
        if let Some(r) = restored {
            super::general_backup::restored(&app, &r)?;
        }
        while !app.quitting.get() {
            if !app.turn(LONGEST_WAIT)? {
                break;
            }
        }
        app.end();
        crate::log::info("VANTA ended");
        if app.again.get() {
            crate::backup::start_after(&app.next.borrow());
        }
        Ok(())
    }

    thread_local! {
        static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
    }

    /// What runs (see the module).
    pub struct App {
        tray: RefCell<Option<Tray>>,
        ui: RefCell<Option<Rc<Ui>>>,
        menu: RefCell<Option<Rc<TrayMenu>>>,
        settings: RefCell<Option<SettingsWindow>>,
        content: Content,
        /// How long after it closed the settings window goes, and the UI
        /// once nothing shows ([`RELEASE_AFTER`]; the tests wait less).
        release_after: Duration,
        /// Where the settings window was, within this run.
        position: Cell<Option<(i32, i32)>>,
        /// The page it showed and its sidebar, within this run.
        place: Cell<Place>,
        /// When the settings window was hidden.
        hidden_at: Cell<Option<Instant>>,
        /// Changes with each thing shown or closed: a release timer set
        /// before it is void.
        generation: Cell<u64>,
        release_due: Cell<bool>,
        quitting: Cell<bool>,
        /// It quits to start again ([`App::restart`]).
        again: Cell<bool>,
        /// With what ([`App::leave_for`]).
        next: RefCell<Vec<String>>,
        /// The shortcuts' numbers Windows refused when last held (another
        /// program holds them).
        refused: RefCell<std::collections::HashSet<i32>>,
    }

    impl App {
        /// Adds the icon; the settings window shows `content`.
        pub fn start(content: Content, release_after: Duration) -> Result<()> {
            let app = Rc::new(Self {
                tray: RefCell::new(None),
                ui: RefCell::new(None),
                menu: RefCell::new(None),
                settings: RefCell::new(None),
                content,
                release_after,
                position: Cell::new(None),
                place: Cell::default(),
                hidden_at: Cell::new(None),
                generation: Cell::new(0),
                release_due: Cell::new(false),
                quitting: Cell::new(false),
                again: Cell::new(false),
                next: RefCell::default(),
                refused: RefCell::default(),
            });
            APP.with(|a| *a.borrow_mut() = Some(Rc::clone(&app)));
            let tray = Tray::new(|event| {
                if let Some(app) = APP.with(|a| a.borrow().clone()) {
                    if let Err(e) = app.on(event) {
                        crate::log::error("vanta", &e);
                    }
                }
            })?;
            *app.tray.borrow_mut() = Some(tray);
            Ok(())
        }

        /// Waits up to `limit` for what arrives and handles it: with the UI
        /// made, its loop, until something is to be released (then it is) or
        /// VANTA quits; without it, the thread's messages. False on
        /// `WM_QUIT`.
        pub fn turn(&self, limit: Duration) -> Result<bool> {
            let Some(ui) = self.ui() else {
                return Ok(wait_for_messages(limit));
            };
            let began = Instant::now();
            let done = ui.run_until(|| self.release_due.get() || self.quitting.get(), limit)?;
            drop(ui);
            if self.release_due.replace(false) {
                self.release();
            }
            // Ended before its time with nothing done: `WM_QUIT`.
            Ok(done || began.elapsed() >= limit)
        }

        /// The app of this thread, once [`App::start`] ran (a page shown
        /// on its own, in a test, has none).
        pub fn running() -> Option<Rc<Self>> {
            APP.with(|a| a.borrow().clone())
        }

        pub fn ui(&self) -> Option<Rc<Ui>> {
            self.ui.borrow().clone()
        }

        pub fn settings(&self) -> Option<SettingsWindow> {
            self.settings.borrow().clone()
        }

        pub fn menu(&self) -> Option<Rc<TrayMenu>> {
            self.menu.borrow().clone()
        }

        pub fn quitting(&self) -> bool {
            self.quitting.get()
        }

        pub fn release_due(&self) -> bool {
            self.release_due.get()
        }

        fn on(self: &Rc<Self>, event: Event) -> Result<()> {
            match event {
                Event::Open => self.open_by_hand(),
                Event::Menu { x, y, keyboard } => {
                    let (x, y, keyboard) = match super::bar_system::menu_asked() {
                        Some((x, y)) => (x, y, false),
                        None => (x, y, keyboard),
                    };
                    self.ensure_menu()?.open(x, y, keyboard)
                }
                Event::Card(true) => {
                    let rect = self.tray.borrow().as_ref().and_then(Tray::rect);
                    match rect {
                        Some(r) => self.ensure_menu()?.show_card(r),
                        None => Ok(()),
                    }
                }
                Event::Card(false) => {
                    if let Some(menu) = self.menu() {
                        if menu.card_showing() {
                            menu.hide_card()?;
                            self.closed();
                        }
                    }
                    Ok(())
                }
                Event::Look => {
                    super::bar::look_changed();
                    super::clock_free::look_changed();
                    // The Desktop page shows the screens there are.
                    super::desktop::screens_changed();
                    // A screen a setting names by an old name is there now.
                    crate::screens::adopt_saved();
                    super::overlay_page::screens_changed();
                    // A border in Windows' accent follows it.
                    crate::window_look::start();
                    // The screens may have changed: the plate goes where
                    // they now are.
                    super::overlay::refresh();
                    super::capture_sources::windows_changed();
                    super::display::follow();
                    // Auto's icons follow Windows' mode (`07` P1.6).
                    self.follow_icon_look();
                    // The accent follows a new wallpaper.
                    self.follow_wallpaper();
                    self.restyle()
                }
                // Windows' clock set, its zone or its region's format
                // changed, or the PC woke (`04` S2).
                Event::Time { woke } => {
                    super::clock::time_changed();
                    if woke {
                        super::weather::woke();
                    }
                    Ok(())
                }
                Event::Again => match self.tray.borrow().as_ref() {
                    Some(tray) => tray.add(),
                    None => Ok(()),
                },
                Event::Quit => {
                    self.quit();
                    Ok(())
                }
                Event::Alert => {
                    let shown = super::alert_watch::arrived(&|| self.ensure_ui())?;
                    // The weekly check's come the same way.
                    let health = super::health_weekly::arrived(&|| self.ensure_ui())?;
                    super::appearance::arrived();
                    super::microphone_page::arrived();
                    let update = super::updates::arrived(&|| self.ensure_ui())?;
                    super::general_updates::arrived();
                    super::aesthetics_advanced::arrived();
                    let said = super::toasts::arrived(&|| self.ensure_ui())?;
                    let capture = super::capture_host::arrived(&|| self.ensure_ui())?;
                    let muted = super::microphone_mute::arrived(&|| self.ensure_ui())?;
                    if shown || health || update || said || capture || muted {
                        self.shown();
                    }
                    Ok(())
                }
                Event::Hide => {
                    super::bar::given_back();
                    super::island::stop();
                    super::overlay::stop();
                    super::microphone_page::panicked();
                    super::clock_free::stop();
                    super::widgets_panel::close();
                    super::calibrate::close();
                    self.release();
                    Ok(())
                }
                Event::Shortcut(id) => {
                    if id == super::keys::SETTINGS {
                        return self.open_settings();
                    }
                    if super::microphone_mute::shortcut(id) {
                        return Ok(());
                    }
                    if super::capture_host::shortcut(id, &|| self.ensure_ui())? {
                        return Ok(());
                    }
                    if id == super::overlay::SHORTCUT {
                        super::overlay::shortcut();
                    } else if id == super::island::SHORTCUT {
                        super::island::shortcut();
                    } else if id == super::extras::SHORTCUT {
                        if super::extras::keep_on_top(&|| self.ensure_ui())? {
                            self.shown();
                        }
                    } else if id == super::widgets_panel::SHORTCUT {
                        // The panel opens with the UI, which it keeps
                        // while it is open.
                        if !super::widgets_panel::is_open() {
                            self.ensure_ui()?;
                        }
                        super::widgets_panel::toggle();
                        if !super::widgets_panel::is_open() {
                            self.closed();
                        }
                    }
                    Ok(())
                }
            }
        }

        /// The UI, made when first needed.
        fn ensure_ui(&self) -> Result<Rc<Ui>> {
            if let Some(ui) = self.ui() {
                return Ok(ui);
            }
            let ui = Ui::new()?;
            // One that comes again with each frame or each move of the
            // pointer is written once.
            let last = RefCell::new(String::new());
            ui.on_error(Box::new(move |e| {
                let text = e.to_string();
                if *last.borrow() != text {
                    crate::log::error("what is shown", e);
                    *last.borrow_mut() = text;
                }
            }));
            if let Some(dir) = vanta_core::paths::data_dir() {
                let mut s = vanta_core::settings::load_settings(&dir);
                if super::theme::let_go(&mut s) {
                    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
                        crate::log::error("themes", &e);
                    }
                }
                apply_typography(&ui, &s.ui_font, &s.digits)?;
                ui.set_accent(s.accent_now().map(|c| super::bar_parts::colour(c, 1.0)));
                ui.set_zoom(vanta_core::settings::interface_scale(s.interface_scale));
                ui.motion()
                    .force_reduced(vanta_core::settings::reduced_motion(&s.motion));
            }
            *self.ui.borrow_mut() = Some(Rc::clone(&ui));
            Self::follow_contrast(&ui)?;
            Ok(ui)
        }

        /// What shows is made again when a contrast theme comes or goes, or
        /// another follows it: every colour is another then.
        fn follow_contrast(ui: &Rc<Ui>) -> Result<()> {
            let seen = Cell::new(vanta_ui::tokens::system());
            let poster = ui.poster()?;
            ui.glass()?.watch(move || {
                let now = vanta_ui::tokens::system();
                if seen.replace(now) == now {
                    return;
                }
                poster.post(|| {
                    if let Some(app) = App::running() {
                        app.colour_again();
                    }
                });
            });
            Ok(())
        }

        /// The colours are others: what shows is built again in them.
        fn colour_again(&self) {
            super::bar::restyle();
            super::clock_free::stop_or_follow();
            super::island::rebuild();
            if let Err(e) = self.rebuild() {
                crate::log::error("contrast", &e);
            }
        }

        fn ensure_menu(self: &Rc<Self>) -> Result<Rc<TrayMenu>> {
            if let Some(menu) = self.menu() {
                self.shown();
                return Ok(menu);
            }
            let ui = self.ensure_ui()?;
            let weak = Rc::downgrade(self);
            let menu = Rc::new(TrayMenu::new(
                &ui,
                super::appearance::theme(),
                direction(),
                || super::menu::Says {
                    line: super::capture_host::doing(),
                    microphone: super::microphone_page::sign()
                        .map(|s| crate::i18n::tr(s).to_owned()),
                    muted: super::microphone_mute::muted(),
                },
                move |pick| {
                    if let Some(app) = weak.upgrade() {
                        match pick {
                            Pick::Open => {
                                if let Err(e) = app.open_settings() {
                                    crate::log::error("vanta", &e);
                                }
                            }
                            Pick::Microphone => {
                                use super::microphone_page::{PAGE, SWITCH};
                                if let Err(e) = app.show_option(SWITCH, PAGE) {
                                    crate::log::error("vanta", &e);
                                }
                            }
                            Pick::Mute(on) => super::microphone_mute::mute(Some(on)),
                            Pick::Quit => app.quit(),
                        }
                    }
                },
            )?);
            if let Some(m) = menu.menu() {
                let weak = Rc::downgrade(self);
                m.on_close(move || {
                    if let Some(app) = weak.upgrade() {
                        app.closed();
                    }
                });
            }
            *self.menu.borrow_mut() = Some(Rc::clone(&menu));
            self.shown();
            Ok(menu)
        }

        /// The person opened VANTA: the tour while it was not seen yet, then
        /// the settings window.
        fn open_by_hand(self: &Rc<Self>) -> Result<()> {
            if super::tour::is_due() {
                super::tour::open()
            } else {
                self.open_settings()
            }
        }

        /// Shows the settings window (made again when it was destroyed).
        pub fn open_settings(self: &Rc<Self>) -> Result<()> {
            let window = match self.settings() {
                Some(s) => s,
                None => {
                    let ui = self.ensure_ui()?;
                    let s = SettingsWindow::new(
                        &ui,
                        super::appearance::theme(),
                        direction(),
                        self.position.get(),
                        self.place.get(),
                        Rc::clone(&self.content),
                    )?;
                    let weak = Rc::downgrade(self);
                    s.window().on_close(move || {
                        if let Some(app) = weak.upgrade() {
                            app.hide_settings();
                        }
                        false
                    });
                    *self.settings.borrow_mut() = Some(s.clone());
                    s
                }
            };
            self.hidden_at.set(None);
            self.shown();
            window.window().show(true);
            super::conflicts::opened();
            super::changed::look();
            Ok(())
        }

        /// Closing the settings window hides it; it goes later. The bar's
        /// edit mode, whose Done button it holds, ends with it.
        pub fn hide_settings(&self) {
            super::bar::edit(false);
            if let Some(s) = self.settings() {
                if let Some(p) = s.window().position() {
                    self.position.set(Some(p));
                }
                self.place.set(s.place());
                s.window().hide();
                self.hidden_at.set(Some(Instant::now()));
                self.closed();
            }
        }

        /// Something showed: a release timer set before is void.
        fn shown(&self) {
            self.generation.set(self.generation.get() + 1);
        }

        /// With such a look worn, every app's icon follows Windows' mode
        /// (`07` P1.6): put on again when it changed, also while VANTA
        /// was not running.
        pub fn follow_icon_look(&self) {
            if !super::apps_looks::saved().look.follows_windows() {
                return;
            }
            match self.ensure_ui() {
                Ok(ui) => super::apps_looks::follow_mode(&ui),
                Err(e) => crate::log::error("app looks", &e),
            }
        }

        /// The clock over Windows' taskbar starts or ends as its setting and
        /// the bar's say (`04` S2).
        pub fn follow_clock(&self) {
            if super::clock_free::wanted() {
                match self.ensure_ui() {
                    Ok(ui) => super::clock_free::follow(&ui),
                    Err(e) => crate::log::error("clock", &e),
                }
            } else {
                super::clock_free::stop();
                self.closed();
            }
        }

        /// Something closed: in [`RELEASE_AFTER`] the settings window goes
        /// if it is still hidden, and the UI if nothing shows since.
        fn closed(&self) {
            let generation = self.generation.get() + 1;
            self.generation.set(generation);
            let Some(ui) = self.ui() else {
                return;
            };
            let after = self.release_after;
            let _ = ui.after(after, move || {
                if let Some(app) = APP.with(|a| a.borrow().clone()) {
                    app.expire(generation, after);
                }
            });
        }

        fn expire(&self, generation: u64, after: Duration) {
            let hidden = self.settings().is_some_and(|s| !s.window().visible());
            let rest = self
                .hidden_at
                .get()
                .and_then(|at| still_to_wait(at.elapsed(), after));
            if let (true, Some(rest), Some(ui)) = (hidden, rest, self.ui()) {
                // The timer came early (one may, by a tick of Windows'
                // clock): the rest is waited out.
                let _ = ui.after(rest, move || {
                    if let Some(app) = APP.with(|a| a.borrow().clone()) {
                        app.expire(generation, after);
                    }
                });
                return;
            }
            let hidden_long = self.hidden_at.get().is_some() && rest.is_none();
            if hidden_long && hidden {
                self.close_settings();
                self.hidden_at.set(None);
                window_gone(self.ui().as_deref());
                // Again once the compositor has let go of the window too.
                if let Some(ui) = self.ui() {
                    let _ = ui.after(GONE_AFTER, || {
                        if let Some(app) = APP.with(|a| a.borrow().clone()) {
                            give_back(app.ui().as_deref());
                        }
                    });
                }
            }
            let showing = self.settings().is_some()
                || self.menu().is_some_and(|m| m.is_open() || m.card_showing())
                || super::toasts::showing()
                || super::capture_signs::showing()
                || super::bar::holds_ui()
                || super::clock_free::holds_ui()
                || super::overlay::holds_ui()
                || super::island::on()
                || super::widgets_panel::is_open()
                || super::capture_panel::is_open()
                || super::capture_gallery::is_open()
                || super::capture_part::is_open()
                || super::calibrate::is_open()
                || super::tour::is_open();
            if generation == self.generation.get() && !showing {
                self.release_due.set(true);
            }
        }

        /// Lets the UI go, and all made with it; the VANTA bar keeps it.
        fn release(&self) {
            self.close_settings();
            super::toasts::let_go();
            super::capture_signs::let_go();
            super::capture_panel::close();
            super::capture_gallery::close();
            super::tour::close();
            super::clean_desktop::let_go();
            super::microphone_page::let_go();
            self.menu.borrow_mut().take();
            let held = super::bar::holds_ui()
                || super::overlay::holds_ui()
                || super::island::on()
                || super::clock_free::holds_ui();
            if !held {
                let ui = self.ui.borrow_mut().take();
                drop(ui);
                give_back(None);
            }
        }

        /// The settings window goes, and what only it needs. Nothing is
        /// held while Windows takes it.
        fn close_settings(&self) {
            let gone = self.settings.borrow_mut().take();
            if let Some(s) = gone {
                s.window().close();
                super::desktop::let_go();
            }
        }

        /// Watches the readings for alerts as the settings say (`07` P6):
        /// their alerts come back through the icon's window.
        pub fn follow_alerts(&self) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                super::alert_watch::follow(tray.alerter());
            }
        }

        /// Reads the wallpaper's colour again when the accent is taken
        /// from it and it is another now (`07` P8).
        pub fn follow_wallpaper(&self) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                super::appearance::follow_wallpaper(tray.alerter());
            }
        }

        /// What shows follows the theme chosen or Windows' (`07` P8).
        pub fn follow_theme(&self) -> Result<()> {
            self.restyle()
        }

        /// Waits for the weekly health check while it is on (`07` P7).
        pub fn follow_weekly_check(&self) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                super::health_weekly::follow(tray.alerter());
            }
        }

        /// Looks for updates once a day while it is on (`07` P8).
        pub fn follow_updates(&self) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                super::updates::follow(tray.alerter());
            }
        }

        /// Tells this thread, from any, that something came
        /// ([`Event::Alert`]).
        pub fn alerter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
            let tray = self.tray.borrow();
            Some(Box::new(tray.as_ref()?.alerter()))
        }

        /// Shows General's Updates, in the settings window.
        pub fn show_updates(self: &Rc<Self>) -> Result<()> {
            self.show_option("Updates", "General")
        }

        /// Shows option `name` of `page` (English), in the settings window.
        pub fn show_option(self: &Rc<Self>, name: &str, page: &str) -> Result<()> {
            self.open_settings()?;
            let Some(s) = self.settings() else {
                return Ok(());
            };
            match s.option(name, page) {
                Some(i) => s.jump(i),
                None => Ok(()),
            }
        }

        /// The last toast went: the UI may go when nothing else shows.
        pub fn toasts_gone(&self) {
            self.closed();
        }

        /// The UI, for a window that opens now.
        pub(super) fn for_a_window(&self) -> Result<Rc<Ui>> {
            self.shown();
            self.ensure_ui()
        }

        /// A window of its own closed (the gallery, the capture panel).
        pub(super) fn gone(&self) {
            self.closed();
        }

        /// Turns the performance overlay on or off (`04` S5) and saves it.
        pub fn set_overlay(self: &Rc<Self>, on: bool) -> Result<()> {
            if let Some(dir) = vanta_core::paths::data_dir() {
                let mut s = vanta_core::settings::load_settings(&dir);
                if s.overlay_enabled != on {
                    s.overlay_enabled = on;
                    vanta_core::settings::persist_settings(&dir, &s).map_err(|e| {
                        windows::core::Error::new(
                            windows::Win32::Foundation::E_FAIL,
                            format!("saving the overlay: {e}"),
                        )
                    })?;
                }
            }
            self.follow_overlay();
            super::conflicts::changed();
            Ok(())
        }

        /// Shows the overlay and the island as the settings say (read
        /// again), or takes them away.
        pub fn follow_overlay(&self) {
            let (overlay, island) = (super::overlay::wanted(), super::island::wanted());
            if overlay || island {
                match self.ensure_ui() {
                    Ok(ui) => {
                        // The island first: the overlay's readings may sit
                        // in it.
                        super::island::follow(&ui);
                        if overlay {
                            super::overlay::follow(&ui);
                        }
                    }
                    Err(e) => crate::log::error("overlay", &e),
                }
            }
            if !island {
                super::island::stop();
            }
            if !overlay {
                super::overlay::stop();
            }
            if !overlay || !island {
                self.closed();
            }
            super::overlay_page::shown_again();
            super::island_page::shown_again();
        }

        /// Holds the shortcuts VANTA's surfaces answer, as the settings
        /// say (the overlay's: on or off, and shown for a moment over a
        /// game that holds the pointer).
        pub fn hold_shortcuts(&self) {
            let Some(dir) = vanta_core::paths::data_dir() else {
                return;
            };
            let s = vanta_core::settings::load_settings(&dir);
            // What another program holds is said once all of them were tried
            // ([`super::keys::tell`]).
            self.hold(super::overlay::SHORTCUT, s.shortcuts.overlay);
            self.hold(super::keys::SETTINGS, s.shortcuts.settings);
            self.hold(super::extras::SHORTCUT, s.shortcuts.pin_on_top);
            for (action, id, _) in super::capture_host::KEYS {
                self.hold(id, s.shortcuts.get(action));
            }
            for (action, id) in super::microphone_mute::KEYS {
                self.hold(id, s.shortcuts.get(action));
            }
            drop(s);
            super::widgets_panel::hold();
        }

        /// Holds the shortcut `chord` as `id` (none: lets it go); false
        /// when another program holds it.
        pub fn hold(&self, id: i32, chord: Option<vanta_core::shortcut::Shortcut>) -> bool {
            let held = self
                .tray
                .borrow()
                .as_ref()
                .is_none_or(|tray| tray.hold(id, chord));
            let mut refused = self.refused.borrow_mut();
            if held {
                refused.remove(&id);
            } else {
                refused.insert(id);
            }
            held
        }

        /// Whether `chord` is free for VANTA (no other program holds it).
        pub fn free(&self, chord: vanta_core::shortcut::Shortcut) -> bool {
            self.tray
                .borrow()
                .as_ref()
                .is_none_or(|tray| tray.free(chord))
        }

        /// Whether Windows refused the shortcut `id` when last held.
        pub fn refused(&self, id: i32) -> bool {
            self.refused.borrow().contains(&id)
        }

        /// The tray's icon shows the microphone muted, or not (`04` S4).
        pub fn set_mic_badge(&self, muted: bool) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                if let Err(e) = tray.set_muted(muted) {
                    crate::log::error("tray", &e);
                }
            }
        }

        /// The tray's icon shows that Windows leaves VANTA out of the
        /// microphone's sound, or not (`06` M1).
        pub fn set_raw_badge(&self, raw: bool) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                if let Err(e) = tray.set_raw(raw) {
                    crate::log::error("tray", &e);
                }
            }
        }

        /// The tray's icon shows that a recording runs, or not (`05` C6).
        pub fn set_recording_badge(&self, records: bool) {
            if let Some(tray) = self.tray.borrow().as_ref() {
                if let Err(e) = tray.set_recording(records) {
                    crate::log::error("tray", &e);
                }
            }
        }

        /// Turns the VANTA bar on or off (`04` S1.1) and saves it.
        pub fn set_bar(self: &Rc<Self>, on: bool) -> Result<()> {
            if let Some(dir) = vanta_core::paths::data_dir() {
                let mut s = vanta_core::settings::load_settings(&dir);
                if s.vanta_bar != on {
                    s.vanta_bar = on;
                    vanta_core::settings::persist_settings(&dir, &s).map_err(|e| {
                        windows::core::Error::new(
                            windows::Win32::Foundation::E_FAIL,
                            format!("saving the VANTA bar: {e}"),
                        )
                    })?;
                }
            }
            let shown = self.show_bar(on);
            super::conflicts::changed();
            shown
        }

        /// Shows the VANTA bar or takes it away, the setting as it is.
        fn show_bar(self: &Rc<Self>, on: bool) -> Result<()> {
            let ui = self.ensure_ui()?;
            let weak = Rc::downgrade(self);
            super::bar::on_settle(move || {
                // With the bar gone the UI may go.
                if let Some(app) = weak.upgrade() {
                    app.closed();
                }
            });
            super::bar::set(&ui, on);
            self.follow_clock();
            if !on {
                self.closed();
            }
            Ok(())
        }

        /// The icon and what shows follow Windows' colours.
        fn restyle(&self) -> Result<()> {
            if let Some(tray) = self.tray.borrow().as_ref() {
                tray.restyle()?;
            }
            let (theme, direction) = (super::appearance::theme(), direction());
            if let Some(menu) = self.menu() {
                if menu.view().theme() != theme {
                    menu.restyle(theme, direction)?;
                }
            }
            if let Some(s) = self.settings() {
                if s.view().theme() != theme {
                    s.restyle(theme, direction)?;
                }
            }
            super::tour::restyle(theme, false)?;
            super::capture_gallery::restyle(theme, false)
        }

        /// Changes the UI's language to `choice` (`"auto"`, `"ar"` or
        /// `"en"`) while it runs: saved in the settings, then everything
        /// shown is built again in it, without a restart: its words, its
        /// direction and its text's locale (so its fonts and digits). The
        /// settings window stays the same window, on its page, its sidebar as
        /// it was.
        pub fn set_language(&self, choice: &str) -> Result<()> {
            if let Some(dir) = vanta_core::paths::data_dir() {
                let mut s = vanta_core::settings::load_settings(&dir);
                if s.language != choice {
                    s.language = choice.to_owned();
                    vanta_core::settings::persist_settings(&dir, &s).map_err(|e| {
                        windows::core::Error::new(
                            windows::Win32::Foundation::E_FAIL,
                            format!("saving the language: {e}"),
                        )
                    })?;
                }
            }
            crate::i18n::set_language(choice);
            self.outside_again();
            self.rebuild()
        }

        /// What shows outside VANTA's windows follows the language or the
        /// font too: the bars, the clock over Windows' taskbar, the overlay
        /// and the island.
        fn outside_again(&self) {
            super::bar::restyle();
            super::clock_free::stop_or_follow();
            super::island::rebuild();
            super::overlay::again();
        }

        /// Sets the UI's font and digits as the settings keep them
        /// ([`super::typography`]), saves them, and builds what shows
        /// again in them.
        pub fn set_typography(&self, font: &str, digits: &str) -> Result<()> {
            if let Some(dir) = vanta_core::paths::data_dir() {
                let mut s = vanta_core::settings::load_settings(&dir);
                if s.ui_font != font || s.digits != digits {
                    s.ui_font = font.to_owned();
                    s.digits = digits.to_owned();
                    vanta_core::settings::persist_settings(&dir, &s).map_err(|e| {
                        windows::core::Error::new(
                            windows::Win32::Foundation::E_FAIL,
                            format!("saving the typography: {e}"),
                        )
                    })?;
                }
            }
            match self.ui() {
                Some(ui) if apply_typography(&ui, font, digits)? => {
                    self.outside_again();
                    self.rebuild()
                }
                _ => Ok(()),
            }
        }

        /// The UI's accent from now on (`04` S7: a kit's): what shows is
        /// built again in it.
        pub fn set_accent(&self, accent: Option<vanta_core::bar_look::Rgb>) -> Result<()> {
            let Some(ui) = self.ui() else {
                return Ok(());
            };
            let colour = accent.map(|c| super::bar_parts::colour(c, 1.0));
            if ui.accent() == colour.unwrap_or(vanta_ui::tokens::ACCENT_DEFAULT) {
                return Ok(());
            }
            ui.set_accent(colour);
            super::bar::restyle();
            super::clock_free::restyle();
            super::island::rebuild();
            self.rebuild()
        }

        /// What shows, built again: in the UI's language and typography now
        /// (and a kit taken from a file shows its card, `04` S7).
        pub fn rebuild(&self) -> Result<()> {
            let (theme, direction) = (super::appearance::theme(), direction());
            if let Some(menu) = self.menu() {
                menu.restyle(theme, direction)?;
            }
            if let Some(s) = self.settings() {
                s.restyle(theme, direction)?;
            }
            super::tour::restyle(theme, true)?;
            super::capture_gallery::restyle(theme, true)
        }

        /// Where the settings window opens when it is made next (physical
        /// pixels; the tests open it off every screen).
        pub fn set_settings_position(&self, at: (i32, i32)) {
            self.position.set(Some(at));
        }

        pub fn quit(&self) {
            self.quitting.set(true);
            // The icon goes at once: Windows may end the process soon.
            if let Some(tray) = self.tray.borrow().as_ref() {
                tray.remove();
            }
        }

        /// Quits, and VANTA starts again once this one has ended. While its
        /// window is in front, the next one's may come in front: with this
        /// one gone, Windows would only flash its taskbar button.
        pub fn restart(&self) {
            // SAFETY: a plain call.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            self.again.set(true);
            self.quit();
        }

        /// Quits, and this program starts with `args` in its place (the
        /// self-test).
        pub fn leave_for(&self, args: &[String]) {
            *self.next.borrow_mut() = args.to_vec();
            self.restart();
        }

        /// Takes everything away, the icon last; Windows' taskbar comes
        /// back first.
        pub fn end(&self) {
            // Every app window gets Windows' own look back.
            crate::window_look::leave();
            // File Explorer's and Settings' looks go with VANTA.
            crate::shell_mods::leave_explorer();
            super::widgets_panel::close();
            // A calibration not finished puts the screen back, which a
            // screen on a slow line takes a moment to hear.
            super::calibrate::close();
            crate::calibration_device::settle(Duration::from_secs(2));
            super::bar::end();
            super::clock_free::stop();
            super::island::stop();
            super::overlay::stop();
            super::extras::end();
            super::alert_watch::stop();
            super::health_weekly::stop();
            super::updates::stop();
            crate::widgets::watch::leave();
            self.release();
            // Nothing of VANTA shows any more: what is recorded is made
            // whole now.
            super::capture_host::stop();
            self.tray.borrow_mut().take();
            APP.with(|a| a.borrow_mut().take());
        }
    }

    /// Waits up to `limit` for this thread's messages and handles them; false
    /// on `WM_QUIT`.
    fn wait_for_messages(limit: Duration) -> bool {
        let wait = u32::try_from(limit.as_millis()).unwrap_or(INFINITE - 1);
        // SAFETY: no handles; `msg` is a valid out slot; the messages are
        // this thread's.
        unsafe {
            MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }

    /// Windows' mode for apps, or its contrast theme's.
    pub fn windows_theme() -> Theme {
        if let Some(theme) = vanta_ui::glass::contrast_theme() {
            return theme;
        }
        let light = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
            .is_ok_and(|v| v != 0);
        if light {
            Theme::Light
        } else {
            Theme::Dark
        }
    }

    /// The UI's direction: right to left in Arabic.
    pub fn direction() -> Direction {
        if is_arabic() {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};
    use std::rc::Rc;
    use std::time::Duration;

    use vanta_ui::glass::{Backdrop, Kind, Material, Plate};
    use vanta_ui::surface::Paint;
    use vanta_ui::tokens::Theme;
    use vanta_ui::Ui;
    use windows::core::Interface;
    use windows::Foundation::Size;

    use super::run::{give_back, still_to_wait, window_gone};

    /// What the bar drew while the settings window was there lay among its
    /// drawings, and the textures they shared stayed.
    #[test]
    fn what_stays_after_a_window_lies_together() {
        let ui = Ui::new().unwrap();
        // The context each of those that stay was painted with last: the
        // compositor has one for each texture.
        let with: Rc<RefCell<HashMap<usize, usize>>> = Rc::default();
        let draw = |stays: Option<usize>| {
            let with = Rc::clone(&with);
            let size = Size {
                Width: 200.0,
                Height: 24.0,
            };
            let paint: Paint = Box::new(move |dc, _| {
                if let Some(n) = stays {
                    with.borrow_mut().insert(n, dc.as_raw() as usize);
                }
                Ok(())
            });
            ui.surfaces().create(size, 1.25, paint).unwrap()
        };
        let textures = || with.borrow().values().collect::<HashSet<_>>().len();
        let (mut bar, mut window) = (Vec::new(), Vec::new());
        for n in 0..4 {
            bar.push(draw(Some(n)));
            window.extend((0..150).map(|_| draw(None)));
        }
        assert!(textures() > 1, "all in one from the start");
        drop(window);
        window_gone(Some(&ui));
        assert_eq!(textures(), 1);
        assert_eq!(ui.surfaces().live(), bar.len());
    }

    /// The glass kept what every plate that went had been drawn with.
    #[test]
    fn giving_memory_back_lets_go_of_the_glass_that_went() {
        let ui = Ui::new().unwrap();
        let plate = |radius: f32| {
            let (material, theme) = (Material::new(Kind::Frosted), Theme::Dark);
            let p = Plate::new(&ui, material, Backdrop::Window, radius, theme, 1.0).unwrap();
            p.set_size(&ui, 200.0, 100.0).unwrap();
            p
        };
        let still = plate(8.0);
        // Not what it was drawn with before it had a size.
        give_back(Some(&ui));
        let its = ui.surfaces().live();
        for radius in [10.0, 12.5, 15.0] {
            drop(plate(radius));
        }
        assert!(ui.surfaces().live() >= its + 6, "{its} and what went");
        give_back(Some(&ui));
        assert_eq!(ui.surfaces().live(), its);
        // What is there is drawn with what it had.
        let made = ui.glass().unwrap().brushes_made();
        still.show_frame(&ui, false).unwrap();
        still.show_frame(&ui, true).unwrap();
        assert_eq!(ui.glass().unwrap().brushes_made(), made);
        assert_eq!(ui.surfaces().live(), its);
    }

    #[test]
    fn a_timer_that_comes_early_waits_out_the_rest() {
        let ms = Duration::from_millis;
        // A timer of 400 ms came 13 ms early (seen here): 13 ms more.
        assert_eq!(still_to_wait(ms(387), ms(400)), Some(ms(13)));
        // On time, late, or within 5 ms: nothing more.
        assert_eq!(still_to_wait(ms(400), ms(400)), None);
        assert_eq!(still_to_wait(ms(900), ms(400)), None);
        assert_eq!(still_to_wait(ms(396), ms(400)), None);
    }
}
