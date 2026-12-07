//! The app-wide settings — start-up, the overlay's placement and look, the
//! video background, notifications and the global shortcuts — drawn as
//! pages of the app's window (`control::show`). Every change applies and is
//! saved at once (`apply_live`). Built from `ui_kit`: columns of grouped
//! rows.

use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use crate::windows::control;
use crate::windows::ui_kit;
use crate::windows::OpenRequests;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tzt_core::control::Severity;
use tzt_core::settings::{self, ProfileLook};
use tzt_core::shortcut::{self, Action, Mods, Rejected, Shortcut, Shortcuts};
use tzt_core::{autostart, debug, microphone};

const LOG_RETENTION_OPTIONS: &[(u32, &str)] = &[
    (1, "1 day"),
    (3, "3 days"),
    (7, "7 days"),
    (14, "14 days"),
    (30, "30 days"),
    (60, "60 days"),
    (90, "90 days"),
];

// ── State ─────────────────────────────────────────────────────────────────────

/// The pages of the Settings window — what applies to the whole app. What a
/// profile holds (accent colour, panels, overlay content, alert thresholds)
/// is in the Control Center.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    General,
    Overlay,
    Background,
    Notifications,
    Shortcuts,
    Capture,
    Tweaks,
    Aesthetics,
}

impl Page {
    /// The app window's page that shows this one.
    pub fn in_app(self) -> control::Page {
        match self {
            Page::General => control::Page::General,
            Page::Overlay => control::Page::Overlay,
            Page::Background => control::Page::Desktop,
            Page::Notifications => control::Page::Alerts,
            Page::Shortcuts => control::Page::Shortcuts,
            Page::Capture => control::Page::Capture,
            Page::Tweaks => control::Page::Tweaks,
            Page::Aesthetics => control::Page::Aesthetics,
        }
    }
}

pub struct SettingsWindow {
    pub draft: settings::Settings,
    pub original: settings::Settings,
    last_preview: settings::Settings,
    pub page: Page,
    pub error: Option<String>,
    /// When click-through (applied at once) last changed — the footer
    /// confirms it for a moment.
    saved_at: Option<std::time::Instant>,
    /// Detected GPU adapter names for the Display page's GPU selector.
    gpu_names: Vec<String>,
    /// Windows' microphones for the General page's selector (#425), read
    /// when the dialog opens.
    microphones: Vec<microphone::Device>,
    /// The chosen microphone's level and live meter (#427).
    mic: MicPanel,
    /// The shortcut waiting for its new keys (#569); the app's own
    /// shortcuts are held off meanwhile (`hotkey::set_paused`).
    capture: Option<Action>,
    /// Why the last keys or choice for a shortcut weren't taken.
    shortcut_note: Option<(Action, String)>,
    /// The Open dialog for the background video, while it is open.
    video_pick: Option<std::sync::mpsc::Receiver<Option<String>>>,
    /// When the settings last changed, until they are written to disk.
    changed_at: Option<std::time::Instant>,
}

/// The General page's microphone level and meter (#427), for one device —
/// rebuilt when the device choice changes. The level is Windows' own input
/// level, so it applies at once rather than with Save; the meter opens its
/// stream only while drawn (`microphone::Meter`).
struct MicPanel {
    device: Option<String>,
    level: Option<f64>,
    meter: microphone::Meter,
}

impl MicPanel {
    fn for_device(device: Option<String>) -> Self {
        Self {
            level: microphone::level(device.as_deref()).map(f64::from),
            meter: microphone::Meter::new(device.clone()),
            device,
        }
    }
}

impl SettingsWindow {
    pub fn from_settings(s: &settings::Settings, gpu_names: Vec<String>) -> Self {
        let mut draft = s.clone();
        draft.autostart_enabled = autostart::is_run_key_present();
        Self {
            original: draft.clone(),
            last_preview: draft.clone(),
            draft,
            page: Page::default(),
            error: None,
            saved_at: None,
            gpu_names,
            microphones: microphone::list(),
            mic: MicPanel::for_device(s.microphone_device.clone()),
            capture: None,
            shortcut_note: None,
            video_pick: None,
            changed_at: None,
        }
    }

    /// Supplies the GPU list once background adapter detection finishes
    /// (it may still be running when the dialog is first created).
    pub fn set_gpu_names(&mut self, names: Vec<String>) {
        self.gpu_names = names;
    }
}

/// What this dialog doesn't edit, taken from the live settings whenever it
/// writes its draft back: the profile's look (edited in the Control Center,
/// switched with the profile, toggled from the tray or the hotkey) and
/// click-through (applied at once by its own switch, the tray or the
/// hotkey). A draft from when the dialog opened must not undo those.
fn carry_live(dst: &mut settings::Settings, live: &settings::Settings) {
    dst.overlay_click_through = live.overlay_click_through;
    // The overlay's switch (Alt+E, the tray) and the GPU (the tray).
    dst.overlay_enabled = live.overlay_enabled;
    dst.preferred_gpu = live.preferred_gpu.clone();
    ProfileLook::capture(live).apply_to(dst);
    dst.profile_looks = live.profile_looks.clone();
    dst.look_profile = live.look_profile.clone();
    dst.desktop_background_before = live.desktop_background_before.clone();
    dst.wallpaper_engine_before = live.wallpaper_engine_before.clone();
    // A running game's profile keeps what it switched.
    tzt_core::game_profiles::carry_active(dst, live);
}

/// The draft as the app should run it now, keeping what other places
/// change while the window is open (`carry_live`).
fn live_preview(draft: &settings::Settings, live: &settings::Settings) -> settings::Settings {
    let mut s = draft.clone();
    carry_live(&mut s, live);
    s
}

// ── Pages and live apply ──────────────────────────────────────────────────────

/// Draws one app-wide page from the settings being edited.
#[allow(clippy::too_many_arguments)]
pub fn page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    page: Page,
    st: &mut SettingsWindow,
    saved: &Arc<Mutex<settings::Settings>>,
    reload: &Arc<AtomicBool>,
    dir: &Path,
    dcomp_available: bool,
    requests: &OpenRequests,
) {
    let microphones = st.microphones.clone();
    let SettingsWindow {
        draft,
        saved_at,
        mic,
        capture,
        shortcut_note,
        video_pick,
        last_preview,
        original,
        ..
    } = st;
    match page {
        Page::General => {
            general_page(ui, dc, draft, &microphones, mic, saved_at);
            crate::windows::backup_ui::group(ui, dc);
            crate::windows::changes_ui::group(ui, dc, dir);
            if reset_group(ui, dc, dir) {
                for s in [&mut *draft, &mut *last_preview, &mut *original] {
                    crate::system_reset::reset_settings(s);
                }
                let mut live = saved.lock_safe();
                crate::system_reset::reset_settings(&mut live);
                let _ = settings::persist_settings(dir, &live);
            }
        }
        Page::Overlay => {
            overlay_page(ui, dc, draft, saved, reload, dir, dcomp_available, saved_at);
            let now = live_preview(draft, &saved.lock_safe());
            crate::windows::games_ui::group(ui, dc, draft, &now);
        }
        Page::Background => background_page(ui, dc, draft, video_pick),
        Page::Notifications => notifications_page(ui, dc, draft, requests),
        Page::Shortcuts => shortcuts_page(ui, dc, &mut draft.shortcuts, capture, shortcut_note),
        Page::Capture => crate::windows::capture_page::page(ui, dc, draft),
        Page::Tweaks => crate::windows::tweaks_page::page(ui, dc, draft, dir),
        Page::Aesthetics => crate::windows::aesthetics_page::page(ui, dc, draft),
    }
}

/// How long settings wait after the last change before they are written to
/// disk (a slider being dragged changes them every frame).
const SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// Runs after the app window's page: pushes a changed draft to the app at
/// once and writes it to disk shortly after; registers or removes the
/// start-with-Windows entry when that switch changes. `on_shortcuts`: the
/// Shortcuts page is showing (a shortcut waits for its keys only there).
pub fn apply_live(
    ctx: &egui::Context,
    main_ctx: &egui::Context,
    state: &Arc<Mutex<SettingsWindow>>,
    saved: &Arc<Mutex<settings::Settings>>,
    reload: &Arc<AtomicBool>,
    dir: &Path,
    on_shortcuts: bool,
) {
    let mut st = state.lock_safe();
    if !on_shortcuts {
        st.capture = None;
    }
    // A chord VANTA holds would fire instead of reaching the capture.
    #[cfg(windows)]
    crate::hotkey::set_paused(st.capture.is_some());

    if st.draft != st.last_preview {
        if st.draft.autostart_enabled != st.last_preview.autostart_enabled {
            let result = if st.draft.autostart_enabled {
                autostart::register_autostart()
            } else {
                autostart::unregister_autostart()
            };
            if let Err(e) = result {
                debug::append_debug_log(dir, &format!("settings: start with Windows: {e}"));
                st.error = Some(e);
            }
        }
        st.last_preview = st.draft.clone();
        let live = live_preview(&st.draft, &saved.lock_safe());
        *saved.lock_safe() = live;
        // Live before it is written: whoever follows the settings hears now.
        settings::changed();
        reload.store(true, Ordering::Relaxed);
        st.changed_at = Some(std::time::Instant::now());
        main_ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    if let Some(at) = st.changed_at {
        if at.elapsed() >= SAVE_AFTER {
            st.changed_at = None;
            persist(dir, &mut st, &saved.lock_safe());
        } else {
            ctx.request_repaint_after(SAVE_AFTER);
        }
    }
}

/// Turns the instant replay on or off from outside the window (the capture
/// panel): in the running settings, the window's draft and on disk.
pub fn set_capture_replay(
    state: &Arc<Mutex<SettingsWindow>>,
    saved: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
    on: bool,
) {
    let mut st = state.lock_safe();
    st.draft.capture_replay = on;
    st.last_preview.capture_replay = on;
    st.original.capture_replay = on;
    let mut live = saved.lock_safe();
    live.capture_replay = on;
    persist(dir, &mut st, &live);
}

/// Changes a setting from outside the window (the capture panel): in the
/// running settings, the window's draft and, with `write`, on disk (a
/// slider writes once, when it is let go).
pub fn update_live(
    state: &Arc<Mutex<SettingsWindow>>,
    saved: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
    write: bool,
    change: impl Fn(&mut settings::Settings),
) {
    let mut st = state.lock_safe();
    change(&mut st.draft);
    change(&mut st.last_preview);
    change(&mut st.original);
    let mut live = saved.lock_safe();
    change(&mut live);
    if write {
        persist(dir, &mut st, &live);
    } else {
        settings::changed();
    }
}

/// Turns the microphone in recordings on or off from the capture panel.
pub fn set_capture_mic(
    state: &Arc<Mutex<SettingsWindow>>,
    saved: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
    on: bool,
) {
    let mut st = state.lock_safe();
    st.draft.capture_mic = on;
    st.last_preview.capture_mic = on;
    st.original.capture_mic = on;
    let mut live = saved.lock_safe();
    live.capture_mic = on;
    persist(dir, &mut st, &live);
}

/// The window closed: writes a change still waiting, and stops waiting for
/// shortcut keys.
pub fn close_live(
    state: &Arc<Mutex<SettingsWindow>>,
    saved: &Arc<Mutex<settings::Settings>>,
    dir: &Path,
) {
    let mut st = state.lock_safe();
    st.capture = None;
    #[cfg(windows)]
    crate::hotkey::set_paused(false);
    if st.changed_at.take().is_some() {
        persist(dir, &mut st, &saved.lock_safe());
    }
}

fn persist(dir: &Path, st: &mut SettingsWindow, live: &settings::Settings) {
    match settings::persist_settings(dir, live) {
        Ok(()) => st.error = None,
        Err(e) => {
            let msg = format!("Save failed: {e}");
            debug::append_debug_log(dir, &format!("settings: {msg}"));
            st.error = Some(msg);
        }
    }
}

/// Starts the settings over from what the app runs now — each time the
/// window opens, so nothing stale is pushed back.
pub fn refresh(state: &Arc<Mutex<SettingsWindow>>, saved: &Arc<Mutex<settings::Settings>>) {
    let mut st = state.lock_safe();
    if st.changed_at.is_some() {
        return;
    }
    let mut draft = saved.lock_safe().clone();
    draft.autostart_enabled = autostart::is_run_key_present();
    st.draft = draft.clone();
    st.last_preview = draft.clone();
    st.original = draft;
}

// ── General ───────────────────────────────────────────────────────────────────

/// The reset of everything VANTA changed: asked twice, then done. True on
/// the frame the settings part should be reset too.
fn reset_group(ui: &mut egui::Ui, dc: &DialogColors, dir: &Path) -> bool {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0 idle, 1 asking, 2 working, 3 done, 4 done with problems.
    static STATE: AtomicU8 = AtomicU8::new(0);
    static PROBLEMS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut go = false;
    ui_kit::group(
        ui,
        dc,
        Some("Reset"),
        Some("What VANTA changes in Windows stays when VANTA is closed or removed. This puts all of it back: every tweak, the taskbar and the colours, the background and the filters."),
        |g| {
            g.row("Reset everything VANTA changed", None, |ui| {
                match STATE.load(Ordering::Relaxed) {
                    0 | 3 | 4 => {
                        if theme::dialog_btn_secondary(ui, tr("Reset everything"), dc).clicked() {
                            STATE.store(1, Ordering::Relaxed);
                        }
                    }
                    1 => {
                        if theme::dialog_btn_primary(ui, tr("Yes, reset")).clicked() {
                            STATE.store(2, Ordering::Relaxed);
                            go = true;
                            let dir = dir.to_path_buf();
                            std::thread::spawn(move || {
                                let r = crate::system_reset::reset_windows(&dir);
                                if r.restart_explorer {
                                    tzt_core::tweaks::restart_explorer();
                                }
                                let bad = !r.failed.is_empty();
                                *PROBLEMS.lock_safe() = r.failed;
                                STATE.store(if bad { 4 } else { 3 }, Ordering::Relaxed);
                            });
                        }
                        if theme::dialog_btn_secondary(ui, tr("Cancel"), dc).clicked() {
                            STATE.store(0, Ordering::Relaxed);
                        }
                    }
                    _ => {
                        ui.spinner();
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    }
                }
            });
        },
    );
    match STATE.load(Ordering::Relaxed) {
        1 => {
            ui.label(
                egui::RichText::new(tr(
                    "Everything goes back to how Windows was before VANTA. Sure?",
                ))
                .size(12.0)
                .color(egui::Color32::from_rgb(255, 159, 10)),
            );
        }
        3 => {
            ui.label(
                egui::RichText::new(tr("Done — Windows is back to how it was."))
                    .size(12.0)
                    .color(egui::Color32::from_rgb(52, 199, 89)),
            );
        }
        4 => {
            for p in PROBLEMS.lock_safe().iter() {
                ui.label(
                    egui::RichText::new(p)
                        .size(11.5)
                        .color(egui::Color32::from_rgb(255, 99, 88)),
                );
            }
        }
        _ => {}
    }
    go
}

fn general_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    microphones: &[microphone::Device],
    mic: &mut MicPanel,
    saved_at: &mut Option<std::time::Instant>,
) {
    #[cfg(debug_assertions)]
    if std::env::var_os("TZT_RIG_GALLERY").is_some() {
        ui_kit::gallery(ui, dc);
        return;
    }
    ui_kit::page_header(
        ui,
        dc,
        "General",
        "Start-up, updates, the header, the microphone and recordings.",
    );
    ui_kit::group(ui, dc, None, None, |g| {
        g.row(
            "Start with Windows",
            Some("VANTA opens when you sign in"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.autostart_enabled);
            },
        );
        g.row(
            "Welcome tour",
            Some("The few screens shown the first time VANTA opened"),
            |ui| {
                if theme::dialog_btn_secondary(ui, tr("Show again"), dc).clicked() {
                    crate::windows::tour::open();
                }
            },
        );
        g.row(
            "CPU temperature",
            Some("Read through the PawnIO driver. Off: VANTA never touches the driver and the temperature stays empty. Power comes from Windows itself where the PC measures it"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.cpu_driver);
            },
        );
        g.row("Language", Some("The language of the whole app"), |ui| {
            let label = |code: &str| {
                if code == "en" {
                    "English"
                } else {
                    "العربية"
                }
            };
            ui_kit::dropdown(ui, "language", label(&draft.language), |ui| {
                for code in ["ar", "en"] {
                    if ui
                        .selectable_label(draft.language == code, label(code))
                        .clicked()
                    {
                        draft.language = code.to_owned();
                    }
                }
            });
        });
        g.row(
            "Font",
            Some("Thmanyah is used when it is installed on this PC"),
            |ui| {
                let label = |font: &str| match font {
                    "segoeui" => "Segoe UI",
                    "tahoma" => "Tahoma",
                    _ => "Thmanyah",
                };
                ui_kit::dropdown(ui, "ui_font", label(&draft.ui_font), |ui| {
                    for font in ["", "segoeui", "tahoma"] {
                        if ui
                            .selectable_label(draft.ui_font == font, label(font))
                            .clicked()
                        {
                            draft.ui_font = font.to_owned();
                        }
                    }
                });
            },
        );
        g.row(
            "Appearance",
            Some("Automatic follows Windows' light or dark mode"),
            |ui| {
                let mut chosen = match draft.appearance.as_str() {
                    "light" => "light",
                    "dark" => "dark",
                    _ => "auto",
                };
                ui_kit::segmented(
                    ui,
                    dc,
                    &mut chosen,
                    &[("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")],
                );
                if draft.appearance != chosen {
                    draft.appearance = chosen.to_owned();
                }
            },
        );
        g.row(
            "Interface size",
            Some("How large VANTA's windows and panels are drawn; the overlay keeps its own size"),
            |ui| {
                const SIZES: [f64; 5] = [0.85, 0.92, 1.0, 1.15, 1.3];
                let label = |v: f64| format!("{:.0} %", v * 100.0);
                let now = SIZES
                    .iter()
                    .copied()
                    .min_by(|a, b| {
                        (a - draft.interface_scale)
                            .abs()
                            .total_cmp(&(b - draft.interface_scale).abs())
                    })
                    .unwrap_or(1.0);
                ui_kit::dropdown(ui, "interface_scale", label(now), |ui| {
                    for v in SIZES {
                        if ui.selectable_label(now == v, label(v)).clicked() {
                            draft.interface_scale = v;
                        }
                    }
                });
            },
        );
        g.row(
            "Updates",
            Some("Release candidates come before a release, for testing it — they can have bugs"),
            |ui| {
                use settings::UpdateChannel;
                let label = |c: UpdateChannel| match c {
                    UpdateChannel::Stable => "Releases",
                    UpdateChannel::ReleaseCandidates => "Release candidates too",
                };
                ui_kit::dropdown(ui, "update_channel", label(draft.update_channel), |ui| {
                    for c in [UpdateChannel::Stable, UpdateChannel::ReleaseCandidates] {
                        if ui
                            .selectable_label(draft.update_channel == c, label(c))
                            .clicked()
                        {
                            draft.update_channel = c;
                        }
                    }
                });
            },
        );
        g.row(
            "Model name",
            Some("Shown in the header panel; empty uses the detected model"),
            |ui| {
                ui.add_sized(
                    [ui_kit::CONTROL_W, ui_kit::CONTROL_H],
                    egui::TextEdit::singleline(&mut draft.model_name)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text("Detected automatically")
                        .text_color(dc.text),
                );
            },
        );
    });
    ui_kit::group(
        ui,
        dc,
        Some("Microphone"),
        Some(&microphone_footnote(draft.shortcuts.microphone)),
        |g| {
            g.row(
                "Microphone",
                Some("The one Windows uses for calls, or a specific one — if it isn't connected, the one for calls"),
                |ui| {
                    const DEFAULT: &str = "The one Windows uses for calls";
                    let current = draft
                        .microphone_device
                        .as_deref()
                        .and_then(|id| microphones.iter().find(|m| m.id == id))
                        .map_or(DEFAULT, |m| m.name.as_str());
                    ui_kit::dropdown(ui, "microphone_device", current, |ui| {
                        if ui.selectable_label(draft.microphone_device.is_none(), DEFAULT).clicked() {
                            draft.microphone_device = None;
                        }
                        for m in microphones {
                            let selected = draft.microphone_device.as_deref() == Some(m.id.as_str());
                            if ui.selectable_label(selected, &m.name).clicked() {
                                draft.microphone_device = Some(m.id.clone());
                            }
                        }
                    });
                },
            );
            // The level and meter follow the device shown above, even before Save.
            if mic.device != draft.microphone_device {
                *mic = MicPanel::for_device(draft.microphone_device.clone());
            }
            g.row(
                "Level",
                Some("How loud the microphone records"),
                |ui| match mic.level.as_mut() {
                    Some(level) => {
                        if ui_kit::slider_pct(ui, dc, level, 0.0..=1.0) {
                            match microphone::set_level(mic.device.as_deref(), *level as f32) {
                                Ok(read) => {
                                    *level = f64::from(read);
                                    *saved_at = Some(std::time::Instant::now());
                                }
                                Err(_) => {
                                    mic.level =
                                        microphone::level(mic.device.as_deref()).map(f64::from)
                                }
                            }
                        }
                    }
                    None => {
                        ui.label(
                            egui::RichText::new("No microphone")
                                .size(12.0)
                                .color(dc.muted),
                        );
                    }
                },
            );
            if mic.level.is_some() {
                g.row("Hearing now", Some("Speak to check the level"), |ui| {
                    ui_kit::meter(
                        ui,
                        dc,
                        "settings_mic",
                        mic.meter.level(),
                        ui_kit::SLIDER_PCT_W,
                    );
                });
            }
        },
    );
    ui_kit::group(
        ui,
        dc,
        Some("Session recording"),
        Some("Start and stop a recording from the tray menu; browse past ones — and their files — in Session History."),
        |g| {
            g.row("Keep recordings for", None, |ui| {
                let current = LOG_RETENTION_OPTIONS
                    .iter()
                    .find(|(d, _)| *d == draft.log_retention_days)
                    .map_or("7 days", |(_, l)| *l);
                ui_kit::dropdown(ui, "log_retention", current, |ui| {
                    for &(days, label) in LOG_RETENTION_OPTIONS {
                        ui.selectable_value(&mut draft.log_retention_days, days, label);
                    }
                });
            });
        },
    );
}

// ── Overlay ───────────────────────────────────────────────────────────────────

/// A preset look for the overlay: name and what it sets.
type OverlayPreset = (&'static str, fn(&mut settings::Settings));

/// The overlay's preset looks. Metrics are left as they are.
const OVERLAY_PRESETS: &[OverlayPreset] = &[
    ("Notch", |d| {
        d.overlay_background = true;
        d.overlay_shape = "notch".into();
        d.overlay_color = [0, 0, 0];
        d.overlay_opacity = 1.0;
        d.overlay_radius = 14.0;
        d.overlay_flare = 10.0;
        d.overlay_anchor = "top-center".into();
        d.overlay_columns = 0;
    }),
    ("Island", |d| {
        d.overlay_background = true;
        d.overlay_shape = "pill".into();
        d.overlay_color = [0, 0, 0];
        d.overlay_opacity = 1.0;
        d.overlay_anchor = "top-center".into();
        d.overlay_columns = 0;
    }),
    ("Glass", |d| {
        d.overlay_background = true;
        d.overlay_shape = "squircle".into();
        d.overlay_color = [18, 20, 26];
        d.overlay_opacity = 0.55;
        d.overlay_radius = 10.0;
        d.overlay_outline = false;
        d.overlay_anchor = "top-center".into();
        d.overlay_columns = 0;
    }),
    ("Corner card", |d| {
        d.overlay_background = true;
        d.overlay_shape = "rounded".into();
        d.overlay_color = [12, 14, 18];
        d.overlay_opacity = 0.75;
        d.overlay_radius = 8.0;
        d.overlay_anchor = "top-left".into();
        d.overlay_columns = 1;
    }),
    ("Minimal", |d| {
        d.overlay_background = false;
        d.overlay_anchor = "top-right".into();
        d.overlay_columns = 1;
    }),
];

/// The shape gallery: a small picture of each shape under a screen edge.
/// Any shape goes in any place; one that hangs from the edge needs an edge,
/// so picking it while the overlay is moved freely puts it at the top.
fn shape_gallery(ui: &mut egui::Ui, dc: &DialogColors, draft: &mut settings::Settings) {
    use crate::overlay::{paint_shape_preview, Shape};
    const TILE: egui::Vec2 = egui::vec2(92.0, 70.0);
    let current = Shape::from_key(&draft.overlay_shape);
    let accent = dc.toggle_on;
    let layout = if ui_kit::rtl() {
        egui::Layout::right_to_left(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    }
    .with_main_wrap(true);
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 0.0), layout, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        for shape in Shape::ALL {
            let (rect, resp) = ui.allocate_exact_size(TILE, egui::Sense::click());
            let selected = shape == current;
            let hovered = resp.hovered();
            let p = ui.painter_at(rect.expand(1.0));
            let t = ui
                .ctx()
                .animate_bool(resp.id.with("sel"), selected || hovered);
            p.rect_filled(rect, egui::CornerRadius::same(10), dc.inner);
            // The "screen": a soft gradient-like panel with its edge on top.
            let screen = egui::Rect::from_min_size(
                rect.min + egui::vec2(8.0, 8.0),
                egui::vec2(rect.width() - 16.0, 34.0),
            );
            p.rect_filled(
                screen,
                egui::CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 2,
                    se: 2,
                },
                if dc.is_dark {
                    egui::Color32::from_rgb(58, 66, 84)
                } else {
                    egui::Color32::from_rgb(150, 170, 200)
                },
            );
            paint_shape_preview(
                &p,
                screen,
                shape,
                egui::Color32::BLACK,
                egui::Color32::WHITE,
            );
            p.text(
                egui::pos2(rect.center().x, rect.bottom() - 13.0),
                egui::Align2::CENTER_CENTER,
                crate::i18n::tr(shape.label()),
                egui::FontId::proportional(11.5),
                if selected { dc.text } else { dc.muted },
            );
            let border = if selected {
                egui::Stroke::new(2.0, accent)
            } else {
                egui::Stroke::new(1.0, dc.card_border.gamma_multiply(0.6 + 0.4 * t))
            };
            p.rect_stroke(
                rect,
                egui::CornerRadius::same(10),
                border,
                egui::StrokeKind::Inside,
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                draft.overlay_background = true;
                draft.overlay_shape = shape.key().to_owned();
                if shape.attached() && draft.overlay_anchor == "free" {
                    draft.overlay_anchor = "top-center".into();
                }
            }
        }
    });
}

fn anchor_label(anchor: &str) -> &'static str {
    match anchor {
        "top-center" => "Top centre",
        "bottom-center" => "Bottom centre",
        "top-left" => "Top left",
        "bottom-left" => "Bottom left",
        "bottom-right" => "Bottom right",
        "free" => "Where I drag it",
        _ => "Top right",
    }
}

/// Click-through bypasses the draft: it applies and is saved at once, like
/// the tray's "Lock/Unlock Overlay" and the hotkey, so it can never be left
/// stuck mid-edit (and Cancel doesn't touch it).
/// The speeds offered for the background video.
const VIDEO_SPEEDS: [f64; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

fn speed_label(speed: f64) -> String {
    if (speed - 1.0).abs() < 1e-6 {
        crate::i18n::tr("Normal").to_owned()
    } else {
        format!("{speed}\u{d7}")
    }
}

fn fps_cap_label(cap: u32) -> String {
    if cap == 0 {
        crate::i18n::tr("The video's own").to_owned()
    } else {
        crate::i18n::trf("{} a second", &[&cap])
    }
}

/// The file name of a path, for showing.
fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn background_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    video_pick: &mut Option<std::sync::mpsc::Receiver<Option<String>>>,
) {
    if let Some(rx) = video_pick.as_ref() {
        match rx.try_recv() {
            Ok(chosen) => {
                if let Some(path) = chosen {
                    draft.video_wallpaper_path = path;
                    draft.video_wallpaper_enabled = true;
                }
                *video_pick = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => *video_pick = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
    ui_kit::page_header(
        ui,
        dc,
        "Background",
        "Pictures and videos are chosen per screen in each profile's Desktop page. Here: how dark they show and how videos play.",
    );
    // Old setting: a video chosen here before pictures and videos were one
    // choice still plays until it is turned off.
    if draft.video_wallpaper_enabled {
        ui_kit::group(ui, dc, Some("Video from before"), None, |g| {
            g.row(
                "Play it",
                Some(file_name(&draft.video_wallpaper_path)),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.video_wallpaper_enabled);
                },
            );
        });
    }
    let on = !crate::video_supervisor::wanted(draft).is_empty();
    ui_kit::group(ui, dc, None, None, |g| {
        g.row(
            "Darken",
            Some("Pictures and videos alike; keeps desktop icons easy to read"),
            |ui| {
                let mut dim = draft.picture_dim.max(draft.video_wallpaper_dim);
                if ui_kit::slider_pct(ui, dc, &mut dim, 0.0..=0.8) {
                    draft.picture_dim = dim;
                    draft.video_wallpaper_dim = dim;
                }
            },
        );
    });
    ui_kit::group(ui, dc, Some("Videos"), None, |g| {
        g.row("Speed", None, |ui| {
            ui.add_enabled_ui(on, |ui| {
                ui_kit::dropdown(
                    ui,
                    "video_speed",
                    speed_label(draft.video_wallpaper_speed),
                    |ui| {
                        for speed in VIDEO_SPEEDS {
                            ui.selectable_value(
                                &mut draft.video_wallpaper_speed,
                                speed,
                                speed_label(speed),
                            );
                        }
                    },
                );
            });
        });
        g.row("Frames drawn", Some("Fewer frames use less power"), |ui| {
            ui.add_enabled_ui(on, |ui| {
                ui_kit::dropdown(
                    ui,
                    "video_fps_cap",
                    fps_cap_label(draft.video_wallpaper_fps_cap),
                    |ui| {
                        for cap in [0, 60, 30, 24, 15] {
                            ui.selectable_value(
                                &mut draft.video_wallpaper_fps_cap,
                                cap,
                                fps_cap_label(cap),
                            );
                        }
                    },
                );
            });
        });
    });
    ui_kit::group(ui, dc, Some("Sound"), None, |g| {
        let mut sound = !draft.video_wallpaper_muted;
        g.row("Play its sound", None, |ui| {
            ui.add_enabled_ui(on, |ui| {
                if ui_kit::toggle(ui, dc, &mut sound).changed() {
                    draft.video_wallpaper_muted = !sound;
                }
            });
        });
        if sound {
            g.row("Volume", None, |ui| {
                ui.add_enabled_ui(on, |ui| {
                    ui_kit::slider_pct(ui, dc, &mut draft.video_wallpaper_volume, 0.0..=1.0);
                });
            });
        }
    });
    ui_kit::group(
        ui,
        dc,
        Some("Pause the video"),
        Some("A paused video costs nothing; it carries on where it stopped."),
        |g| {
            g.row("While a game or video is full screen", None, |ui| {
                ui.add_enabled_ui(on, |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.video_wallpaper_pause_fullscreen);
                });
            });
            g.row("While a maximised window covers it", None, |ui| {
                ui.add_enabled_ui(on, |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.video_wallpaper_pause_covered);
                });
            });
            g.row("On battery", None, |ui| {
                ui.add_enabled_ui(on, |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.video_wallpaper_pause_battery);
                });
            });
        },
    );
    ui_kit::group(ui, dc, Some("Pictures"), None, |g| {
        g.row(
            "Full quality",
            Some(
                "Windows re-saves JPEG backgrounds at 85 %, which blurs detail and bands gradients",
            ),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.wallpaper_full_quality);
            },
        );
    });
}

fn overlay_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    saved: &Arc<Mutex<settings::Settings>>,
    reload: &Arc<AtomicBool>,
    dir: &Path,
    dcomp_available: bool,
    saved_at: &mut Option<std::time::Instant>,
) {
    ui_kit::page_header(
        ui,
        dc,
        "Overlay",
        "Where the game overlay sits and how it looks, for every profile.",
    );
    ui_kit::group(
        ui,
        dc,
        Some("Presets"),
        Some("Sets the shape, colour and place; your metrics stay"),
        |g| {
            g.block(|ui| {
                ui_kit::row(ui, |ui| {
                    ui.add_space(12.0);
                    for (name, preset) in OVERLAY_PRESETS.iter() {
                        if crate::theme::dialog_btn_secondary(ui, name, dc).clicked() {
                            preset(draft);
                        }
                    }
                });
            });
        },
    );
    ui_kit::group(
        ui,
        dc,
        Some("Shape"),
        Some("The numbers stay in the same place whichever shape you pick"),
        |g| {
            g.block(|ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| shape_gallery(ui, dc, draft));
            });
        },
    );
    ui_kit::group(ui, dc, Some("Position"), None, |g| {
        g.row("Place", None, |ui| {
            ui_kit::dropdown(
                ui,
                "overlay_anchor",
                anchor_label(&draft.overlay_anchor),
                |ui| {
                    for a in [
                        "top-center",
                        "bottom-center",
                        "top-left",
                        "top-right",
                        "bottom-left",
                        "bottom-right",
                        "free",
                    ] {
                        ui.selectable_value(
                            &mut draft.overlay_anchor,
                            a.to_string(),
                            anchor_label(a),
                        );
                    }
                },
            );
        });
        let screens = crate::geometry::screen_count();
        if screens > 1 {
            g.row("Screen", None, |ui| {
                let label = |i: u8| {
                    if i == 0 {
                        crate::i18n::tr("Main screen").to_owned()
                    } else {
                        crate::i18n::trf("Screen {}", &[&i])
                    }
                };
                ui_kit::dropdown(ui, "overlay_monitor", label(draft.overlay_monitor), |ui| {
                    for i in 0..=screens.min(8) as u8 {
                        let text = label(i);
                        ui.selectable_value(&mut draft.overlay_monitor, i, text);
                    }
                });
            });
        }
        // At the top or bottom centre the shape sets the distance itself.
        let flush = draft.overlay_background && draft.overlay_anchor.ends_with("-center");
        if draft.overlay_anchor != "free" && !flush {
            g.row("Distance from the edge", None, |ui| {
                ui.add_sized(
                    [40.0, 20.0],
                    egui::Label::new(
                        egui::RichText::new(format!("{} px", draft.overlay_margin))
                            .size(12.0)
                            .color(dc.text),
                    ),
                );
                ui.spacing_mut().slider_width = 150.0;
                let mut margin = draft.overlay_margin as f32;
                let slider = egui::Slider::new(&mut margin, 0.0_f32..=64.0_f32)
                    .show_value(false)
                    .trailing_fill(true);
                if ui.add(slider).changed() {
                    draft.overlay_margin = margin.round() as i32;
                }
            });
        }
    });
    // Opacity only shows with a background, or on the whole-window fade
    // used without DirectComposition.
    let opacity_matters = draft.overlay_background || !dcomp_available;
    ui_kit::group(ui, dc, Some("Appearance"), None, |g| {
        g.row("Size", None, |ui| {
            ui_kit::slider_pct(ui, dc, &mut draft.overlay_scale, 0.5..=2.0);
        });
        g.row("Background", Some("A shape behind the numbers"), |ui| {
            ui_kit::toggle(ui, dc, &mut draft.overlay_background);
        });
        if draft.overlay_background {
            g.row("Colour", None, |ui| {
                egui::color_picker::color_edit_button_srgb(ui, &mut draft.overlay_color);
            });
            if crate::overlay::Shape::from_key(&draft.overlay_shape).has_radius() {
                g.row("Roundness", None, |ui| {
                    ui.spacing_mut().slider_width = 150.0;
                    ui.add(
                        egui::Slider::new(&mut draft.overlay_radius, 0.0..=30.0)
                            .show_value(false)
                            .trailing_fill(true),
                    );
                });
            }
            if draft.overlay_shape == "notch" && draft.overlay_anchor != "free" {
                g.row(
                    "Flare",
                    Some("How softly the notch joins the screen edge"),
                    |ui| {
                        ui.spacing_mut().slider_width = 150.0;
                        ui.add(
                            egui::Slider::new(&mut draft.overlay_flare, 0.0..=24.0)
                                .show_value(false)
                                .trailing_fill(true),
                        );
                    },
                );
            }
            g.row(
                "Outline",
                Some("A thin line in the accent colour; it turns red while a value is critical"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.overlay_outline);
                },
            );
        }
        g.row(
            "Opacity",
            (!opacity_matters).then_some("Only with a background"),
            |ui| {
                ui.add_enabled_ui(opacity_matters, |ui| {
                    ui_kit::slider_pct(ui, dc, &mut draft.overlay_opacity, 0.05..=1.0);
                });
            },
        );
    });
    ui_kit::group(ui, dc, Some("Text"), None, |g| {
        g.row("Colour", None, |ui| {
            egui::color_picker::color_edit_button_srgb(ui, &mut draft.overlay_text_color);
        });
        g.row("Bold", Some("Thicker letters, the same size"), |ui| {
            ui_kit::toggle(ui, dc, &mut draft.overlay_bold);
        });
        g.row(
            "Warning colours",
            Some("Values past their warning or critical level turn amber or red, and a critical one edges the overlay in red"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.overlay_state_colors);
            },
        );
    });
    ui_kit::group(
        ui,
        dc,
        Some("Behaviour"),
        Some("FPS, 1% LOW and FT come from the VANTA FPS service, installed with the app. They show for the program in front while it draws."),
        |g| {
            g.row("Show", None, |ui| {
                let mut when = draft.overlay_show_when.clone();
                if ui_kit::segmented(
                    ui,
                    dc,
                    &mut when,
                    &[
                        ("always".to_owned(), "Always"),
                        ("fullscreen".to_owned(), "In full screen"),
                    ],
                ) {
                    draft.overlay_show_when = when;
                }
            });
            g.row(
                "Hide from captures",
                Some("Not in screenshots, recordings or streams"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.overlay_hide_from_capture);
                },
            );
            g.row(
                "Island",
                Some("The overlay opens wherever it sits and whatever its shape: what's playing with its controls, the volume as it changes, saved clips, and quick actions when you point at it"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.island_enabled);
                },
            );
        },
    );
    ui_kit::group(ui, dc, None, None, |g| {
        let mut locked = saved.lock_safe().overlay_click_through;
        g.row(
            "Click-through",
            Some("Clicks go to the game underneath. Applies at once."),
            |ui| {
                if ui_kit::toggle(ui, dc, &mut locked).changed() {
                    let mut s = saved.lock_safe();
                    s.overlay_click_through = locked;
                    if let Err(e) = settings::persist_settings(dir, &s) {
                        debug::append_debug_log(
                            dir,
                            &format!("settings: overlay click-through persist failed — {e}"),
                        );
                    }
                    reload.store(true, Ordering::Relaxed);
                    *saved_at = Some(std::time::Instant::now());
                }
            },
        );
    });
}

// ── Notifications ─────────────────────────────────────────────────────────────

const COOLDOWNS: &[(u64, &str)] = &[
    (60, "1 minute"),
    (300, "5 minutes"),
    (900, "15 minutes"),
    (1800, "30 minutes"),
    (3600, "1 hour"),
];

fn notifications_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    _requests: &OpenRequests,
) {
    ui_kit::page_header(
        ui,
        dc,
        "Alerts",
        "When VANTA warns you about heat or load, and how.",
    );
    // The master switch, then what it lets through.
    ui_kit::group(ui, dc, None, None, |g| {
        g.row(
            "VANTA's notifications",
            Some("Everything VANTA tells you: alerts, the microphone and capture notices"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.notifications);
            },
        );
    });
    ui.add_space(6.0);
    let all_on = draft.notifications;
    ui.add_enabled_ui(all_on, |ui| {
        ui_kit::group(ui, dc, None, None, |g| {
            g.row(
                "Critical alerts",
                Some("When a value passes its critical level"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.notify_on_crit);
                },
            );
            g.row(
                "Warnings",
                Some("When a value passes its warning level"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.notify_on_warn);
                },
            );
            g.row("Repeat at most every", Some("For the same alert"), |ui| {
                let current = COOLDOWNS
                    .iter()
                    .find(|(s, _)| *s == draft.alert_cooldown_secs)
                    .map_or_else(
                        || format!("{} s", draft.alert_cooldown_secs),
                        |(_, l)| l.to_string(),
                    );
                ui_kit::dropdown(ui, "alert_cooldown", current, |ui| {
                    for &(secs, label) in COOLDOWNS {
                        ui.selectable_value(&mut draft.alert_cooldown_secs, secs, label);
                    }
                });
            });
            g.row(
                "Microphone muted or unmuted",
                Some("After its shortcut or the tray menu"),
                |ui| {
                    ui_kit::toggle(ui, dc, &mut draft.microphone_notify);
                },
            );
            g.row("Test", Some("Shows a sample notification"), |ui| {
                if theme::dialog_btn_secondary(ui, "Send Test", dc).clicked() {
                    send_test_notification();
                }
            });
        });
        ui.add_space(6.0);
        ui_kit::group(
            ui,
            dc,
            Some("Do not disturb"),
            Some("VANTA keeps quiet by itself. What it had to say waits in Windows' notification centre."),
            |g| {
                g.row(
                    "While a game fills the screen",
                    Some("Off: alerts are shown over the game"),
                    |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.quiet_in_games);
                    },
                );
                g.row(
                    "While recording a video",
                    Some("Nothing of VANTA's lands in the recording"),
                    |ui| {
                        ui_kit::toggle(ui, dc, &mut draft.quiet_while_recording);
                    },
                );
                g.row(
                    "Critical alerts still show",
                    Some("A part too hot is worth the interruption"),
                    |ui| {
                        ui.add_enabled_ui(draft.quiet_in_games || draft.quiet_while_recording, |ui| {
                            ui_kit::toggle(ui, dc, &mut draft.quiet_but_critical);
                        });
                    },
                );
            },
        );    });
}
/// The General page's microphone footnote, naming its shortcut (#569).
fn microphone_footnote(chord: Option<Shortcut>) -> String {
    let rest = "The level is Windows' own input level and applies at once. Whether muting \
                shows a notification is under Notifications.";
    match chord {
        Some(chord) => format!(
            "{chord} (under Shortcuts), the tray menu and the microphone in the dashboard \
             header mute or unmute it. {rest}"
        ),
        None => format!(
            "The tray menu and the microphone in the dashboard header mute or unmute it; its \
             shortcut is off under Shortcuts. {rest}"
        ),
    }
}

// ── Shortcuts ─────────────────────────────────────────────────────────────────

/// One row on the Shortcuts page: the action, its title and what it does.
type ShortcutRow = (Action, &'static str, &'static str);

/// The Shortcuts page, grouped by what the shortcuts do (#594).
const SHORTCUT_GROUPS: &[(&str, &[ShortcutRow])] = &[
    (
        "Capture",
        &[
            (
                Action::CapturePanel,
                "Capture panel",
                "Replay, recording and screenshots in one panel, over the game",
            ),
            (
                Action::SaveReplay,
                "Save the instant replay",
                "Keeps the last minutes as a clip",
            ),
            (
                Action::RecordVideo,
                "Start or stop recording",
                "Records the screen and its sound until pressed again",
            ),
            (
                Action::Screenshot,
                "Screenshot",
                "Saves the screen as a picture",
            ),
        ],
    ),
    (
        "Open windows",
        &[
            (
                Action::PinOnTop,
                "Keep a window on top",
                "The window in front stays above the others; press again to let it go",
            ),
            (
                Action::Widgets,
                "Open the widgets panel",
                "Works while the panel is switched on in Aesthetics",
            ),
        ],
    ),
    (
        "Overlay",
        &[
            (
                Action::Overlay,
                "Show or hide the overlay",
                "Without leaving the game",
            ),
            (
                Action::OverlayLock,
                "Lock or unlock the overlay",
                "Unlocked, it can be dragged; locked, clicks pass through to the game",
            ),
        ],
    ),
    (
        "Devices",
        &[(
            Action::Microphone,
            "Mute the microphone",
            "Mutes or unmutes it; which one is under General",
        )],
    ),
    (
        "VANTA",
        &[
            (Action::ControlCenter, "Open VANTA", "The main window"),
            (Action::Settings, "Open Settings", "This window"),
            (
                Action::Status,
                "Open Status",
                "What's wrong, the logs and diagnostics",
            ),
        ],
    ),
    (
        "Session log",
        &[(
            Action::Recording,
            "Start or stop recording",
            "A session of every reading, kept in Session History",
        )],
    ),
];

/// The chord a key press makes: egui's key for the layout, or where it sits
/// when the layout's key has no name (AltGr turned it into a symbol).
fn captured_chord(
    key: egui::Key,
    physical_key: Option<egui::Key>,
    modifiers: egui::Modifiers,
) -> Option<Shortcut> {
    let vk = crate::hotkey::vk_for(key).or_else(|| physical_key.and_then(crate::hotkey::vk_for))?;
    Some(Shortcut::new(
        Mods {
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
        },
        vk,
    ))
}

/// Ctrl, Shift, Alt or the Windows key on its own: part of a chord, never
/// its key.
fn is_modifier_key(key: egui::Key) -> bool {
    use egui::Key as K;
    matches!(
        key,
        K::ShiftLeft
            | K::ShiftRight
            | K::ControlLeft
            | K::ControlRight
            | K::AltLeft
            | K::AltRight
            | K::SuperLeft
            | K::SuperRight
    )
}

/// Why `chord` can't be `action`'s, in words; `None` when it can.
/// `alt_gr_char` is `hotkey::alt_gr_char` (Windows asks the keyboard
/// layouts), a stand-in in the tests.
fn shortcut_rejection(
    shortcuts: &Shortcuts,
    action: Action,
    chord: Shortcut,
    alt_gr_char: impl Fn(Shortcut) -> Option<char>,
) -> Option<String> {
    match shortcuts.check(action, chord) {
        Some(Rejected::TooFewModifiers) => {
            return Some(
                "Use Alt with a letter or digit, or two of Ctrl, Alt and Shift with the key, so \
                 the shortcut doesn't take a key other programs use."
                    .to_owned(),
            )
        }
        Some(Rejected::InUse(other)) => return Some(in_use(chord, other)),
        None => {}
    }
    let typed = alt_gr_char(chord)?;
    let key = shortcut::key_name(chord.vk).unwrap_or_default();
    Some(format!(
        "On your keyboard AltGr+{key} types “{typed}”, and {chord} would stop that. Pick another \
         key — an F-key never types one."
    ))
}

fn in_use(chord: Shortcut, other: Action) -> String {
    format!("{chord} already {}.", other.purpose())
}

/// Reads the keys for `action` while Settings waits for them: Esc cancels,
/// a chord that passes the rules is taken, one that doesn't says why and
/// keeps waiting.
fn capture_keys(
    ui: &egui::Ui,
    shortcuts: &mut Shortcuts,
    action: Action,
    capture: &mut Option<Action>,
    note: &mut Option<(Action, String)>,
) {
    // Keys pressed in another window never come here: stop waiting.
    if ui.input(|i| i.viewport().focused) == Some(false) {
        *capture = None;
        return;
    }
    let presses: Vec<_> = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *physical_key, *modifiers)),
                _ => None,
            })
            .collect()
    });
    for (key, physical_key, modifiers) in presses {
        // egui (0.37) reports the modifiers' own presses too: holding Ctrl
        // before the key is no wrong key.
        if is_modifier_key(key) {
            continue;
        }
        if key == egui::Key::Escape && modifiers.is_none() {
            *capture = None;
            *note = None;
            return;
        }
        let Some(chord) = captured_chord(key, physical_key, modifiers) else {
            *note = Some((
                action,
                "Use a letter, a digit, an F-key, Space, an arrow, Insert, Delete, Home, End, \
                 Page Up or Page Down."
                    .to_owned(),
            ));
            continue;
        };
        #[cfg(windows)]
        let alt_gr = crate::hotkey::alt_gr_char;
        #[cfg(not(windows))]
        let alt_gr = |_| None;
        match shortcut_rejection(shortcuts, action, chord, alt_gr) {
            Some(why) => *note = Some((action, why)),
            None => {
                shortcuts.set(action, Some(chord));
                *capture = None;
                *note = None;
                return;
            }
        }
    }
}

/// The drop-down of a single shortcut: a new one (pressed), its default, or
/// off.
fn shortcut_dropdown(
    ui: &mut egui::Ui,
    shortcuts: &mut Shortcuts,
    action: Action,
    capture: &mut Option<Action>,
    note: &mut Option<(Action, String)>,
) {
    let current = shortcuts.get(action);
    let default = Shortcuts::default().get(action);
    let shown = if *capture == Some(action) {
        "Press the keys…".to_owned()
    } else {
        current.map_or_else(|| "Off".to_owned(), |c| c.to_string())
    };
    ui_kit::dropdown(ui, ("shortcut", action as u8), shown, |ui| {
        if ui.selectable_label(false, "New shortcut…").clicked() {
            *capture = Some(action);
            *note = None;
        }
        if let Some(default) = default {
            let label = format!("Default ({default})");
            if ui
                .selectable_label(current == Some(default), label)
                .clicked()
            {
                *capture = None;
                // Another action may use the default now.
                *note = match shortcuts.check(action, default) {
                    Some(Rejected::InUse(other)) => Some((action, in_use(default, other))),
                    _ => None,
                };
                if note.is_none() {
                    shortcuts.set(action, Some(default));
                }
            }
        }
        if ui.selectable_label(current.is_none(), "Off").clicked() {
            *capture = None;
            *note = None;
            shortcuts.set(action, None);
        }
    });
}

fn shortcuts_page(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    shortcuts: &mut Shortcuts,
    capture: &mut Option<Action>,
    note: &mut Option<(Action, String)>,
) {
    ui_kit::page_header(
        ui,
        dc,
        "Shortcuts",
        "Keys that work in every program, games too. The overlay, the capture and the microphone have keys from the start; the rest are off until you choose some.",
    );
    if let Some(action) = *capture {
        capture_keys(ui, shortcuts, action, capture, note);
    }
    #[cfg(windows)]
    let taken = crate::hotkey::taken();
    #[cfg(not(windows))]
    let taken: Vec<(String, String)> = Vec::new();
    for &(heading, rows) in SHORTCUT_GROUPS {
        ui_kit::group(ui, dc, Some(heading), None, |g| {
            shortcut_rows(g, dc, rows, shortcuts, capture, note, &taken);
        });
    }
    ui_kit::footnote(
        ui,
        dc,
        "Choose New shortcut…, then press the keys: Alt with a letter or digit, or two of Ctrl, Alt and Shift with a letter, digit or F-key. Esc cancels. A shortcut another program already uses never reaches VANTA.",
    );
}

/// A row per action: its dropdown, then what's wrong with it, if anything.
fn shortcut_rows(
    g: &mut ui_kit::Group<'_>,
    dc: &DialogColors,
    rows: &[(Action, &str, &str)],
    shortcuts: &mut Shortcuts,
    capture: &mut Option<Action>,
    note: &mut Option<(Action, String)>,
    taken: &[(String, String)],
) {
    for &(action, title, subtitle) in rows {
        g.row(title, Some(subtitle), |ui| {
            shortcut_dropdown(ui, shortcuts, action, capture, note);
        });
        // This row's chord, when another program holds it.
        let held: Vec<String> = shortcuts
            .get(action)
            .iter()
            .map(Shortcut::to_string)
            .filter(|name| taken.iter().any(|(t, _)| t == name))
            .collect();
        if *capture == Some(action) && note.is_none() {
            g.block(|ui| {
                ui_kit::footnote(
                    ui,
                    dc,
                    "Press the new shortcut now — Esc cancels. If nothing happens, another program already uses those keys.",
                );
            });
        } else if let Some((_, why)) = note.as_ref().filter(|(a, _)| *a == action) {
            g.block(|ui| {
                ui_kit::row_problem(ui, dc, Severity::Attention, why);
            });
        } else if !held.is_empty() && *capture != Some(action) {
            g.block(|ui| {
                ui_kit::row_problem(
                    ui,
                    dc,
                    Severity::Attention,
                    &crate::problems::hotkey_taken_in_row(&held),
                );
            });
        }
    }
}

fn send_test_notification() {
    let _ = crate::notify::send(
        "Test notification",
        "Notifications from VANTA show like this.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_the_draft_back_keeps_what_this_window_does_not_edit() {
        // The live settings: wallpaper layer, click-through on, a look the
        // Control Center set, and a profile's stored look.
        let mut live = settings::Settings::default();
        live.overlay_click_through = true;
        live.theme = "red".into();
        live.overlay_enabled = true;
        settings::switch_profile_look(&mut live, "gaming");
        let own = tzt_core::desktop_background::DesktopBackground {
            path: r"C:own.jpg".into(),
            fit: Default::default(),
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        };
        live.desktop_background = Some(own.clone());
        live.desktop_background_before = Some(own);
        live.wallpaper_engine_before = Some(vec![tzt_core::wallpaper_engine::WeSlot {
            monitor: 0,
            file: r"D:\we\project.json".into(),
        }]);
        // A draft from when the dialog opened, with one change of its own.
        let mut draft = settings::Settings::default();
        draft.model_name = "My rig".into();

        let written = live_preview(&draft, &live);
        assert_eq!(written.model_name, "My rig", "the dialog's own change");
        assert!(written.overlay_click_through);
        assert_eq!(written.theme, "red", "the look belongs to the profile");
        assert!(written.overlay_enabled);
        assert_eq!(written.look_profile.as_deref(), Some("gaming"));
        assert!(written.profile_looks.contains_key("gaming"));
        assert_eq!(written.desktop_background, live.desktop_background);
        assert_eq!(
            written.desktop_background_before, live.desktop_background_before,
            "Windows' own background, kept by the app"
        );
        assert_eq!(
            written.wallpaper_engine_before,
            live.wallpaper_engine_before
        );
    }

    /// Every action has exactly one row on the Shortcuts page (#594): one
    /// added to `Shortcuts` but not to the page could never be chosen.
    #[test]
    fn every_shortcut_has_one_row() {
        use tzt_core::shortcut::SINGLE_ACTIONS;
        let rows: Vec<Action> = SHORTCUT_GROUPS
            .iter()
            .flat_map(|(_, rows)| rows.iter())
            .map(|&(a, _, _)| a)
            .collect();
        for action in SINGLE_ACTIONS {
            assert_eq!(
                rows.iter().filter(|&&a| a == action).count(),
                1,
                "{action:?}"
            );
        }
        assert_eq!(rows.len(), SINGLE_ACTIONS.len());
    }

    /// Holding Ctrl or Shift before the key sends those presses first
    /// (egui 0.37); they must not read as a wrong key (seen live, #569).
    #[test]
    fn a_modifier_on_its_own_is_not_a_key() {
        assert!(is_modifier_key(egui::Key::ControlLeft));
        assert!(is_modifier_key(egui::Key::ShiftLeft));
        assert!(is_modifier_key(egui::Key::AltRight));
        assert!(!is_modifier_key(egui::Key::M));
        assert!(!is_modifier_key(egui::Key::F10));
    }

    #[test]
    fn a_pressed_chord_is_taken_only_when_it_passes_the_rules() {
        let shortcuts = Shortcuts::default();
        let no_alt_gr = |_: Shortcut| None;
        let chord = |t| Shortcut::parse(t).unwrap();
        assert_eq!(
            shortcut_rejection(
                &shortcuts,
                Action::Microphone,
                chord("Ctrl+Shift+M"),
                no_alt_gr
            ),
            None
        );
        assert_eq!(
            shortcut_rejection(&shortcuts, Action::Microphone, chord("Alt+E"), no_alt_gr)
                .as_deref(),
            Some("Alt+E already shows or hides the overlay.")
        );
        assert!(
            shortcut_rejection(&shortcuts, Action::Overlay, chord("Ctrl+O"), no_alt_gr)
                .unwrap()
                .starts_with("Use Alt with a letter or digit")
        );
        // A layout where AltGr+E types the euro sign (Swedish, German).
        let euro = |c: Shortcut| (c.mods.is_alt_gr() && c.vk == 0x45).then_some('€');
        assert_eq!(
            shortcut_rejection(&shortcuts, Action::Microphone, chord("Ctrl+Alt+E"), euro)
                .as_deref(),
            Some(
                "On your keyboard AltGr+E types “€”, and Ctrl+Alt+E would stop that. Pick \
                 another key — an F-key never types one."
            )
        );
    }

    #[test]
    fn a_key_alt_gr_turned_into_a_symbol_is_read_where_it_sits() {
        let ctrl_alt = egui::Modifiers {
            ctrl: true,
            alt: true,
            command: true,
            ..Default::default()
        };
        // AltGr+7 is { on a Swedish layout: egui names the symbol, which no
        // chord can end in, so the key is read where it sits.
        let chord = captured_chord(egui::Key::OpenCurlyBracket, Some(egui::Key::Num7), ctrl_alt);
        assert_eq!(chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Alt+7"));
        let chord = captured_chord(egui::Key::M, Some(egui::Key::M), ctrl_alt);
        assert_eq!(chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Alt+M"));
        let chord = captured_chord(egui::Key::F7, Some(egui::Key::F7), ctrl_alt);
        assert_eq!(chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Alt+F7"));
        assert_eq!(captured_chord(egui::Key::Tab, None, ctrl_alt), None);
    }

    #[test]
    fn the_microphone_footnote_names_its_shortcut_or_says_it_is_off() {
        assert!(microphone_footnote(Shortcut::parse("Ctrl+Shift+M"))
            .starts_with("Ctrl+Shift+M (under Shortcuts), the tray menu"));
        assert!(microphone_footnote(None).contains("its shortcut is off under Shortcuts"));
    }
}
