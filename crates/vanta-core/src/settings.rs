//! Persistent user settings model and file I/O helpers.

use crate::desktop_background::DesktopBackground;
use crate::shortcut::Shortcuts;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

// --- Panel layout ----------------------------------------------------------

/// Saved screen position for a single floating panel window.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PanelLayout {
    pub x: i32,
    pub y: i32,
}

// --- Capture --------------------------------------------------------------

/// A part of a screen, in that screen's pixels.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ScreenPart {
    /// The screen, as Windows names it (`\\.\DISPLAY1`).
    pub screen: String,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

// --- Component thresholds --------------------------------------------------

/// Warn/critical threshold pair for a hardware component.
///
/// Semantics differ by component type:
/// - Temperature (cpu/gpu/ram/disk): fires when reading **exceeds** the threshold.
/// - Load/usage percentage (cpu_load/gpu_load/ram_load): fires when the
///   reading **exceeds** the threshold, same direction as temperature but a
///   distinct key since the values are percentages, not °C.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ComponentThresholds {
    pub warn: Option<u8>,
    pub crit: Option<u8>,
}

/// Default threshold map applied on fresh installs and as migration fallback.
pub fn default_thresholds() -> HashMap<String, ComponentThresholds> {
    [
        (
            "cpu",
            ComponentThresholds {
                warn: Some(80),
                crit: Some(90),
            },
        ),
        (
            "gpu",
            ComponentThresholds {
                warn: Some(80),
                crit: Some(90),
            },
        ),
        (
            "cpu_load",
            ComponentThresholds {
                warn: Some(80),
                crit: Some(95),
            },
        ),
        (
            "gpu_load",
            ComponentThresholds {
                warn: Some(80),
                crit: Some(95),
            },
        ),
        (
            "ram_load",
            ComponentThresholds {
                warn: Some(80),
                crit: Some(95),
            },
        ),
        (
            // Disk space used %, per drive — was a hardcoded 75/90 cutoff in
            // the Disk panel's usage bar; matches those defaults now that
            // it's user-configurable.
            "disk_usage",
            ComponentThresholds {
                warn: Some(75),
                crit: Some(90),
            },
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

/// Which releases the updater offers (#535).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    /// Releases only (`releases/latest`).
    #[default]
    Stable,
    /// The newest release candidate too, when it is newer than the newest
    /// release.
    ReleaseCandidates,
}

// --- Settings struct -------------------------------------------------------

pub fn default_appearance() -> String {
    "auto".to_owned()
}

pub fn default_interface_scale() -> f64 {
    1.0
}

/// Whether VANTA's windows are dark: its own choice, or Windows' when that
/// is "auto" (or anything not known).
pub fn wants_dark(appearance: &str, windows_is_dark: bool) -> bool {
    match appearance {
        "light" => false,
        "dark" => true,
        _ => windows_is_dark,
    }
}

/// VANTA moves until it is told not to, whatever Windows' animation effects
/// are.
pub fn default_motion() -> String {
    "on".to_string()
}

/// Whether every movement is a short fade: always, never, or (none) as
/// Windows' animation effects say.
pub fn reduced_motion(motion: &str) -> Option<bool> {
    match motion {
        "windows" => None,
        "off" => Some(true),
        _ => Some(false),
    }
}

/// The settings window is its own colour until it is given glass.
pub fn default_window_glass() -> crate::bar_look::Glass {
    crate::bar_look::Glass::Solid
}

/// The interface scale kept to what the windows are laid out for.
pub fn interface_scale(saved: f64) -> f32 {
    if saved.is_finite() {
        saved.clamp(0.85, 1.5) as f32
    } else {
        1.0
    }
}

/// Windows' display language, for new installs and settings files from
/// before the choice.
pub fn default_language() -> String {
    "auto".to_owned()
}

/// Latin digits (`02` §2).
pub fn default_digits() -> String {
    "latin".to_owned()
}

/// A colour filter over the whole screen, built from the adjustments the
/// user sets — no ready-made looks. Neutral values change nothing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ScreenFilter {
    pub on: bool,
    /// −0.5 … 0.5, added to every channel.
    pub brightness: f32,
    /// 0.5 … 1.5, around mid-grey.
    pub contrast: f32,
    /// 0 … 2: 0 is grey, 1 unchanged.
    pub saturation: f32,
    /// −1 (cool) … 1 (warm).
    pub temperature: f32,
    /// −1 (green) … 1 (magenta).
    pub tint: f32,
    /// −180 … 180 degrees around the colour wheel.
    pub hue: f32,
    /// 0 … 2 each: how much of red, green and blue.
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    /// 0 … 1: sharper edges (reads the screen and draws it again).
    pub sharpen: f32,
    /// 0 … 1: more local contrast (reads the screen too).
    pub details: f32,
    /// 0 … 1: darker corners.
    pub vignette: f32,
    /// 0 … 1: film grain.
    pub grain: f32,
}

impl Default for ScreenFilter {
    fn default() -> Self {
        Self {
            on: false,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            hue: 0.0,
            red: 1.0,
            green: 1.0,
            blue: 1.0,
            sharpen: 0.0,
            details: 0.0,
            vignette: 0.0,
            grain: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Panel alpha in the range [0.0, 1.0].
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    /// Active colour theme key (e.g. `"dark-cyan"`).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// User-defined model label shown in the header panel.
    #[serde(default = "default_model_name")]
    pub model_name: String,
    /// Active dashboard size profile.
    #[serde(default = "default_dashboard_profile")]
    pub dashboard_profile: String,
    /// Keep the dashboard window above other windows.
    #[serde(default)]
    pub always_on_top: bool,
    /// Ordered list of visible dashboard panels.
    #[serde(default = "default_visible_panels")]
    pub visible_panels: Vec<String>,
    /// Panels drawn in their compact layout: the key values only, no graphs
    /// or per-core bars (#596). Empty = every panel full.
    #[serde(default)]
    pub compact_panels: Vec<String>,
    /// The Now Playing panel's spectrum (#719): frames a second, one of
    /// [`SPECTRUM_RATES`]; 0 = off. Part of the profile's look, so a profile
    /// for gaming can leave it off.
    #[serde(default)]
    pub spectrum_fps: u8,
    /// How the spectrum is drawn (#732), part of the profile's look.
    #[serde(default)]
    pub spectrum_style: SpectrumStyle,
    /// The spectrum's colour (#732), part of the profile's look.
    #[serde(default)]
    pub spectrum_color: SpectrumColor,
    /// The space between panels, in px (#606): in portrait × the content
    /// scale, between landscape grid cells as is. 6 = the layout from before;
    /// Settings offers 0–30. Not used by floating panels.
    #[serde(default = "default_panel_spacing")]
    pub panel_spacing: u8,
    /// Launch the dashboard automatically when the user logs in.
    #[serde(default)]
    pub autostart_enabled: bool,
    /// The tour of a first start has not been shown yet (`03` F5).
    #[serde(default)]
    pub tour_due: bool,
    /// Version seen on last launch, used to detect first run after an update.
    #[serde(default)]
    pub last_seen_version: String,
    /// Which releases the updater offers (#535).
    #[serde(default)]
    pub update_channel: UpdateChannel,
    /// Whether the releases are looked at once a day
    /// (`apps/vanta/src/home/updates.rs`).
    #[serde(default = "default_true")]
    pub update_checks: bool,
    /// Whether the icon library (Iconify) is asked for shapes; off, nothing
    /// goes there (`08` §5).
    #[serde(default = "default_true")]
    pub icon_library: bool,
    /// The UI language: "auto" (Windows' display language, default), "ar"
    /// or "en".
    #[serde(default = "default_language")]
    pub language: String,
    /// VANTA's own look: "auto" follows Windows, or always "light" or "dark".
    #[serde(default = "default_appearance")]
    pub appearance: String,
    /// VANTA's own movement: "on" (default), "off" (short fades) or
    /// "windows" (as Windows' animation effects are).
    #[serde(default = "default_motion")]
    pub motion: String,
    /// How large VANTA's own windows are drawn, 0.85 to 1.5 (1 = as Windows
    /// scales them).
    #[serde(default = "default_interface_scale")]
    pub interface_scale: f64,
    /// The font for all text (General → Typography): empty for the bundled
    /// fonts, "thmanyah" for Thmanyah when it is installed, else an
    /// installed family by name. 0.1.0 stored a file-name prefix
    /// ("segoeui", "tahoma"), read as that family.
    #[serde(default)]
    pub ui_font: String,
    /// The UI's digits: "latin" (default) or "arabic-indic".
    #[serde(default = "default_digits")]
    pub digits: String,
    /// Warning and critical levels by reading: the temperatures "cpu" and
    /// "gpu", the loads "cpu_load", "gpu_load" and "ram_load" (alerts and the
    /// overlay's colours), "disk_usage" (0.1.0's drive bars).
    #[serde(default)]
    pub thresholds: HashMap<String, ComponentThresholds>,
    /// Minimum seconds between repeated notifications for the same component+level.
    /// Floored at 60 s on save to prevent notification spam.
    #[serde(default = "default_alert_cooldown_secs")]
    pub alert_cooldown_secs: u64,
    /// The master switch: off, VANTA shows no notification of any kind
    /// (alerts, microphone, profiles, capture notices), whatever the
    /// detailed switches below say.
    #[serde(default = "default_true")]
    pub notifications: bool,
    /// Do not disturb by itself: while a game fills the screen, alerts
    /// wait in Windows' notification centre instead of showing.
    #[serde(default = "default_true")]
    pub quiet_in_games: bool,
    /// The same while VANTA records a video, so nothing of VANTA's lands
    /// in the recording.
    #[serde(default = "default_true")]
    pub quiet_while_recording: bool,
    /// Critical alerts show even then.
    #[serde(default = "default_true")]
    pub quiet_but_critical: bool,
    /// The kinds of reading that alert (`crate::alerts::Kind::key`); the
    /// temperatures by default, as 0.1.0 alerted for them alone.
    #[serde(default = "default_alert_kinds")]
    pub alert_kinds: Vec<String>,
    /// Alerts wait while any program fills the screen (a video, a
    /// presentation), not only a game.
    #[serde(default = "default_true")]
    pub quiet_fullscreen: bool,
    /// Alerts wait at set hours, from `quiet_from` to `quiet_to`.
    #[serde(default)]
    pub quiet_hours: bool,
    /// Minutes into the day the quiet hours start (22:00 by default).
    #[serde(default = "default_quiet_from")]
    pub quiet_from: u16,
    /// Minutes into the day they end (07:00 by default).
    #[serde(default = "default_quiet_to")]
    pub quiet_to: u16,
    /// The Device health page's Cleanup rows the person ticked (their
    /// keys, `vanta_health::cleanup::What::key`); none yet: the rows
    /// Windows 11's Temporary files page ticks.
    #[serde(default)]
    pub clean_ticked: Option<Vec<String>>,
    /// Downloads go once untouched this many days (Storage Sense's
    /// choices: 1, 14, 30, 60).
    #[serde(default = "default_clean_download_days")]
    pub clean_download_days: u16,
    /// The drives' health and the errors Windows logged checked once a week
    /// (off by default; `apps/vanta/src/home/health_weekly.rs`).
    #[serde(default)]
    pub health_weekly: bool,
    /// Whether the CPU's temperature and power are read through the PawnIO
    /// kernel driver (off by default; a file from before the choice keeps
    /// it on). Off: nothing of VANTA's opens the driver, and those two
    /// readings stay empty; everything else works the same.
    #[serde(default = "default_true")]
    pub cpu_driver: bool,
    /// Whether to send notifications when a WARNING threshold is crossed.
    #[serde(default = "default_true")]
    pub notify_on_warn: bool,
    /// Whether to send notifications when a CRITICAL threshold is crossed.
    #[serde(default = "default_true")]
    pub notify_on_crit: bool,
    /// Which microphone its shortcut and the tray mute (#425): a Windows
    /// endpoint id from `microphone::list`, or `None` for the one Windows
    /// uses for calls (also the fallback when the chosen one isn't connected).
    #[serde(default)]
    pub microphone_device: Option<String>,
    /// Whether muting or unmuting the microphone shows a notification (#425).
    #[serde(default = "default_true")]
    pub microphone_notify: bool,
    /// The user was told what processing the microphone changes in Windows'
    /// sound, and said yes (`06` M1): said once.
    #[serde(default)]
    pub microphone_told: bool,
    /// The shortcuts that another program held when VANTA started, which the
    /// user was told of: once for each, while it is held.
    #[serde(default)]
    pub shortcuts_told: Vec<String>,
    /// The microphone's page shows every stage as a module, not five
    /// sliders (`06` M5).
    #[serde(default)]
    pub microphone_studio: bool,
    /// The version of VANTA whose effect was last heard at work (`06` M7):
    /// another one is tried first.
    #[serde(default)]
    pub microphone_seen: String,
    /// A toast says it when the user speaks and the microphone is muted
    /// (`06` M6), while VANTA works on it.
    #[serde(default = "default_true")]
    pub microphone_muted_alert: bool,
    /// The global shortcuts' chords, or off (#569); a file without them
    /// gets the chords from before (`Shortcuts::default`).
    #[serde(default)]
    pub shortcuts: Shortcuts,
    /// Show the dashboard (the panels of live readings) on the desktop. Off
    /// by default: VANTA then lives in the tray, with the overlay, the
    /// Control Center and Settings a click or a shortcut away.
    #[serde(default)]
    pub dashboard_enabled: bool,
    /// Open each visible panel as its own frameless window instead of one portrait window.
    #[serde(default)]
    pub floating_mode: bool,
    /// Scale factor for floating panel windows in the range [0.4, 2.0].
    #[serde(default = "default_floating_panel_scale")]
    pub floating_panel_scale: f64,
    /// Last known screen position for each floating panel, keyed by panel
    /// key — the active profile's (#599).
    #[serde(default)]
    pub panel_layouts: HashMap<String, PanelLayout>,
    /// The floating panels' positions of the other Control Center profiles
    /// (#599), keyed by profile id. Kept
    /// beside the profile's look, not in it: positions change by dragging,
    /// not in the Control Center's edit with its preview and Revert.
    #[serde(default)]
    pub profile_panel_layouts: HashMap<String, HashMap<String, PanelLayout>>,
    /// Schema version used to detect and apply one-time migrations.
    /// 0 = legacy flat threshold fields (pre-map), 1 = the thresholds map,
    /// 2 = the instant replay's lighter defaults (`migrate_v1_capture`),
    /// 3 = the overlay's warning colours off, 4 = the recorder's presets
    /// (`migrate_v3_capture`).
    #[serde(default)]
    pub settings_version: u8,
    /// User's preferred GPU device name for stable display when multiple GPUs are available.
    /// If set and the GPU exists, that GPU will be displayed. Otherwise, auto-selection by load is used.
    #[serde(default)]
    pub preferred_gpu: Option<String>,
    /// Window z-layer mode: `"normal"`, `"on_top"` (always on top), `"behind"`
    /// (HWND_BOTTOM), or `"wallpaper"` (reparented into the desktop WorkerW layer
    /// via the `vanta-wallpaper` host process — survives Win+D).
    #[serde(default = "default_window_layer")]
    pub window_layer: String,
    /// When true, floating panel windows cannot be moved by dragging.
    #[serde(default)]
    pub floating_panels_locked: bool,
    /// Number of days to retain finished, unpinned recording sessions before automatic pruning.
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u32,
    /// Fill the whole monitor in non-floating mode; panels keep their size, the
    /// dashboard background fills the rest.
    #[serde(default)]
    pub fullscreen_mode: bool,
    /// Vertical placement of the panel stack when fullscreen: `"top"` | `"center"`.
    #[serde(default = "default_fullscreen_align")]
    pub fullscreen_align: String,
    /// When true, the non-floating (landscape/portrait) dashboard window is pinned:
    /// it cannot be dragged and its position is restored from `pinned_positions`
    /// across restarts instead of auto-targeting the matching monitor.
    #[serde(default)]
    pub dashboard_pinned: bool,
    /// Pinned window position `[x, y]` for the non-floating dashboard, keyed by
    /// dashboard profile (positions differ per profile/monitor).
    #[serde(default)]
    pub pinned_positions: HashMap<String, [i32; 2]>,
    /// Screen position `[x, y]` for the wallpaper-mode host window. Captured from
    /// the main window when switching into wallpaper mode (so the user positions it
    /// in a normal layer, then switches), and used by the `vanta-wallpaper` host
    /// instead of centring on the monitor. `None` until first set.
    #[serde(default)]
    pub wallpaper_position: Option<[i32; 2]>,
    /// User-specified PSU rated wattage for the System Power panel bar scale.
    /// `None` = automatic reference (500 W desktop / 120 W laptop).
    #[serde(default)]
    pub psu_watts: Option<u16>,
    /// Ordered list of metric keys shown in Overlay mode (see `overlay.rs`).
    #[serde(default = "default_overlay_metrics")]
    pub overlay_metrics: Vec<String>,
    /// Overlay column count: `0` = every metric on one row, otherwise 1..=6
    /// columns filled row by row (1 = a vertical list).
    #[serde(default)]
    pub overlay_columns: u8,
    /// Overlay screen anchor: `"top-center"` (default, against the top edge
    /// like a notch) | `"top-left"` | `"top-right"` | `"bottom-left"` |
    /// `"bottom-right"` | `"free"` (user-dragged, see `overlay_position`).
    #[serde(default = "default_overlay_anchor")]
    pub overlay_anchor: String,
    /// Margin in px from the anchored corner. Unused when `overlay_anchor == "free"`.
    #[serde(default = "default_overlay_margin")]
    pub overlay_margin: i32,
    /// Screen position `[x, y]` for a free-dragged overlay. `None` until first set.
    #[serde(default)]
    pub overlay_position: Option<[i32; 2]>,
    /// Overlay content scale factor.
    #[serde(default = "default_overlay_scale")]
    pub overlay_scale: f64,
    /// Overlay window alpha in the range [0.0, 1.0]. Independent of `opacity`,
    /// which controls the non-overlay dashboard window.
    #[serde(default = "default_overlay_opacity")]
    pub overlay_opacity: f64,
    /// Draw a background card behind overlay text. When false, text renders
    /// directly over whatever is beneath it (the per-pixel-alpha stack).
    #[serde(default = "default_true")]
    pub overlay_background: bool,
    /// When true, mouse clicks pass through the overlay window. Applied
    /// immediately when toggled (tray, hotkey, or Settings), independent of
    /// the Settings dialog's Save/Cancel flow.
    #[serde(default)]
    pub overlay_click_through: bool,
    /// The background's shape: `"notch"` (default: flat against the screen
    /// edge, rounded at the other side, flaring into the edge) | `"pill"` |
    /// `"rounded"` | `"square"`. `overlay_background` off draws none.
    #[serde(default = "default_overlay_shape")]
    pub overlay_shape: String,
    /// The background's colour (RGB); its alpha is `overlay_opacity`.
    #[serde(default)]
    pub overlay_color: [u8; 3],
    /// Corner radius of the background, at scale 1.
    #[serde(default = "default_overlay_radius")]
    pub overlay_radius: f32,
    /// Size of the notch's flare into the screen edge, at scale 1.
    #[serde(default = "default_overlay_flare")]
    pub overlay_flare: f32,
    /// A thin outline in the accent colour around the background.
    #[serde(default)]
    pub overlay_outline: bool,
    /// When the overlay shows: `"always"` | `"fullscreen"` (only while a
    /// full-screen program — usually a game — is in front).
    #[serde(default = "default_overlay_show_when")]
    pub overlay_show_when: String,
    /// Keep the overlay out of screenshots, recordings and streams.
    #[serde(default = "default_true")]
    pub overlay_hide_from_capture: bool,
    /// The screen it sits on: 0 the main one, otherwise the n-th screen
    /// from the left.
    #[serde(default)]
    pub overlay_monitor: u8,
    /// The colour of the overlay's text (RGB); white by default.
    #[serde(default = "default_overlay_text_color")]
    pub overlay_text_color: [u8; 3],
    /// Draw the overlay's text in a bold cut.
    #[serde(default = "default_true")]
    pub overlay_bold: bool,
    /// Values past their warning or critical level turn amber or red, and
    /// a critical one edges the overlay in red. Off unless asked for.
    #[serde(default)]
    pub overlay_state_colors: bool,
    /// A video as the desktop background, played by `vanta-video`
    /// behind the desktop icons (and behind the dashboard in wallpaper mode).
    #[serde(default)]
    pub video_wallpaper_enabled: bool,
    /// The video file; empty until one is chosen.
    #[serde(default)]
    pub video_wallpaper_path: String,
    /// How the video fills the screen: `"fill"` (default, cropped to cover)
    /// | `"fit"` (whole video, bars) | `"stretch"` | `"center"` (its own size).
    #[serde(default = "default_video_fit")]
    pub video_wallpaper_fit: String,
    /// Which screens play it: `"all"` (default) | `"main"`.
    #[serde(default = "default_video_screens")]
    pub video_wallpaper_screens: String,
    /// The video's sound; off by default.
    #[serde(default = "default_true")]
    pub video_wallpaper_muted: bool,
    #[serde(default = "default_video_volume")]
    pub video_wallpaper_volume: f64,
    /// Playback speed, 0.25 to 2.
    #[serde(default = "default_video_speed")]
    pub video_wallpaper_speed: f64,
    /// Most frames drawn a second; 0 = the video's own rate.
    #[serde(default)]
    pub video_wallpaper_fps_cap: u32,
    /// Pause while a full-screen program (usually a game) is in front.
    #[serde(default = "default_true")]
    pub video_wallpaper_pause_fullscreen: bool,
    /// Pause while a maximised window covers every screen it plays on.
    #[serde(default = "default_true")]
    pub video_wallpaper_pause_covered: bool,
    /// Pause while the PC runs on battery.
    #[serde(default = "default_true")]
    pub video_wallpaper_pause_battery: bool,
    /// Darkens the video, 0 (none) to 0.8, so desktop icons and the
    /// dashboard stay readable.
    #[serde(default)]
    pub video_wallpaper_dim: f64,
    /// Picture backgrounds at full quality: Windows otherwise re-saves a
    /// JPEG background at 85 %, which blurs fine detail and bands gradients.
    #[serde(default = "default_true")]
    pub wallpaper_full_quality: bool,
    /// A picture background shown darker by this much (0–0.8).
    #[serde(default)]
    pub picture_dim: f64,
    /// The island (`04` S4): the overlay's plate opens into a panel of
    /// pages (`island`); in 0.1.0 the notch at the top centre that opened
    /// to show the music, the volume and saved clips.
    #[serde(default = "default_true")]
    pub island_enabled: bool,
    /// The mouse wheel over the taskbar changes the volume.
    #[serde(default = "default_true")]
    pub tweak_volume_wheel: bool,
    /// The taskbar's look: "normal", "clear", "blur" or "acrylic".
    #[serde(default = "default_taskbar_style")]
    pub taskbar_style: String,
    /// The VANTA bar in the Windows taskbar's place (`04` S1.1): Windows'
    /// one hidden while it is on, untouched while it is off.
    #[serde(default)]
    pub vanta_bar: bool,
    /// The bar's Search, Task View and Widgets buttons (`04` S1.6): each
    /// shows while Windows' taskbar settings show it and this is on.
    #[serde(default = "default_true")]
    pub bar_search: bool,
    /// The bar shows a Start button.
    #[serde(default = "default_true")]
    pub bar_start: bool,
    #[serde(default = "default_true")]
    pub bar_task_view: bool,
    #[serde(default = "default_true")]
    pub bar_widgets: bool,
    /// The bar's hidden icons stay behind an arrow, as Windows' taskbar has
    /// them; off, every icon of the notification area stands on the bar.
    #[serde(default)]
    pub bar_tray_arrow: bool,
    /// Those icons larger than Windows'.
    #[serde(default)]
    pub bar_tray_large: bool,
    /// How the bar arranges what it shows (`04` S1.7): "windows" (as
    /// Windows' taskbar), "centred" (one group in the middle), "split"
    /// (three islands) or "custom" (`bar_zones`).
    #[serde(default = "default_bar_layout")]
    pub bar_layout: String,
    /// The custom layout: what each of the bar's three zones holds, in
    /// order (empty until it is first edited).
    #[serde(default)]
    pub bar_zones: BarZones,
    /// The bar floats: inset from the screen's edges, its corners rounded.
    #[serde(default)]
    pub bar_floating: bool,
    /// The screen edge the bar is on: "bottom" or "top".
    #[serde(default = "default_bar_edge")]
    pub bar_edge: String,
    /// Which way the bar runs: "windows" (as Windows' taskbar does, which
    /// its display language says), "left" or "right" (from there).
    #[serde(default = "default_bar_direction")]
    pub bar_direction: String,
    /// The bar's look by parts (`04` S1.8).
    #[serde(default)]
    pub bar_look: crate::bar_look::BarLook,
    /// The look of every app's icon (`07` P1.6).
    #[serde(default)]
    pub app_look: crate::app_look::AppLook,
    /// The look last put on the apps' shortcuts, named as its files are
    /// (`AppLook::key`): Auto is put on again when Windows' mode no longer
    /// gives it.
    #[serde(default)]
    pub app_look_drawn: Option<String>,
    /// The Desktop page's own choices (`07` P3.1).
    #[serde(default)]
    pub desktop: crate::desktop::Desktop,
    /// VANTA's clock (`04` S2).
    #[serde(default)]
    pub clock: crate::clock::Clock,
    /// VANTA's weather (`04` S3).
    #[serde(default)]
    pub weather: crate::weather::Weather,
    /// VANTA's performance overlay (`04` S5); a file without it gets
    /// 0.1.0's overlay choices (`overlay::Overlay::from_old`).
    #[serde(default = "crate::overlay::Overlay::unset")]
    pub overlay: crate::overlay::Overlay,
    /// VANTA's island (`04` S4); whether it is on is `island_enabled`.
    #[serde(default)]
    pub island: crate::island::Island,
    /// The theme behind the island, the notch, the overlay's and the
    /// clock's plates (`04` S6).
    #[serde(default)]
    pub themes: crate::theme::Themes,
    /// VANTA's accent (`04` S7, a kit's; `07` P8, General's); none: its own
    /// violet.
    #[serde(default)]
    pub accent: Option<crate::bar_look::Rgb>,
    /// The accent is taken from Windows' wallpaper, and again from the next
    /// one (`07` P8); `accent` stays the one chosen.
    #[serde(default)]
    pub accent_from_wallpaper: bool,
    /// The wallpaper's colour as last read.
    #[serde(default)]
    pub wallpaper_accent: Option<crate::bar_look::Rgb>,
    /// The background of VANTA's settings window (`02` §8): its own colour,
    /// or one of the five glasses.
    #[serde(default = "default_window_glass")]
    pub window_glass: crate::bar_look::Glass,
    /// Alt + drag moves a window from anywhere in it.
    #[serde(default)]
    pub tweak_alt_drag: bool,
    /// Ctrl + Shift + wheel over a window changes how see-through it is.
    #[serde(default)]
    pub tweak_wheel_opacity: bool,
    /// The Start button hidden from the taskbar (Windows 10; the Windows
    /// key still opens Start).
    #[serde(default)]
    pub tweak_hide_start: bool,
    /// A middle click on a taskbar button closes that app's window.
    #[serde(default)]
    pub tweak_middle_close: bool,
    /// The taskbar slides away only while a window fills its screen.
    #[serde(default)]
    pub tweak_hide_filled: bool,
    /// A double click on an empty spot of the desktop hides or shows its
    /// icons.
    #[serde(default)]
    pub tweak_desktop_double: bool,
    /// The games that have a profile of their own (`game_profiles`).
    #[serde(default)]
    pub game_profiles: Vec<crate::game_profiles::GameProfile>,
    /// What a running game's profile replaced, put back when it closes.
    #[serde(default)]
    pub game_profile_before: Option<crate::game_profiles::Before>,
    /// Instant replay: the last `capture_seconds` are kept, ready to save.
    #[serde(default)]
    pub capture_replay: bool,
    /// How far back the replay reaches, seconds.
    #[serde(default = "default_capture_seconds")]
    pub capture_seconds: u32,
    /// How videos are made: "performance", "balanced", "quality", or
    /// "custom": as the next ones say, up to `capture_key_seconds`.
    #[serde(default = "default_capture_preset")]
    pub capture_preset: String,
    /// "h264", "hevc" or "av1".
    #[serde(default = "default_capture_codec")]
    pub capture_codec: String,
    /// Frames a second; 0 = as many as the screen shows.
    #[serde(default = "default_capture_fps")]
    pub capture_fps: u32,
    /// Videos taller than this are scaled down; 0 = the screen's size.
    #[serde(default = "default_capture_max_height")]
    pub capture_max_height: u32,
    /// What the encoder keeps to: "cq" (one quality, `capture_cq`), "cbr"
    /// (`capture_bitrate` every second) or "vbr" (about that much).
    #[serde(default = "default_capture_rate")]
    pub capture_rate: String,
    /// 1 (the best) to 51.
    #[serde(default = "default_capture_cq")]
    pub capture_cq: u8,
    /// Megabits a second.
    #[serde(default = "default_capture_bitrate")]
    pub capture_bitrate: u32,
    /// A key frame at least this often, seconds.
    #[serde(default = "default_capture_key_seconds")]
    pub capture_key_seconds: u32,
    /// A screen in HDR is recorded in HDR; off, its light is brought down
    /// to what every screen shows. No part of the presets.
    #[serde(default)]
    pub capture_hdr: bool,
    /// Before `capture_preset`: "standard", "high" or "best". Read once by
    /// `migrate_v3_capture`.
    #[serde(default, skip_serializing)]
    pub capture_quality: String,
    /// What the PC plays is recorded with the picture.
    #[serde(default = "default_true")]
    pub capture_sound: bool,
    /// What of it: "all", "game" (only the game recorded) or "but"
    /// (everything but `capture_left_out`).
    #[serde(default = "default_capture_listen")]
    pub capture_listen: String,
    /// The programs whose sound is left out, by their paths.
    #[serde(default)]
    pub capture_left_out: Vec<String>,
    /// The PC's level in recordings, 0.1–2.
    #[serde(default = "default_one")]
    pub capture_volume: f32,
    /// The mouse pointer is recorded.
    #[serde(default = "default_true")]
    pub capture_cursor: bool,
    /// The webcam is in a corner of recordings: which one (Windows' name for
    /// it; empty: the first), its corner ("tl", "tr", "bl", "br"), its size
    /// ("small", "medium", "large"), whether it is a circle, and mirrored.
    #[serde(default)]
    pub capture_webcam: bool,
    #[serde(default)]
    pub capture_webcam_link: String,
    #[serde(default = "default_capture_webcam_corner")]
    pub capture_webcam_corner: String,
    #[serde(default = "default_capture_webcam_size")]
    pub capture_webcam_size: String,
    #[serde(default)]
    pub capture_webcam_circle: bool,
    #[serde(default)]
    pub capture_webcam_mirror: bool,
    /// Mouse clicks, and the keys pressed, are shown in recordings of a
    /// screen.
    #[serde(default)]
    pub capture_clicks: bool,
    #[serde(default)]
    pub capture_keys: bool,
    /// The microphone is recorded with the PC's sound.
    #[serde(default = "default_true")]
    pub capture_mic: bool,
    /// The microphone's level in recordings, 0.1–2.
    #[serde(default = "default_one")]
    pub capture_mic_volume: f32,
    /// The PC and the microphone are kept in sound tracks of their own too,
    /// after the mix.
    #[serde(default = "default_true")]
    pub capture_apart: bool,
    /// Where clips and screenshots go; empty = Videos\VANTA.
    #[serde(default)]
    pub capture_folder: String,
    /// The kind of file a video is: "mp4" or "mkv".
    #[serde(default = "default_capture_container")]
    pub capture_container: String,
    /// What a file's name begins with: "app" or "date".
    #[serde(default = "default_capture_names")]
    pub capture_names: String,
    /// Whether it is a clip, a recording or a screenshot is in its name.
    #[serde(default = "default_true")]
    pub capture_names_kind: bool,
    /// Each game's files are in a folder of its own.
    #[serde(default = "default_true")]
    pub capture_folders: bool,
    /// The kind of file a screenshot is: "png", "jpg" or "webp".
    #[serde(default = "default_capture_shot_kind")]
    pub capture_shot_kind: String,
    /// A screenshot of a screen in HDR has its light too, in a second file.
    #[serde(default)]
    pub capture_shot_hdr: bool,
    /// A screenshot goes on the clipboard too.
    #[serde(default = "default_true")]
    pub capture_shot_copy: bool,
    /// So many seconds are counted down before a recording begins (0:
    /// none), and it goes on in another file after so many minutes (0:
    /// never).
    #[serde(default)]
    pub capture_countdown: u32,
    #[serde(default)]
    pub capture_split: u32,
    /// Recordings begin and end by themselves, with these apps.
    #[serde(default)]
    pub capture_record_auto: bool,
    #[serde(default)]
    pub capture_record_apps: Vec<String>,
    /// A red dot is on the screen while a recording runs.
    #[serde(default)]
    pub capture_dot: bool,
    /// Windows' do not disturb is on while a recording runs.
    #[serde(default)]
    pub capture_quiet: bool,
    /// Pictures are taken from inside these games, by their programs
    /// (experimental; nothing in a build without it).
    #[serde(default)]
    pub capture_inside: bool,
    #[serde(default)]
    pub capture_inside_apps: Vec<String>,
    /// The newest so many GB, and the last so many days, of what was saved
    /// are kept, favourites always; 0: all of it.
    #[serde(default)]
    pub capture_keep_gb: u32,
    #[serde(default)]
    pub capture_keep_days: u32,
    /// Before `capture_keep`: the replay kept in memory instead of on the
    /// drive. Read once by `migrate_v1_capture`.
    #[serde(default, skip_serializing)]
    pub capture_in_memory: bool,
    /// When the instant replay captures: "games" (only while a game is in
    /// front; nothing runs on the desktop), "apps" (only while one of
    /// `capture_apps` is) or "always".
    #[serde(default = "default_capture_when")]
    pub capture_when: String,
    /// The programs the replay is for with "apps", by their paths.
    #[serde(default)]
    pub capture_apps: Vec<String>,
    /// Where the replay is kept: "auto" (memory while it fits under
    /// `capture_memory_mb`, the drive otherwise), "memory" or "drive".
    #[serde(default = "default_capture_keep")]
    pub capture_keep: String,
    /// The most memory the replay may use, MB.
    #[serde(default = "default_capture_memory_mb")]
    pub capture_memory_mb: u32,
    /// The folder a replay kept on the drive is written to; empty = none
    /// was chosen: VANTA's own data folder where that is on the only drive,
    /// else memory alone.
    #[serde(default)]
    pub capture_buffer_folder: String,
    /// Which screen is captured: 0 = the main one.
    #[serde(default)]
    pub capture_monitor: u8,
    /// What is captured, as the recorder names it (`screen:`, `part:`);
    /// empty: the game in front, or else the screen the pointer is on.
    #[serde(default)]
    pub capture_source: String,
    /// The part of a screen last chosen to be captured, for each app (its
    /// file name, lower case; empty: the desktop).
    #[serde(default)]
    pub capture_parts: std::collections::BTreeMap<String, ScreenPart>,
    /// Notices (saved, recording, screenshot) shown in the screen's corner.
    #[serde(default = "default_true")]
    pub capture_notices: bool,
    /// The colour filter laid over the whole screen (the capture panel's
    /// "Game filters").
    #[serde(default)]
    pub screen_filter: ScreenFilter,
    /// Whether the overlay is currently shown, as an independent add-on
    /// window that coexists with whatever `window_layer`/`floating_mode` the
    /// main dashboard is in — not a `window_layer` value itself. Applied
    /// immediately when toggled (tray, hotkey, or Settings), same as
    /// `overlay_click_through` and for the same reason (it can be flipped
    /// from outside the Settings dialog while it's open).
    #[serde(default)]
    pub overlay_enabled: bool,
    /// The dashboard look of each Control Center profile (#305), keyed by
    /// profile id. The current settings are the active profile's look; a
    /// switch stores them in the outgoing profile and loads the incoming one
    ///.
    #[serde(default)]
    pub profile_looks: HashMap<String, ProfileLook>,
    /// Id of the profile the current look belongs to.
    #[serde(default)]
    pub look_profile: Option<String>,
    /// The active profile's desktop background (#306); `None` = Windows'
    /// own. Part of the profile's look.
    #[serde(default)]
    pub desktop_background: Option<DesktopBackground>,
    /// Windows' own background, kept the first time a profile replaced it
    /// and put back in a profile without one.
    #[serde(default)]
    pub desktop_background_before: Option<DesktopBackground>,

    // ---- Legacy migration shims (schema version 0) --------------------------
    // These fields existed in older settings files as eight flat values.
    // They are read from disk but never written back (`skip_serializing`).
    // `load_settings` copies them into `thresholds` exactly once, then bumps
    // `settings_version` to 1 so the migration never re-runs.
    #[serde(default, skip_serializing)]
    warning_cpu_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    critical_cpu_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    warning_gpu_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    critical_gpu_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    warning_ram_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    critical_ram_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    warning_disk_temp: Option<u8>,
    #[serde(default, skip_serializing)]
    critical_disk_temp: Option<u8>,

    // Pre-`overlay_columns` layout (`"horizontal"` | `"vertical"` | `"grid"`),
    // read once by `migrate_overlay_layout` and never written back.
    #[serde(default, skip_serializing)]
    overlay_layout: Option<String>,
}

fn default_alert_cooldown_secs() -> u64 {
    60
}

fn default_alert_kinds() -> Vec<String> {
    crate::alerts::ON_BY_DEFAULT
        .iter()
        .map(|k| k.key().to_owned())
        .collect()
}

fn default_quiet_from() -> u16 {
    22 * 60
}

fn default_quiet_to() -> u16 {
    7 * 60
}

/// Storage Sense's longest choice: the one that keeps the most.
fn default_clean_download_days() -> u16 {
    60
}

fn default_true() -> bool {
    true
}

fn default_panel_spacing() -> u8 {
    6
}

fn default_floating_panel_scale() -> f64 {
    1.0
}

fn default_theme() -> String {
    "dark-cyan".to_string()
}

fn default_log_retention_days() -> u32 {
    7
}

fn default_window_layer() -> String {
    "normal".to_string()
}

fn default_fullscreen_align() -> String {
    "center".to_string()
}

fn default_overlay_metrics() -> Vec<String> {
    vec![
        "fps".to_string(),
        "cpu_load".to_string(),
        "cpu_temp".to_string(),
        "gpu_load".to_string(),
        "gpu_temp".to_string(),
        "ram_pct".to_string(),
    ]
}

fn default_overlay_anchor() -> String {
    "top-center".to_string()
}

fn default_overlay_margin() -> i32 {
    16
}

fn default_overlay_shape() -> String {
    "notch".to_string()
}

fn default_overlay_radius() -> f32 {
    14.0
}

fn default_overlay_flare() -> f32 {
    10.0
}

fn default_overlay_text_color() -> [u8; 3] {
    [255, 255, 255]
}

fn default_taskbar_style() -> String {
    "normal".to_string()
}

fn default_bar_layout() -> String {
    "windows".to_string()
}

fn default_bar_direction() -> String {
    "windows".to_owned()
}

fn default_bar_edge() -> String {
    "bottom".to_string()
}

/// What the bar's three zones hold in its custom layout, each in order
/// from the leading edge: the elements' names (`04` S1.7).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarZones {
    pub leading: Vec<String>,
    pub centre: Vec<String>,
    pub trailing: Vec<String>,
}

fn default_one() -> f32 {
    1.0
}

fn default_capture_seconds() -> u32 {
    180
}

fn default_capture_when() -> String {
    "games".to_string()
}

fn default_capture_keep() -> String {
    "auto".to_string()
}

fn default_capture_memory_mb() -> u32 {
    4096
}

fn default_capture_container() -> String {
    "mp4".to_string()
}

fn default_capture_webcam_corner() -> String {
    "br".into()
}
fn default_capture_webcam_size() -> String {
    "medium".into()
}
fn default_capture_shot_kind() -> String {
    "png".into()
}

fn default_capture_names() -> String {
    "app".to_string()
}

fn default_capture_listen() -> String {
    "all".to_string()
}

fn default_capture_preset() -> String {
    "balanced".to_string()
}

fn default_capture_codec() -> String {
    "h264".to_string()
}

fn default_capture_fps() -> u32 {
    60
}

fn default_capture_max_height() -> u32 {
    1440
}

fn default_capture_rate() -> String {
    "cq".to_string()
}

fn default_capture_cq() -> u8 {
    24
}

fn default_capture_bitrate() -> u32 {
    20
}

fn default_capture_key_seconds() -> u32 {
    2
}

fn default_video_fit() -> String {
    "fill".to_string()
}

fn default_video_screens() -> String {
    "all".to_string()
}

fn default_video_volume() -> f64 {
    0.5
}

fn default_video_speed() -> f64 {
    1.0
}

fn default_overlay_show_when() -> String {
    "always".to_string()
}

fn default_overlay_scale() -> f64 {
    1.0
}

fn default_overlay_opacity() -> f64 {
    0.85
}

fn default_opacity() -> f64 {
    0.55
}

fn default_model_name() -> String {
    String::new()
}

fn default_dashboard_profile() -> String {
    "portrait-xl".to_string()
}

fn default_visible_panels() -> Vec<String> {
    vec![
        "header".to_string(),
        "clock".to_string(),
        "cpu".to_string(),
        "gpu".to_string(),
        "ram".to_string(),
        "net".to_string(),
        "disk".to_string(),
    ]
}

impl Settings {
    /// The accent VANTA shows: the wallpaper's while it is taken from it
    /// (the one chosen until that is read), else the one chosen.
    pub fn accent_now(&self) -> Option<crate::bar_look::Rgb> {
        if self.accent_from_wallpaper {
            self.wallpaper_accent.or(self.accent)
        } else {
            self.accent
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            opacity: default_opacity(),
            theme: default_theme(),
            model_name: default_model_name(),
            dashboard_profile: default_dashboard_profile(),
            always_on_top: false,
            visible_panels: default_visible_panels(),
            compact_panels: Vec::new(),
            spectrum_fps: 0,
            spectrum_style: SpectrumStyle::default(),
            spectrum_color: SpectrumColor::default(),
            panel_spacing: default_panel_spacing(),
            autostart_enabled: false,
            tour_due: false,
            last_seen_version: String::new(),
            update_channel: UpdateChannel::Stable,
            update_checks: true,
            icon_library: true,
            language: default_language(),
            appearance: default_appearance(),
            interface_scale: default_interface_scale(),
            ui_font: String::new(),
            digits: default_digits(),
            motion: default_motion(),
            thresholds: default_thresholds(),
            alert_cooldown_secs: default_alert_cooldown_secs(),
            notifications: true,
            quiet_in_games: true,
            quiet_while_recording: true,
            quiet_but_critical: true,
            alert_kinds: default_alert_kinds(),
            quiet_fullscreen: true,
            quiet_hours: false,
            quiet_from: default_quiet_from(),
            quiet_to: default_quiet_to(),
            clean_ticked: None,
            clean_download_days: default_clean_download_days(),
            health_weekly: false,
            cpu_driver: false,
            notify_on_warn: true,
            notify_on_crit: true,
            microphone_device: None,
            microphone_notify: true,
            microphone_told: false,
            shortcuts_told: Vec::new(),
            microphone_studio: false,
            microphone_seen: String::new(),
            microphone_muted_alert: true,
            shortcuts: Shortcuts::default(),
            dashboard_enabled: false,
            floating_mode: false,
            floating_panel_scale: default_floating_panel_scale(),
            panel_layouts: HashMap::new(),
            profile_panel_layouts: HashMap::new(),
            settings_version: 4, // New installs start at current version — no migration needed.
            preferred_gpu: None,
            window_layer: default_window_layer(),
            floating_panels_locked: false,
            log_retention_days: default_log_retention_days(),
            fullscreen_mode: false,
            fullscreen_align: default_fullscreen_align(),
            dashboard_pinned: false,
            pinned_positions: HashMap::new(),
            wallpaper_position: None,
            psu_watts: None,
            overlay_metrics: default_overlay_metrics(),
            overlay_columns: 0,
            overlay_anchor: default_overlay_anchor(),
            overlay_margin: default_overlay_margin(),
            overlay_position: None,
            overlay_scale: default_overlay_scale(),
            overlay_opacity: default_overlay_opacity(),
            overlay_background: true,
            overlay_click_through: false,
            overlay_shape: default_overlay_shape(),
            overlay_color: [0, 0, 0],
            overlay_radius: default_overlay_radius(),
            overlay_flare: default_overlay_flare(),
            overlay_outline: false,
            overlay_show_when: default_overlay_show_when(),
            overlay_hide_from_capture: true,
            overlay_monitor: 0,
            overlay_text_color: default_overlay_text_color(),
            overlay_bold: true,
            overlay_state_colors: false,
            video_wallpaper_enabled: false,
            video_wallpaper_path: String::new(),
            video_wallpaper_fit: default_video_fit(),
            video_wallpaper_screens: default_video_screens(),
            video_wallpaper_muted: true,
            video_wallpaper_volume: default_video_volume(),
            video_wallpaper_speed: default_video_speed(),
            video_wallpaper_fps_cap: 0,
            video_wallpaper_pause_fullscreen: true,
            video_wallpaper_pause_covered: true,
            video_wallpaper_pause_battery: true,
            video_wallpaper_dim: 0.0,
            wallpaper_full_quality: true,
            picture_dim: 0.0,
            island_enabled: true,
            tweak_volume_wheel: true,
            taskbar_style: default_taskbar_style(),
            vanta_bar: false,
            bar_search: true,
            bar_start: true,
            bar_task_view: true,
            bar_widgets: true,
            bar_tray_arrow: false,
            bar_tray_large: false,
            bar_layout: default_bar_layout(),
            bar_zones: BarZones::default(),
            bar_floating: false,
            bar_edge: default_bar_edge(),
            bar_direction: default_bar_direction(),
            bar_look: crate::bar_look::BarLook::default(),
            app_look: crate::app_look::AppLook::default(),
            app_look_drawn: None,
            desktop: crate::desktop::Desktop::default(),
            clock: crate::clock::Clock::default(),
            weather: crate::weather::Weather::default(),
            overlay: crate::overlay::Overlay::default(),
            island: crate::island::Island::default(),
            themes: crate::theme::Themes::default(),
            accent: None,
            accent_from_wallpaper: false,
            wallpaper_accent: None,
            window_glass: default_window_glass(),
            tweak_alt_drag: false,
            tweak_wheel_opacity: false,
            tweak_hide_start: false,
            tweak_middle_close: false,
            tweak_hide_filled: false,
            tweak_desktop_double: false,
            game_profiles: Vec::new(),
            game_profile_before: None,
            capture_replay: false,
            capture_seconds: default_capture_seconds(),
            capture_preset: default_capture_preset(),
            capture_codec: default_capture_codec(),
            capture_fps: default_capture_fps(),
            capture_rate: default_capture_rate(),
            capture_cq: default_capture_cq(),
            capture_bitrate: default_capture_bitrate(),
            capture_key_seconds: default_capture_key_seconds(),
            capture_hdr: false,
            capture_quality: String::new(),
            capture_max_height: default_capture_max_height(),
            capture_sound: true,
            capture_listen: default_capture_listen(),
            capture_left_out: Vec::new(),
            capture_volume: 1.0,
            capture_cursor: true,
            capture_webcam: false,
            capture_webcam_link: String::new(),
            capture_webcam_corner: default_capture_webcam_corner(),
            capture_webcam_size: default_capture_webcam_size(),
            capture_webcam_circle: false,
            capture_webcam_mirror: false,
            capture_clicks: false,
            capture_keys: false,
            capture_mic: true,
            capture_mic_volume: 1.0,
            capture_apart: true,
            capture_folder: String::new(),
            capture_container: default_capture_container(),
            capture_names: default_capture_names(),
            capture_names_kind: true,
            capture_folders: true,
            capture_shot_kind: default_capture_shot_kind(),
            capture_shot_hdr: false,
            capture_shot_copy: true,
            capture_countdown: 0,
            capture_split: 0,
            capture_record_auto: false,
            capture_record_apps: Vec::new(),
            capture_dot: false,
            capture_quiet: false,
            capture_inside: false,
            capture_inside_apps: Vec::new(),
            capture_keep_gb: 0,
            capture_keep_days: 0,
            capture_in_memory: false,
            capture_when: default_capture_when(),
            capture_apps: Vec::new(),
            capture_keep: default_capture_keep(),
            capture_memory_mb: default_capture_memory_mb(),
            capture_buffer_folder: String::new(),
            capture_monitor: 0,
            capture_source: String::new(),
            capture_parts: std::collections::BTreeMap::new(),
            capture_notices: true,
            screen_filter: ScreenFilter::default(),
            overlay_enabled: false,
            profile_looks: HashMap::new(),
            look_profile: None,
            desktop_background: None,
            desktop_background_before: None,
            warning_cpu_temp: None,
            critical_cpu_temp: None,
            warning_gpu_temp: None,
            critical_gpu_temp: None,
            warning_ram_temp: None,
            critical_ram_temp: None,
            warning_disk_temp: None,
            critical_disk_temp: None,
            overlay_layout: None,
        }
    }
}

/// How the Now Playing spectrum is drawn (#732). An unknown name (a newer
/// version's style) reads as plain bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpectrumStyle {
    #[default]
    Bars,
    Peaks,
    Mirror,
    Neon,
    Mountain,
    Led,
    Dots,
    Stars,
    Scope,
    Ring,
    Pulse,
}

impl SpectrumStyle {
    /// Every style, in the order the Control Center lists them.
    pub const ALL: [Self; 11] = [
        Self::Bars,
        Self::Peaks,
        Self::Mirror,
        Self::Neon,
        Self::Mountain,
        Self::Led,
        Self::Dots,
        Self::Stars,
        Self::Scope,
        Self::Ring,
        Self::Pulse,
    ];
}

/// The spectrum's colour (#732): the theme's accent, or a cyan–violet–pink
/// gradient from low to high notes. An unknown name reads as the accent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpectrumColor {
    #[default]
    Accent,
    Gradient,
}

/// Reads an enum by its lower-case name, the default for any other.
fn lenient_enum<'de, D, T>(d: D, all: &[T]) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Copy + Default + Serialize,
{
    let name = String::deserialize(d).unwrap_or_default();
    Ok(all
        .iter()
        .copied()
        .find(|v| {
            serde_json::to_value(v)
                .ok()
                .and_then(|j| j.as_str().map(str::to_owned))
                == Some(name.clone())
        })
        .unwrap_or_default())
}

impl<'de> Deserialize<'de> for SpectrumStyle {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        lenient_enum(d, &Self::ALL)
    }
}

impl<'de> Deserialize<'de> for SpectrumColor {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        lenient_enum(d, &[Self::Accent, Self::Gradient])
    }
}

// --- Dashboard look per Control Center profile (#305) ---------------------

/// What a Control Center profile holds of the app's own settings: how the
/// dashboard looks (floating or not, and the floating panels' size, #599),
/// the overlay's content, the alert thresholds and the desktop background. A
/// profile always holds all of them. Everything else (window layer,
/// display profile, overlay placement, notifications, start-up, …) applies
/// to the whole app and stays out of profiles.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileLook {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    #[serde(default = "default_visible_panels")]
    pub visible_panels: Vec<String>,
    #[serde(default)]
    pub compact_panels: Vec<String>,
    /// `Settings::spectrum_fps`; 0 in a look saved before it existed.
    #[serde(default)]
    pub spectrum_fps: u8,
    #[serde(default)]
    pub spectrum_style: SpectrumStyle,
    #[serde(default)]
    pub spectrum_color: SpectrumColor,
    #[serde(default)]
    pub overlay_enabled: bool,
    #[serde(default = "default_overlay_metrics")]
    pub overlay_metrics: Vec<String>,
    #[serde(default)]
    pub overlay_columns: u8,
    #[serde(default = "default_thresholds")]
    pub thresholds: HashMap<String, ComponentThresholds>,
    #[serde(default)]
    pub desktop_background: Option<DesktopBackground>,
    /// Floating panels or the fixed dashboard (#599). `None` in a look
    /// saved before it was part of the profile: the mode is left as it is,
    /// so nobody's floating panels turn off at the first switch.
    #[serde(default)]
    pub floating_mode: Option<bool>,
    /// The floating panels' size (#599); `None` as for `floating_mode`.
    #[serde(default)]
    pub floating_panel_scale: Option<f64>,
}

/// Maps the old `overlayLayout` onto `overlay_columns`: vertical → 1 column,
/// horizontal → one row (0), grid → the column count it used to compute
/// (⌈√metrics⌉). Idempotent: the old field is never written back, so the
/// next persist drops it.
fn migrate_overlay_layout(s: &mut Settings) {
    if let Some(layout) = s.overlay_layout.take() {
        s.overlay_columns = match layout.as_str() {
            "vertical" => 1,
            "grid" => (s.overlay_metrics.len() as f64)
                .sqrt()
                .ceil()
                .clamp(1.0, 6.0) as u8,
            _ => 0,
        };
    }
}

/// A file without the new overlay's section: 0.1.0's choices become it.
fn migrate_overlay(s: &mut Settings) {
    if s.overlay.version == 0 {
        s.overlay = crate::overlay::Overlay::from_old(&crate::overlay::Old {
            metrics: &s.overlay_metrics,
            anchor: &s.overlay_anchor,
            shape: &s.overlay_shape,
            columns: s.overlay_columns,
            scale: s.overlay_scale,
            monitor: s.overlay_monitor,
            show_when: &s.overlay_show_when,
            hide_from_capture: s.overlay_hide_from_capture,
        });
        // A game whose profile had no overlay has none over it.
        for p in &s.game_profiles {
            if p.parts.overlay.as_ref().is_some_and(|o| !o.enabled) {
                s.overlay.set_compat(&p.exe, crate::overlay::Compat::Off);
            }
        }
    }
}

// --- File I/O --------------------------------------------------------------

pub fn settings_path(dir: &Path) -> PathBuf {
    dir.join("vanta-settings.json")
}

/// The settings files that are there and could be neither read nor kept
/// beside: nothing is written over them.
static UNREAD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn set_unread(path: &Path, unread: bool) {
    let mut all = UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|p| p != path);
    if unread {
        all.push(path.to_owned());
    }
}

/// A file's bytes. Another program (a backup, a virus scanner) may hold it
/// for a moment.
fn read_patiently(path: &Path) -> std::io::Result<Vec<u8>> {
    for _ in 0..20 {
        match fs::read(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            read => return read,
        }
    }
    fs::read(path)
}

/// The text an editor may have saved the settings as: UTF-8 or, with its
/// mark, UTF-16 (Windows PowerShell's `>`). `false`: some letters are none
/// and are not kept.
fn text_of(raw: &[u8]) -> (String, bool) {
    let wide = |of: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = raw[2..].as_chunks::<2>().0.iter().map(|b| of(*b)).collect();
        match String::from_utf16(&units) {
            Ok(text) => (text, true),
            Err(_) => (String::from_utf16_lossy(&units), false),
        }
    };
    match raw {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => match std::str::from_utf8(raw) {
            Ok(text) => (text.trim_start_matches('\u{feff}').to_owned(), true),
            Err(_) => (String::from_utf8_lossy(raw).into_owned(), false),
        },
    }
}

/// The settings in `json`, as every place reads them: for each other kind
/// of source the compiler would write the whole reader once more, close to
/// a megabyte each time.
pub fn read_settings(json: &[u8]) -> serde_json::Result<Settings> {
    serde_json::from_slice(json)
}

pub fn load_settings(dir: &Path) -> Settings {
    // On parse/read failure, return defaults to keep startup robust.
    let path = settings_path(dir);
    let keep = |raw: &[u8]| {
        // The next save overwrites the file: keep it as it was (#676).
        let kept = write_whole(path.with_extension("json.corrupt"), raw).is_ok();
        set_unread(&path, !kept);
        if kept {
            "the file is kept as vanta-settings.json.corrupt"
        } else {
            "the file cannot be kept beside, so nothing is saved over it"
        }
    };
    let read = read_patiently(&path).map(|raw| (text_of(&raw), raw));
    let mut settings = match read {
        Ok(((text, whole), raw)) => match read_settings(text.as_bytes()) {
            Ok(s) => {
                if whole {
                    set_unread(&path, false);
                } else {
                    let note = keep(&raw);
                    crate::debug::log_error(dir, &format!("settings: not UTF-8; {note}"));
                }
                s
            }
            Err(e) => {
                let kept = keep(&raw);
                let (s, dropped) = parse_field_by_field(&text);
                let note = match dropped {
                    None => "not JSON, using defaults".to_string(),
                    Some(d) => format!("using defaults for {}", d.join(", ")),
                };
                crate::debug::log_error(
                    dir,
                    &format!("settings: parse error — {e}, {note}; {kept}"),
                );
                s
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            set_unread(&path, false);
            first_settings(chosen())
        }
        Err(e) => {
            set_unread(&path, true);
            crate::debug::log_error(
                dir,
                &format!("settings: read error — {e}, using defaults and saving nothing"),
            );
            Settings::default()
        }
    };

    // Migrate always_on_top bool → window_layer string (pre-1.24 settings files).
    // window_layer defaults to "normal", so if an old file had always_on_top: true
    // and no window_layer field, we promote it to "on_top" here.
    if settings.window_layer == default_window_layer() && settings.always_on_top {
        settings.window_layer = "on_top".to_string();
    }
    // Keep always_on_top in sync so main.rs startup reads the right value.
    settings.always_on_top = settings.window_layer == "on_top";

    migrate_overlay_layout(&mut settings);
    migrate_overlay(&mut settings);
    settings.bar_look.bring_up();
    drop_unread_thresholds(&mut settings);

    // One-time migration from schema version 0 (flat threshold fields) to
    // version 1 (thresholds map). Runs once, then persists the new format.
    if settings.settings_version < 4 {
        if settings.settings_version == 0 {
            migrate_v0_thresholds(&mut settings);
        }
        if settings.settings_version < 2 {
            migrate_v1_capture(&mut settings);
        }
        // Version 3: the overlay's warning colours start off; they were on
        // for everyone before, never chosen. Turning them on again stays.
        if settings.settings_version < 3 {
            settings.overlay_state_colors = false;
        }
        migrate_v3_capture(&mut settings);
        settings.settings_version = 4;
        // Persist immediately so the migration is not repeated on the next launch.
        // Failures are non-fatal: the migrated settings are held in memory and
        // will be written again the next time the user saves settings — but log it
        // so a recurring migration (e.g. a read-only appdata dir) is diagnosable.
        if let Err(e) = persist_settings(dir, &settings) {
            crate::debug::log_error(dir, &format!("settings: migration persist failed — {e}"));
        }
    }

    settings
}

/// Levels for readings VANTA has no source for (`07` P6): the memory's and
/// the drives' temperatures, which only 0.1.0's readings gave.
const NO_SOURCE: [&str; 2] = ["ram", "disk"];

fn drop_unread_thresholds(settings: &mut Settings) {
    settings
        .thresholds
        .retain(|k, _| !NO_SOURCE.contains(&k.as_str()));
}

/// What the installer leaves for a first start, in VANTA's own key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chosen {
    /// The CPU driver was asked for.
    pub driver: bool,
    /// VANTA's taskbar in place of Windows'.
    pub taskbar: bool,
    /// The language picked in it; "auto" when none was.
    pub language: Option<String>,
}

/// The settings of a first start: the defaults with what was chosen in the
/// installer, and the tour still to be shown.
fn first_settings(chosen: Chosen) -> Settings {
    Settings {
        cpu_driver: chosen.driver,
        vanta_bar: chosen.taskbar,
        language: chosen.language.unwrap_or_else(default_language),
        tour_due: true,
        ..Settings::default()
    }
}

/// The values the installer leaves its choices in, under `Software\VANTA`
/// (HKLM for everyone on the PC, HKCU for one person).
pub const INSTALLER_LANGUAGE: &str = "Language";
pub const INSTALLER_DRIVER: &str = "CpuDriver";
pub const INSTALLER_TASKBAR: &str = "Taskbar";

/// What the installer left on this PC: this person's own VANTA before
/// everyone's. 0.1.0's installer was a 32-bit program: its key may be in
/// the other view.
fn chosen() -> Chosen {
    #[cfg(windows)]
    {
        use winreg::enums::{
            HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
        };
        [
            (HKEY_CURRENT_USER, KEY_WOW64_64KEY),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
            (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        ]
        .into_iter()
        .filter_map(|(hive, view)| {
            winreg::RegKey::predef(hive)
                .open_subkey_with_flags(r"Software\VANTA", KEY_READ | view)
                .ok()
        })
        // The key may be there for something else (the shell's settings).
        .find(|key| key.get_raw_value("InstallDir").is_ok())
        .map(|key| chosen_in(&key))
        .unwrap_or_default()
    }
    #[cfg(not(windows))]
    Chosen::default()
}

/// The installer's choices in `key`.
#[cfg(windows)]
pub fn chosen_in(key: &winreg::RegKey) -> Chosen {
    let on = |name: &str| key.get_value::<u32, _>(name).is_ok_and(|v| v == 1);
    Chosen {
        driver: on(INSTALLER_DRIVER),
        taskbar: on(INSTALLER_TASKBAR),
        language: key
            .get_value::<String, _>(INSTALLER_LANGUAGE)
            .ok()
            .filter(|l| matches!(l.as_str(), "auto" | "ar" | "en")),
    }
}

/// The settings from a file that doesn't parse as a whole: each top-level
/// field is taken when the defaults with that one field from the file still
/// parse, so one value this build doesn't know — e.g. an update channel a
/// newer build added — costs only that setting (#676). What the file does
/// not have is as in any file without it, not as in a new install. Also
/// returns the fields left at their defaults; `None` when the file isn't a
/// JSON object.
fn parse_field_by_field(raw: &str) -> (Settings, Option<Vec<String>>) {
    let Ok(serde_json::Value::Object(file)) = serde_json::from_str(raw) else {
        return (Settings::default(), None);
    };
    let read = |all: &serde_json::Value| read_settings(all.to_string().as_bytes());
    let bare = read_settings(b"{}").unwrap_or_default();
    let mut merged = serde_json::to_value(bare).unwrap_or_default();
    let mut dropped = Vec::new();
    for (key, value) in file {
        let mut candidate = merged.clone();
        candidate[&key] = value.clone();
        if read(&candidate).is_ok() {
            merged[&key] = value;
        } else {
            dropped.push(key);
        }
    }
    (read(&merged).unwrap_or_default(), Some(dropped))
}

/// Copies schema-version-0 flat threshold fields into the `thresholds` map.
///
/// If at least one flat field was set, the user's values are preserved exactly.
/// If all flat fields are `None` (either never configured or explicitly cleared),
/// default thresholds are applied so the dashboard starts with sensible alert
/// levels rather than all alerts silently disabled.
/// The instant replay as it was before version 2 wrote to the system drive
/// all day, at up to twenty minutes of high quality. Once: a replay longer
/// than five minutes becomes the new default length, the old default
/// quality becomes the new one ("best", chosen on purpose, stays), and
/// "keep it in memory" carries over to where the replay is kept. The
/// Capture page shows what each length and quality costs, to choose again.
fn migrate_v1_capture(s: &mut Settings) {
    if s.capture_seconds > 300 {
        s.capture_seconds = default_capture_seconds();
    }
    if s.capture_quality == "high" {
        s.capture_quality = "standard".to_string();
    }
    if s.capture_in_memory {
        s.capture_keep = "memory".to_string();
        s.capture_in_memory = false;
    }
}

/// Before version 4 there were three qualities, a frame rate and a height;
/// now there are presets (`05` C2). What was left as it came, and "best" by
/// itself, become a preset; anything else was chosen, and is kept as
/// "custom".
fn migrate_v3_capture(s: &mut Settings) {
    let was = std::mem::take(&mut s.capture_quality);
    s.capture_cq = match was.as_str() {
        "best" => 19,
        "high" => 21,
        _ => default_capture_cq(),
    };
    let as_it_came = s.capture_fps == default_capture_fps()
        && [0, default_capture_max_height()].contains(&s.capture_max_height);
    let preset = match was.as_str() {
        "best" if as_it_came => "quality",
        "" | "standard" if as_it_came => {
            // Where "custom" starts from is what "balanced" is.
            s.capture_max_height = default_capture_max_height();
            "balanced"
        }
        _ => "custom",
    };
    s.capture_preset = preset.to_string();
}

type Listener = Box<dyn Fn() + Send + Sync>;

static LISTENERS: std::sync::Mutex<Vec<Listener>> = std::sync::Mutex::new(Vec::new());

/// Has `f` called each time the settings the app runs on change
/// ([`changed`]). It may run on any thread, with the settings held: it
/// should do no more than wake whoever acts on them.
pub fn on_change(f: impl Fn() + Send + Sync + 'static) {
    LISTENERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(Box::new(f));
}

/// Tells the listeners the running settings changed. [`persist_settings`]
/// does it by itself; a change that is live before it is written (a
/// preview) calls this.
pub fn changed() {
    for f in LISTENERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
    {
        f();
    }
}

fn migrate_v0_thresholds(s: &mut Settings) {
    let candidates = [
        ("cpu", s.warning_cpu_temp, s.critical_cpu_temp),
        ("gpu", s.warning_gpu_temp, s.critical_gpu_temp),
    ];
    let any_configured = candidates
        .iter()
        .any(|(_, w, c)| w.is_some() || c.is_some());
    if any_configured {
        for (key, warn, crit) in candidates {
            s.thresholds
                .insert(key.to_string(), ComponentThresholds { warn, crit });
        }
    } else {
        s.thresholds = default_thresholds();
    }
}

/// Writes `content` to `path` via an adjacent `.tmp` file that is renamed into
/// place. On the same filesystem, `rename` is atomic, so a hard shutdown
/// mid-write leaves either the old file intact or the new file complete —
/// never a truncated or partially-written result. The data is flushed to
/// disk before the rename (#680): without it a power cut can leave the
/// renamed file empty, its contents still only in the cache.
pub(crate) fn atomic_write(path: &std::path::Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    file.write_all(content.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// Writes a file whole or not at all, for anything VANTA must be able to
/// read back (what Windows looked like before a change, above all): the
/// bytes go to a file beside it, are flushed to the disk, and take the
/// name only then. A crash or a power cut leaves the old file or the new
/// one, never half of one.
pub fn write_whole(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    use std::io::Write;
    let path = path.as_ref();
    let mut name = path
        .file_name()
        .map(std::ffi::OsString::from)
        .unwrap_or_default();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let written = fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(bytes.as_ref())?;
        file.sync_all()
    });
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

pub fn persist_settings(dir: &Path, settings: &Settings) -> Result<(), String> {
    let path = settings_path(dir);
    // What `settings` are from is not what the file says.
    if UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&path)
    {
        return Err("the settings there could not be read".to_owned());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    atomic_write(&path, &json)?;
    changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_is_written_whole_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("before.json");
        super::write_whole(&path, b"first").unwrap();
        super::write_whole(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["before.json"]);
        // A folder that is not there: an error, and the old file untouched.
        assert!(super::write_whole(dir.path().join("no").join("x.json"), b"x").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
    }

    #[test]
    fn a_filter_from_before_loads_without_its_look() {
        let f: super::ScreenFilter =
            serde_json::from_str(r#"{"on":true,"preset":"sepia","contrast":1.2}"#).unwrap();
        assert!(f.on);
        assert!((f.contrast - 1.2).abs() < 1e-6);
        assert!((f.red - 1.0).abs() < 1e-6);
    }

    #[test]
    fn panel_spacing_is_six_unless_set() {
        assert_eq!(super::Settings::default().panel_spacing, 6);
        // A file from before #606 has none: the layout from before.
        let s: super::Settings = serde_json::from_str(r#"{"settingsVersion":1}"#).unwrap();
        assert_eq!(s.panel_spacing, 6);
    }

    use super::atomic_write;

    #[test]
    fn atomic_write_creates_file_with_correct_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        atomic_write(&path, r#"{"ok":true}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"ok":true}"#);
    }

    #[test]
    fn atomic_write_leaves_no_tmp_file_on_success() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        atomic_write(&path, "{}").unwrap();
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn atomic_write_overwrites_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        atomic_write(&path, r#"{"v":1}"#).unwrap();
        atomic_write(&path, r#"{"v":2}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"v":2}"#);
    }

    #[test]
    fn atomic_write_replaces_stale_tmp_from_previous_crash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        // Simulate a .tmp left behind by a previous hard-killed write.
        std::fs::write(path.with_extension("json.tmp"), "corrupted").unwrap();
        atomic_write(&path, r#"{"recovered":true}"#).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            r#"{"recovered":true}"#
        );
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn default_thresholds_have_no_battery_keys() {
        let t = super::default_thresholds();
        assert!(!t.contains_key("battery"));
        assert!(!t.contains_key("battery_power"));
    }

    /// A v0 settings file as it would deserialize: empty `thresholds` map, the
    /// legacy flat fields read from disk, version still 0.
    fn v0_settings() -> super::Settings {
        let mut s = super::Settings::default();
        s.thresholds.clear();
        s.settings_version = 0;
        s
    }

    #[test]
    fn migrate_preserves_user_values_when_any_flat_field_is_set() {
        let mut s = v0_settings();
        s.warning_cpu_temp = Some(72);
        // critical_cpu_temp and every other flat field stay None.
        super::migrate_v0_thresholds(&mut s);

        let cpu = s.thresholds.get("cpu").expect("cpu key");
        assert_eq!(cpu.warn, Some(72), "user warn value must survive migration");
        assert_eq!(
            cpu.crit, None,
            "unset flat field maps to None, not a default"
        );

        // The other components are still inserted, with their (None) flat values —
        // defaults are NOT injected once any field was configured.
        let gpu = s.thresholds.get("gpu").expect("gpu key");
        assert_eq!(gpu.warn, None);
        assert_eq!(gpu.crit, None);
    }

    #[test]
    fn migrate_applies_defaults_when_all_flat_fields_are_none() {
        let mut s = v0_settings();
        super::migrate_v0_thresholds(&mut s);
        let defaults = super::default_thresholds();
        assert_eq!(
            s.thresholds.get("cpu"),
            defaults.get("cpu"),
            "unconfigured v0 install must inherit default cpu thresholds"
        );
        assert_eq!(s.thresholds.get("disk"), defaults.get("disk"));
    }

    /// The settings that differ between `a` and `b`, by name with both
    /// values (empty: the same).
    fn differing(a: &super::Settings, b: &super::Settings) -> Vec<String> {
        let (a, b) = (
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap(),
        );
        let (a, b) = (a.as_object().unwrap(), b.as_object().unwrap());
        a.iter()
            .filter(|(k, v)| b.get(*k) != Some(v))
            .map(|(k, v)| {
                format!(
                    "{k}: {v} / {}",
                    b.get(k).unwrap_or(&serde_json::Value::Null)
                )
            })
            .collect()
    }

    use proptest::strategy::Strategy as _;

    #[test]
    fn the_look_is_the_users_choice_or_windows_own() {
        assert!(super::wants_dark("dark", false));
        assert!(!super::wants_dark("light", true));
        assert!(super::wants_dark("auto", true));
        assert!(!super::wants_dark("auto", false));
        // Anything not known follows Windows.
        assert!(super::wants_dark("", true));
    }

    #[test]
    fn the_interface_scale_stays_within_what_the_windows_fit() {
        assert_eq!(super::interface_scale(1.0), 1.0);
        assert_eq!(super::interface_scale(9.0), 1.5);
        assert_eq!(super::interface_scale(0.1), 0.85);
        assert_eq!(super::interface_scale(f64::NAN), 1.0);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]

        /// Whatever is chosen, saving and reading again gives the very
        /// same settings, and reading a second time changes nothing.
        #[test]
        fn settings_saved_and_read_again_are_the_same(
            opacity in (5u32..=100).prop_map(|p| f64::from(p) / 100.0),
            model_name in "\\PC{0,24}",
            language in proptest::sample::select(vec!["en", "ar", "auto"]),
            on_top in proptest::bool::ANY,
            flags in proptest::collection::vec(proptest::bool::ANY, 6),
            cooldown in 0u64..100_000,
            capture_seconds in 15u32..3600,
            microphone in proptest::option::of("\\PC{0,16}"),
            warn in proptest::option::of(0u8..=120),
            crit in proptest::option::of(0u8..=120),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let mut s = super::Settings {
                opacity,
                model_name,
                language: language.to_owned(),
                window_layer: if on_top { "on_top" } else { "normal" }.to_owned(),
                always_on_top: on_top,
                notifications: flags[0],
                quiet_in_games: flags[1],
                cpu_driver: flags[2],
                overlay_state_colors: flags[3],
                notify_on_warn: flags[4],
                notify_on_crit: flags[5],
                alert_cooldown_secs: cooldown,
                capture_seconds,
                microphone_device: microphone,
                ..super::Settings::default()
            };
            s.thresholds.insert("cpu".to_owned(), super::ComponentThresholds { warn, crit });

            super::persist_settings(dir.path(), &s).unwrap();
            let first = super::load_settings(dir.path());
            proptest::prop_assert_eq!(differing(&first, &s), Vec::<String>::new());
            let second = super::load_settings(dir.path());
            proptest::prop_assert_eq!(differing(&second, &first), Vec::<String>::new());
        }

        /// A settings file from any earlier version is brought up to the
        /// current one once: reading it again gives the same settings,
        /// and the user's own values in it are kept.
        #[test]
        fn an_old_settings_file_is_brought_up_once_and_keeps_what_was_chosen(
            version in 0u8..=3,
            model_name in "[A-Za-z0-9 ]{0,16}",
            colours in proptest::option::of(proptest::bool::ANY),
            capture_seconds in proptest::option::of(15u32..3000),
            old_warn in proptest::option::of(40u8..=110),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let mut file = serde_json::json!({ "settingsVersion": version, "modelName": model_name });
            if let Some(c) = colours {
                file["overlayStateColors"] = c.into();
            }
            if let Some(secs) = capture_seconds {
                file["captureSeconds"] = secs.into();
            }
            if let Some(w) = old_warn {
                file["warningCpuTemp"] = w.into();
            }
            std::fs::write(super::settings_path(dir.path()), file.to_string()).unwrap();

            let first = super::load_settings(dir.path());
            proptest::prop_assert_eq!(first.settings_version, 4);
            proptest::prop_assert_eq!(&first.model_name, &model_name);
            // Warning colours: off for every file from before version 3,
            // and as chosen from then on.
            let expected = if version < 3 { false } else { colours.unwrap_or(false) };
            proptest::prop_assert_eq!(first.overlay_state_colors, expected);
            if version == 0 {
                if let Some(w) = old_warn {
                    proptest::prop_assert_eq!(first.thresholds.get("cpu").and_then(|t| t.warn), Some(w));
                }
            }
            let second = super::load_settings(dir.path());
            proptest::prop_assert_eq!(differing(&second, &first), Vec::<String>::new());
        }
    }

    #[test]
    fn warning_colours_are_off_on_a_new_install_and_turned_off_once_for_old_files() {
        assert!(!super::Settings::default().overlay_state_colors);
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(&path, r#"{"settingsVersion":2,"overlayStateColors":true}"#).unwrap();
        let s = super::load_settings(dir.path());
        assert!(!s.overlay_state_colors);
        assert_eq!(s.settings_version, 4);
        // Chosen again after the change, it stays.
        std::fs::write(&path, r#"{"settingsVersion":3,"overlayStateColors":true}"#).unwrap();
        assert!(super::load_settings(dir.path()).overlay_state_colors);
    }

    #[test]
    fn a_first_start_uses_the_cpu_driver_only_when_the_installer_was_told_so() {
        let first = |driver, language: Option<&str>| {
            super::first_settings(super::Chosen {
                driver,
                taskbar: false,
                language: language.map(str::to_owned),
            })
        };
        assert!(first(true, None).cpu_driver);
        assert!(!first(false, None).cpu_driver);
        // Off by default, but a file from before the choice keeps it.
        assert!(!super::Settings::default().cpu_driver);
        let old: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(old.cpu_driver);
        // Nobody chose a language: Windows' display language.
        assert_eq!(first(false, None).language, "auto");
        assert_eq!(
            (old.language.as_str(), old.bar_direction.as_str()),
            ("auto", "windows")
        );
        assert_eq!(first(false, Some("en")).language, "en");
    }

    /// The tour belongs to a first start: a file from before it has none.
    #[test]
    fn a_first_start_takes_the_installer_s_taskbar_and_shows_the_tour() {
        let first = super::first_settings(super::Chosen {
            taskbar: true,
            ..super::Chosen::default()
        });
        assert!(first.vanta_bar && first.tour_due);
        let old: super::Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.tour_due && !old.vanta_bar);
    }

    #[test]
    fn load_settings_reads_a_file_saved_with_a_byte_order_mark() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(
            &path,
            "\u{feff}{\"settingsVersion\":1,\"modelName\":\"My rig\"}",
        )
        .unwrap();

        let s = super::load_settings(dir.path());

        assert_eq!(s.model_name, "My rig");
        assert!(!path.with_extension("json.corrupt").exists());
    }

    /// #676: a value this build doesn't know (here an update channel added
    /// by a newer build) used to fail the whole file, and the next save
    /// overwrote every setting with defaults.
    /// Windows PowerShell's `>` and Notepad's "Unicode" write UTF-16.
    #[test]
    fn a_file_in_utf_16_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let text = r#"{"language":"ar"}"#;
        let units = || std::iter::once(0xFEFF).chain(text.encode_utf16());
        let little: Vec<u8> = units().flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = units().flat_map(u16::to_be_bytes).collect();
        for bytes in [little, big] {
            std::fs::write(super::settings_path(dir.path()), bytes).unwrap();
            assert_eq!(super::load_settings(dir.path()).language, "ar");
        }
    }

    /// One letter that is not UTF-8 costs that letter, not every setting.
    #[test]
    fn a_letter_that_is_none_does_not_lose_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        let mut bytes = br#"{"language":"ar","note":"caf"#.to_vec();
        bytes.extend_from_slice(b"\xE9\"}");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(super::load_settings(dir.path()).language, "ar");
        let kept = std::fs::read(path.with_extension("json.corrupt")).unwrap();
        assert_eq!(kept, bytes);
    }

    /// Another program holds the file: VANTA starts with the usual settings,
    /// and does not write those over the person's.
    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(&path, r#"{"language":"ar"}"#).unwrap();
        let mut how = std::fs::OpenOptions::new();
        let held = how.read(true).share_mode(0).open(&path).unwrap();
        let s = super::load_settings(dir.path());
        drop(held);
        assert!(super::persist_settings(dir.path(), &s).is_err());
        let there = std::fs::read_to_string(&path).unwrap();
        assert_eq!(there, r#"{"language":"ar"}"#);
        // Read again, it is saved again.
        let s = super::load_settings(dir.path());
        assert_eq!(s.language, "ar");
        super::persist_settings(dir.path(), &s).unwrap();
    }

    /// What a damaged file does not have is what any file without it has.
    #[test]
    fn a_damaged_file_is_not_taken_for_a_new_install() {
        let bare: super::Settings = serde_json::from_str("{}").unwrap();
        let (s, dropped) = super::parse_field_by_field(r#"{"language": 5}"#);
        assert_eq!(dropped, Some(vec!["language".to_owned()]));
        let json = |s: &super::Settings| serde_json::to_value(s).unwrap();
        assert_eq!(json(&s), json(&bare));
    }

    #[test]
    fn load_settings_keeps_the_other_fields_when_one_does_not_parse() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        let raw =
            r#"{"settingsVersion":1,"modelName":"My rig","opacity":0.5,"updateChannel":"nightly"}"#;
        std::fs::write(&path, raw).unwrap();

        let s = super::load_settings(dir.path());

        assert_eq!(s.model_name, "My rig");
        assert_eq!(s.opacity, 0.5);
        assert_eq!(s.update_channel, super::UpdateChannel::Stable);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.corrupt")).unwrap(),
            raw,
            "the file as it was is kept"
        );
    }

    #[test]
    fn load_settings_keeps_a_copy_of_a_file_that_is_not_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(&path, "{\"modelName\": \"My rig\"").unwrap();

        let s = super::load_settings(dir.path());

        assert_eq!(s.model_name, super::Settings::default().model_name);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("json.corrupt")).unwrap(),
            "{\"modelName\": \"My rig\""
        );
    }

    #[test]
    fn load_settings_writes_no_copy_of_a_file_that_parses() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(&path, r#"{"settingsVersion":1,"modelName":"My rig"}"#).unwrap();

        assert_eq!(super::load_settings(dir.path()).model_name, "My rig");
        assert!(!path.with_extension("json.corrupt").exists());
    }

    #[test]
    fn load_settings_bumps_version_and_does_not_re_migrate() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        // A minimal v0 file: version 0 plus one legacy flat field.
        // Settings uses #[serde(rename_all = "camelCase")], so keys are camelCase.
        std::fs::write(&path, r#"{"settingsVersion":0,"warningCpuTemp":81}"#).unwrap();

        let first = super::load_settings(dir.path());
        assert_eq!(
            first.settings_version, 4,
            "migration must bump version to the current one"
        );
        assert_eq!(
            first.thresholds.get("cpu").and_then(|t| t.warn),
            Some(81),
            "flat value must be copied into the thresholds map"
        );

        // The migration must have been persisted, so a second load sees the
        // current version and the same value without re-running the migration.
        let second = super::load_settings(dir.path());
        assert_eq!(second.settings_version, 4);
        assert_eq!(second.thresholds.get("cpu").and_then(|t| t.warn), Some(81));
    }

    #[test]
    fn a_heavy_replay_from_before_version_2_becomes_the_light_default_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(
            &path,
            r#"{"settingsVersion":1,"captureReplay":true,"captureSeconds":1200,"captureQuality":"high","captureInMemory":true}"#,
        )
        .unwrap();
        let s = super::load_settings(dir.path());
        assert!(s.capture_replay);
        assert_eq!(s.capture_seconds, 180);
        assert_eq!(s.capture_preset, "balanced");
        assert_eq!(s.capture_keep, "memory");
        assert_eq!(s.capture_when, "games");

        // Chosen again afterwards, it stays as chosen.
        let mut again = s;
        again.capture_seconds = 1200;
        again.capture_preset = "custom".into();
        again.capture_cq = 12;
        super::persist_settings(dir.path(), &again).unwrap();
        let s = super::load_settings(dir.path());
        assert_eq!(
            (s.capture_seconds, s.capture_preset.as_str(), s.capture_cq),
            (1200, "custom", 12)
        );
    }

    #[test]
    fn the_three_qualities_become_presets_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        let read = |of: &str| {
            std::fs::write(&path, format!(r#"{{"settingsVersion":3{of}}}"#)).unwrap();
            let s = super::load_settings(dir.path());
            let kept = std::fs::read_to_string(&path).unwrap();
            assert!(!kept.contains("captureQuality"), "read once");
            (
                s.capture_preset,
                s.capture_cq,
                s.capture_fps,
                s.capture_max_height,
            )
        };
        let is = |p: &str, cq, fps, height| (p.to_owned(), cq, fps, height);
        assert_eq!(read(""), is("balanced", 24, 60, 1440));
        let old = |quality: &str, fps: u32, height: u32| {
            format!(
                r#","captureQuality":"{quality}","captureFps":{fps},"captureMaxHeight":{height}"#
            )
        };
        assert_eq!(read(&old("standard", 60, 0)), is("balanced", 24, 60, 1440));
        assert_eq!(read(&old("best", 60, 0)), is("quality", 19, 60, 0));
        assert_eq!(read(&old("high", 60, 0)), is("custom", 21, 60, 0));
        assert_eq!(read(&old("standard", 30, 720)), is("custom", 24, 30, 720));
        assert_eq!(read(&old("best", 120, 1080)), is("custom", 19, 120, 1080));
    }

    #[test]
    fn a_short_replay_and_the_best_quality_are_left_as_chosen() {
        let mut s = super::Settings {
            capture_seconds: 120,
            capture_quality: "best".into(),
            ..super::Settings::default()
        };
        super::migrate_v1_capture(&mut s);
        assert_eq!(
            (s.capture_seconds, s.capture_quality.as_str()),
            (120, "best")
        );
        assert_eq!(s.capture_keep, "auto");
    }

    #[test]
    fn saving_the_settings_tells_the_listeners() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static CALLS: AtomicU32 = AtomicU32::new(0);
        super::on_change(|| {
            CALLS.fetch_add(1, Ordering::Relaxed);
        });
        let dir = tempfile::tempdir().unwrap();
        let before = CALLS.load(Ordering::Relaxed);
        super::persist_settings(dir.path(), &super::Settings::default()).unwrap();
        assert!(CALLS.load(Ordering::Relaxed) > before);
    }

    #[test]
    fn load_settings_promotes_legacy_always_on_top_to_window_layer() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        // A pre-1.24 file: always_on_top set, no window_layer field at all.
        std::fs::write(&path, r#"{"settingsVersion":1,"alwaysOnTop":true}"#).unwrap();

        let s = super::load_settings(dir.path());
        assert_eq!(
            s.window_layer, "on_top",
            "legacy always_on_top:true must promote the default window_layer to on_top"
        );
        assert!(
            s.always_on_top,
            "always_on_top must stay in sync with the resolved layer"
        );
    }

    #[test]
    fn load_settings_respects_explicit_window_layer_over_always_on_top() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        // A modern file: an explicit non-default layer must win, and always_on_top is
        // re-derived from it (false here, since the layer is wallpaper, not on_top).
        std::fs::write(
            &path,
            r#"{"settingsVersion":1,"windowLayer":"wallpaper","alwaysOnTop":true}"#,
        )
        .unwrap();

        let s = super::load_settings(dir.path());
        assert_eq!(
            s.window_layer, "wallpaper",
            "an explicit window_layer must not be overwritten by the legacy promotion"
        );
        assert!(
            !s.always_on_top,
            "always_on_top must be re-derived from the layer (wallpaper => false)"
        );
    }

    #[test]
    fn load_settings_defaults_overlay_fields_when_absent_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        // A settings file predating the overlay fields entirely.
        std::fs::write(&path, r#"{"settingsVersion":1}"#).unwrap();

        let s = super::load_settings(dir.path());
        assert_eq!(s.overlay_metrics, super::default_overlay_metrics());
        assert_eq!(
            s.overlay_columns, 0,
            "one row, like the old horizontal default"
        );
        assert_eq!(s.overlay_anchor, "top-center");
        assert_eq!(s.overlay_margin, 16);
        assert_eq!(s.overlay_position, None);
        assert_eq!(s.overlay_scale, 1.0);
        assert_eq!(s.overlay_opacity, 0.85);
        assert!(s.overlay_background);
        assert!(!s.overlay_click_through);
        assert!(!s.overlay_enabled);
    }

    #[test]
    fn a_settings_file_from_before_569_keeps_the_old_shortcuts() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(&path, r#"{"settingsVersion":1,"microphoneNotify":false}"#).unwrap();

        let s = super::load_settings(dir.path());
        assert!(!s.microphone_notify, "the file was read, not replaced");
        assert_eq!(s.shortcuts, super::Shortcuts::default());
    }

    #[test]
    fn changed_shortcuts_survive_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = super::Settings::default();
        s.shortcuts.microphone = None;
        s.shortcuts.overlay = crate::shortcut::Shortcut::parse("Ctrl+Shift+F10");
        super::persist_settings(dir.path(), &s).unwrap();

        assert_eq!(super::load_settings(dir.path()).shortcuts, s.shortcuts);
    }

    #[test]
    fn persist_then_load_round_trips_overlay_metrics_order() {
        let dir = tempfile::tempdir().unwrap();
        let s = super::Settings {
            overlay_metrics: vec![
                "gpu_temp".to_string(),
                "cpu_load".to_string(),
                "net_ping".to_string(),
            ],
            ..super::Settings::default()
        };
        super::persist_settings(dir.path(), &s).unwrap();

        let loaded = super::load_settings(dir.path());
        assert_eq!(loaded.overlay_metrics, s.overlay_metrics);
    }

    #[test]
    fn a_file_from_0_1_0_gets_its_overlay_choices_once() {
        use crate::overlay::{Metric, Place, Template};
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        std::fs::write(
            &path,
            r#"{"settingsVersion":1,"overlayMetrics":["gpu_load","fps"],"overlayAnchor":"top-right","overlayShape":"pill","overlayScale":1.25}"#,
        )
        .unwrap();
        let mut s = super::load_settings(dir.path());
        assert_eq!(s.overlay.metrics, vec![Metric::Gpu, Metric::Fps]);
        assert_eq!(
            (s.overlay.template, s.overlay.place),
            (Template::Island, Place::TopRight)
        );
        assert_eq!(s.overlay.scale, 125);
        // Saved, the section is the user's: 0.1.0's fields no longer change it.
        s.overlay.metrics = vec![Metric::Clock];
        s.overlay_metrics = vec!["cpu_load".into()];
        super::persist_settings(dir.path(), &s).unwrap();
        assert_eq!(
            super::load_settings(dir.path()).overlay.metrics,
            vec![Metric::Clock]
        );
        // A new install starts from the defaults.
        assert_eq!(
            super::Settings::default().overlay,
            crate::overlay::Overlay::default()
        );
    }

    #[test]
    fn a_game_whose_profile_had_no_overlay_has_none_over_it() {
        use crate::overlay::Compat;
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        let overlay = |on: bool| {
            format!(
                r#"{{"enabled":{on},"metrics":[],"columns":0,"anchor":"top-center","scale":1.0,"opacity":1.0,"shape":"notch"}}"#
            )
        };
        let profiles = format!(
            r#"{{"settingsVersion":3,"gameProfiles":[{{"exe":"off.exe","name":"Off","overlay":{}}},{{"exe":"on.exe","name":"On","overlay":{}}},{{"exe":"none.exe","name":"None"}}]}}"#,
            overlay(false),
            overlay(true)
        );
        std::fs::write(&path, profiles).unwrap();
        let s = super::load_settings(dir.path());
        assert_eq!(s.game_profiles.len(), 3, "kept as they were");
        assert_eq!(s.overlay.compat("off.exe"), Compat::Off);
        assert_eq!(s.overlay.compat("on.exe"), Compat::Topmost);
        assert_eq!(s.overlay.games.len(), 1);
    }

    #[test]
    fn load_settings_migrates_old_overlay_layout_to_columns() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::settings_path(dir.path());
        let metrics = r#""overlayMetrics":["cpu_load","cpu_temp","gpu_load","gpu_temp","ram_pct"]"#;
        for (layout, want) in [("horizontal", 0), ("vertical", 1), ("grid", 3)] {
            std::fs::write(
                &path,
                format!(r#"{{"settingsVersion":1,{metrics},"overlayLayout":"{layout}"}}"#),
            )
            .unwrap();
            let s = super::load_settings(dir.path());
            assert_eq!(s.overlay_columns, want, "{layout}");

            super::persist_settings(dir.path(), &s).unwrap();
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(
                !raw.contains("overlayLayout"),
                "old field must not be written back"
            );
            assert_eq!(super::load_settings(dir.path()).overlay_columns, want);
        }
    }
}
