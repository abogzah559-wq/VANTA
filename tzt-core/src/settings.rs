//! Persistent user settings model and file I/O helpers.

use crate::desktop_background::DesktopBackground;
use crate::shortcut::Shortcuts;
use crate::wallpaper_engine::{WeChoice, WeSlot};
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
            "ram",
            ComponentThresholds {
                warn: Some(50),
                crit: Some(65),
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
            "disk",
            ComponentThresholds {
                warn: Some(55),
                crit: Some(70),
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

/// The interface scale kept to what the windows are laid out for.
pub fn interface_scale(saved: f64) -> f32 {
    if saved.is_finite() {
        saved.clamp(0.85, 1.3) as f32
    } else {
        1.0
    }
}

/// Arabic, for new installs and settings files from before the choice.
pub fn default_language() -> String {
    "ar".to_owned()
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

impl ScreenFilter {
    /// Whether it changes nothing at all (colour and effects).
    pub fn is_neutral(&self) -> bool {
        self.colour_neutral() && self.effects() == [0.0; 4]
    }

    /// The effects beyond colour, 0 when off: sharpen, details, vignette,
    /// grain.
    pub fn effects(&self) -> [f32; 4] {
        if !self.on {
            return [0.0; 4];
        }
        [self.sharpen, self.details, self.vignette, self.grain].map(|v| {
            let v = v.clamp(0.0, 1.0);
            if v < 0.005 {
                0.0
            } else {
                v
            }
        })
    }

    /// Whether the colour part changes nothing.
    pub fn colour_neutral(&self) -> bool {
        let d = Self::default();
        let near = |a: f32, b: f32| (a - b).abs() < 0.005;
        !self.on
            || (near(self.brightness, d.brightness)
                && near(self.contrast, d.contrast)
                && near(self.saturation, d.saturation)
                && near(self.temperature, d.temperature)
                && near(self.tint, d.tint)
                && self.hue.abs() < 0.5
                && near(self.red, d.red)
                && near(self.green, d.green)
                && near(self.blue, d.blue))
    }

    /// Back to no change at all (still on).
    pub fn reset(&mut self) {
        *self = Self {
            on: self.on,
            ..Self::default()
        };
    }

    /// The 5×5 colour matrix (rows: what each source channel adds to
    /// red, green, blue, alpha; the last row adds a constant), as the
    /// Magnification API takes it. `None` when it changes nothing.
    pub fn matrix(&self) -> Option<[[f32; 5]; 5]> {
        if self.colour_neutral() {
            return None;
        }
        // Channel amounts first.
        let mut m = [
            [self.red.clamp(0.0, 2.0), 0.0, 0.0],
            [0.0, self.green.clamp(0.0, 2.0), 0.0],
            [0.0, 0.0, self.blue.clamp(0.0, 2.0)],
        ];
        m = mul3(&m, &hue_matrix(self.hue.clamp(-180.0, 180.0)));
        // Saturation around Rec. 709 luminance.
        let (lr, lg, lb) = (0.2126, 0.7152, 0.0722);
        let s = self.saturation.clamp(0.0, 2.0);
        let sat = [
            [lr * (1.0 - s) + s, lr * (1.0 - s), lr * (1.0 - s)],
            [lg * (1.0 - s), lg * (1.0 - s) + s, lg * (1.0 - s)],
            [lb * (1.0 - s), lb * (1.0 - s), lb * (1.0 - s) + s],
        ];
        m = mul3(&m, &sat);
        // Temperature: warm lifts red and lowers blue, cool the reverse.
        // Tint: magenta lowers green, green lifts it.
        let t = self.temperature.clamp(-1.0, 1.0);
        let g = self.tint.clamp(-1.0, 1.0);
        let gains = [
            1.0 + 0.10 * t + 0.04 * g,
            1.0 + 0.02 * t - 0.12 * g,
            1.0 - 0.18 * t + 0.04 * g,
        ];
        for row in &mut m {
            for (c, k) in gains.iter().enumerate() {
                row[c] *= k;
            }
        }
        // Contrast around mid-grey, then brightness.
        let k = self.contrast.clamp(0.5, 1.5);
        let offset = (1.0 - k) * 0.5 + self.brightness.clamp(-0.5, 0.5);
        let mut out = [[0.0f32; 5]; 5];
        for r in 0..3 {
            for c in 0..3 {
                out[r][c] = m[r][c] * k;
            }
        }
        out[3][3] = 1.0;
        out[4] = [offset, offset, offset, 0.0, 1.0];
        Some(out)
    }
}

/// Turning every colour `deg` degrees around the wheel, keeping its
/// brightness (rows: source channels).
fn hue_matrix(deg: f32) -> [[f32; 3]; 3] {
    let (sin, cos) = deg.to_radians().sin_cos();
    // The usual output-row matrix…
    let o = [
        [
            0.213 + cos * 0.787 - sin * 0.213,
            0.715 - cos * 0.715 - sin * 0.715,
            0.072 - cos * 0.072 + sin * 0.928,
        ],
        [
            0.213 - cos * 0.213 + sin * 0.143,
            0.715 + cos * 0.285 + sin * 0.140,
            0.072 - cos * 0.072 - sin * 0.283,
        ],
        [
            0.213 - cos * 0.213 - sin * 0.787,
            0.715 - cos * 0.715 + sin * 0.715,
            0.072 + cos * 0.928 + sin * 0.072,
        ],
    ];
    // …turned to source-channel rows.
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[c][r] = o[r][c];
        }
    }
    out
}

/// `a` then `b`: rows are source channels, so the product is `a · b`.
fn mul3(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (0..3).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    out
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
    /// Version seen on last launch, used to detect first run after an update.
    #[serde(default)]
    pub last_seen_version: String,
    /// Which releases the updater offers (#535).
    #[serde(default)]
    pub update_channel: UpdateChannel,
    /// The UI language: "ar" (default) or "en".
    #[serde(default = "default_language")]
    pub language: String,
    /// VANTA's own look: "auto" follows Windows, or always "light" or "dark".
    #[serde(default = "default_appearance")]
    pub appearance: String,
    /// How large VANTA's own windows are drawn, 0.85 to 1.3 (1 = as Windows
    /// scales them).
    #[serde(default = "default_interface_scale")]
    pub interface_scale: f64,
    /// The font for all text, by family or file-name prefix; empty for the
    /// brand font (Thmanyah) when it is installed.
    #[serde(default)]
    pub ui_font: String,
    /// Per-component temperature alert thresholds.
    /// Keys: "cpu", "gpu", "ram", "disk" (and any future components).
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
    /// Whether the CPU's temperature and power are read through the PawnIO
    /// kernel driver. Off: VANTA never opens the driver, and those two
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
    /// (#599), keyed by profile id, swapped in `switch_profile_look`. Kept
    /// beside the profile's look, not in it: positions change by dragging,
    /// not in the Control Center's edit with its preview and Revert.
    #[serde(default)]
    pub profile_panel_layouts: HashMap<String, HashMap<String, PanelLayout>>,
    /// Schema version used to detect and apply one-time migrations.
    /// 0 = legacy flat threshold fields (pre-map), 1 = the thresholds map,
    /// 2 = the instant replay's lighter defaults (`migrate_v1_capture`).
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
    /// The island: the notch at the top centre opens to show the music,
    /// the volume and saved clips, and quick actions under the pointer.
    #[serde(default = "default_true")]
    pub island_enabled: bool,
    /// The mouse wheel over the taskbar changes the volume.
    #[serde(default = "default_true")]
    pub tweak_volume_wheel: bool,
    /// The taskbar's look: "normal", "clear", "blur" or "acrylic".
    #[serde(default = "default_taskbar_style")]
    pub taskbar_style: String,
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
    #[serde(default = "default_capture_fps")]
    pub capture_fps: u32,
    /// "standard", "high" or "best".
    #[serde(default = "default_capture_quality")]
    pub capture_quality: String,
    /// Videos taller than this are scaled down; 0 = the screen's size.
    #[serde(default)]
    pub capture_max_height: u32,
    /// What the PC plays is recorded with the picture.
    #[serde(default = "default_true")]
    pub capture_sound: bool,
    /// The mouse pointer is recorded.
    #[serde(default = "default_true")]
    pub capture_cursor: bool,
    /// The microphone is recorded with the PC's sound.
    #[serde(default = "default_true")]
    pub capture_mic: bool,
    /// The microphone's level in recordings, 0.1–2.
    #[serde(default = "default_one")]
    pub capture_mic_volume: f32,
    /// Where clips and screenshots go; empty = Videos\VANTA.
    #[serde(default)]
    pub capture_folder: String,
    /// Before `capture_keep`: the replay kept in memory instead of on the
    /// drive. Read once by `migrate_v1_capture`.
    #[serde(default, skip_serializing)]
    pub capture_in_memory: bool,
    /// When the instant replay captures: "games" (only while a game is in
    /// front; nothing runs on the desktop) or "always".
    #[serde(default = "default_capture_when")]
    pub capture_when: String,
    /// Where the replay is kept: "auto" (memory while it fits under
    /// `capture_memory_mb`, the drive otherwise), "memory" or "drive".
    #[serde(default = "default_capture_keep")]
    pub capture_keep: String,
    /// The most memory the replay may use, MB.
    #[serde(default = "default_capture_memory_mb")]
    pub capture_memory_mb: u32,
    /// The folder a replay kept on the drive is written to; empty = VANTA's
    /// own data folder.
    #[serde(default)]
    pub capture_buffer_folder: String,
    /// Which screen is captured: 0 = the main one.
    #[serde(default)]
    pub capture_monitor: u8,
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
    /// (`switch_profile_look`).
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
    /// and put back in a profile without one (`desktop_background::step`).
    #[serde(default)]
    pub desktop_background_before: Option<DesktopBackground>,
    /// The active profile's Wallpaper Engine choice (#306); `None` = leave
    /// it alone. Part of the profile's look.
    #[serde(default)]
    pub wallpaper_engine: Option<WeChoice>,
    /// Wallpaper Engine's own wallpapers, kept the first time a profile
    /// changed them and put back in a profile that leaves it alone
    /// (`wallpaper_engine::step`).
    #[serde(default)]
    pub wallpaper_engine_before: Option<Vec<WeSlot>>,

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
    512
}

fn default_capture_fps() -> u32 {
    60
}

fn default_capture_quality() -> String {
    "standard".to_string()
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
            last_seen_version: String::new(),
            update_channel: UpdateChannel::Stable,
            language: default_language(),
            appearance: default_appearance(),
            interface_scale: default_interface_scale(),
            ui_font: String::new(),
            thresholds: default_thresholds(),
            alert_cooldown_secs: default_alert_cooldown_secs(),
            notifications: true,
            quiet_in_games: true,
            quiet_while_recording: true,
            quiet_but_critical: true,
            cpu_driver: true,
            notify_on_warn: true,
            notify_on_crit: true,
            microphone_device: None,
            microphone_notify: true,
            shortcuts: Shortcuts::default(),
            dashboard_enabled: false,
            floating_mode: false,
            floating_panel_scale: default_floating_panel_scale(),
            panel_layouts: HashMap::new(),
            profile_panel_layouts: HashMap::new(),
            settings_version: 3, // New installs start at current version — no migration needed.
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
            capture_fps: default_capture_fps(),
            capture_quality: default_capture_quality(),
            capture_max_height: 0,
            capture_sound: true,
            capture_cursor: true,
            capture_mic: true,
            capture_mic_volume: 1.0,
            capture_folder: String::new(),
            capture_in_memory: false,
            capture_when: default_capture_when(),
            capture_keep: default_capture_keep(),
            capture_memory_mb: default_capture_memory_mb(),
            capture_buffer_folder: String::new(),
            capture_monitor: 0,
            capture_notices: true,
            screen_filter: ScreenFilter::default(),
            overlay_enabled: false,
            profile_looks: HashMap::new(),
            look_profile: None,
            desktop_background: None,
            desktop_background_before: None,
            wallpaper_engine: None,
            wallpaper_engine_before: None,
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

/// The spectrum's choices (#719), frames a second: off, calm, smooth.
pub const SPECTRUM_RATES: [u8; 3] = [0, 10, 30];

/// `fps` if it is one of [`SPECTRUM_RATES`], else off.
pub fn spectrum_rate(fps: u8) -> u8 {
    if SPECTRUM_RATES.contains(&fps) {
        fps
    } else {
        0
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

    /// The name shown in the Control Center.
    pub fn label(self) -> &'static str {
        match self {
            Self::Bars => "Bars",
            Self::Peaks => "Bars with falling peaks",
            Self::Mirror => "Mirrored bars",
            Self::Neon => "Neon lines",
            Self::Mountain => "Mountain",
            Self::Led => "LED segments",
            Self::Dots => "Dots",
            Self::Stars => "Star field",
            Self::Scope => "Oscilloscope",
            Self::Ring => "Ring around the cover",
            Self::Pulse => "Pulse ring of dots",
        }
    }

    /// Whether the style is drawn around the cover, which then sits in the
    /// middle of the panel with the title below it (#732 round 3), instead
    /// of in a strip below the cover and title.
    pub fn around_cover(self) -> bool {
        matches!(self, Self::Ring | Self::Pulse)
    }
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
/// the overlay's content, the alert thresholds, the desktop background and
/// what Wallpaper Engine does. A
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
    #[serde(default)]
    pub wallpaper_engine: Option<WeChoice>,
    /// Floating panels or the fixed dashboard (#599). `None` in a look
    /// saved before it was part of the profile: the mode is left as it is,
    /// so nobody's floating panels turn off at the first switch.
    #[serde(default)]
    pub floating_mode: Option<bool>,
    /// The floating panels' size (#599); `None` as for `floating_mode`.
    #[serde(default)]
    pub floating_panel_scale: Option<f64>,
}

impl ProfileLook {
    /// The look the app has now.
    pub fn capture(s: &Settings) -> Self {
        Self {
            theme: s.theme.clone(),
            opacity: s.opacity,
            visible_panels: s.visible_panels.clone(),
            compact_panels: s.compact_panels.clone(),
            spectrum_fps: s.spectrum_fps,
            spectrum_style: s.spectrum_style,
            spectrum_color: s.spectrum_color,
            overlay_enabled: s.overlay_enabled,
            overlay_metrics: s.overlay_metrics.clone(),
            overlay_columns: s.overlay_columns,
            thresholds: s.thresholds.clone(),
            desktop_background: s.desktop_background.clone(),
            wallpaper_engine: s.wallpaper_engine.clone(),
            floating_mode: Some(s.floating_mode),
            floating_panel_scale: Some(s.floating_panel_scale),
        }
    }

    /// Makes this the app's look. Returns whether anything changed.
    pub fn apply_to(&self, s: &mut Settings) -> bool {
        let before = Self::capture(s);
        s.theme = self.theme.clone();
        s.opacity = self.opacity.clamp(0.1, 1.0);
        s.visible_panels = self.visible_panels.clone();
        s.compact_panels = self.compact_panels.clone();
        s.spectrum_fps = spectrum_rate(self.spectrum_fps);
        s.spectrum_style = self.spectrum_style;
        s.spectrum_color = self.spectrum_color;
        s.overlay_enabled = self.overlay_enabled;
        s.overlay_metrics = self.overlay_metrics.clone();
        s.overlay_columns = self.overlay_columns.min(6);
        s.thresholds = self.thresholds.clone();
        s.desktop_background = self.desktop_background.clone();
        s.wallpaper_engine = self.wallpaper_engine.clone();
        if let Some(on) = self.floating_mode {
            s.floating_mode = on;
        }
        if let Some(scale) = self.floating_panel_scale {
            s.floating_panel_scale = scale.clamp(0.4, 2.0);
        }
        Self::capture(s) != before
    }
}

/// Called when the active Control Center profile is `profile_id`. Returns
/// `None` when the current look already belongs to it (a restart or pipe
/// reconnect). Otherwise the current look is stored in the outgoing
/// profile and the incoming one's is loaded — a profile seen for the first
/// time starts from the current look — and it returns whether the look or
/// the floating panels' positions changed. Either way the caller persists.
pub fn switch_profile_look(s: &mut Settings, profile_id: &str) -> Option<bool> {
    if s.look_profile.as_deref() == Some(profile_id) {
        return None;
    }
    let current = ProfileLook::capture(s);
    if let Some(old) = s.look_profile.take() {
        s.profile_looks.insert(old.clone(), current.clone());
        s.profile_panel_layouts.insert(old, s.panel_layouts.clone());
    }
    s.look_profile = Some(profile_id.to_string());
    let look_changed = match s.profile_looks.get(profile_id).cloned() {
        Some(look) => look.apply_to(s),
        None => {
            s.profile_looks.insert(profile_id.to_string(), current);
            false
        }
    };
    // The incoming profile's positions over the current ones: a panel it
    // has none for (never placed there, or a profile from before #599)
    // stays where it is.
    let before = s.panel_layouts.clone();
    if let Some(layouts) = s.profile_panel_layouts.get(profile_id) {
        s.panel_layouts
            .extend(layouts.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    Some(look_changed || s.panel_layouts != before)
}

/// Stores the current look in the active profile, e.g. after a Save in the
/// Control Center, so `profile_looks` is up to date for the overview.
pub fn store_active_look(s: &mut Settings) {
    if let Some(id) = s.look_profile.clone() {
        let look = ProfileLook::capture(s);
        s.profile_looks.insert(id, look);
    }
}

/// Forgets the looks of profiles that no longer exist.
pub fn prune_profile_looks(s: &mut Settings, profile_ids: &[&str]) -> bool {
    let before = s.profile_looks.len() + s.profile_panel_layouts.len();
    s.profile_looks
        .retain(|id, _| profile_ids.contains(&id.as_str()));
    s.profile_panel_layouts
        .retain(|id, _| profile_ids.contains(&id.as_str()));
    s.profile_looks.len() + s.profile_panel_layouts.len() != before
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

// --- File I/O --------------------------------------------------------------

pub fn settings_path(dir: &Path) -> PathBuf {
    dir.join("vanta-settings.json")
}

pub fn load_settings(dir: &Path) -> Settings {
    // On parse/read failure, return defaults to keep startup robust.
    let path = settings_path(dir);
    let mut settings = match fs::read_to_string(&path) {
        // Notepad and PowerShell may save the file with a byte order mark.
        Ok(raw) => match serde_json::from_str::<Settings>(raw.trim_start_matches('\u{feff}')) {
            Ok(s) => s,
            Err(e) => {
                // The next save overwrites the file: keep it as it was (#676).
                let _ = fs::write(path.with_extension("json.corrupt"), &raw);
                let (s, dropped) = parse_field_by_field(raw.trim_start_matches('\u{feff}'));
                let note = match dropped {
                    None => "not JSON, using defaults".to_string(),
                    Some(d) => format!("using defaults for {}", d.join(", ")),
                };
                crate::debug::log_error(
                    dir,
                    &format!("settings: parse error — {e}, {note}; the file is kept as vanta-settings.json.corrupt"),
                );
                s
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => first_settings(driver_declined()),
        Err(e) => {
            crate::debug::log_error(dir, &format!("settings: read error — {e}, using defaults"));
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

    // One-time migration from schema version 0 (flat threshold fields) to
    // version 1 (thresholds map). Runs once, then persists the new format.
    if settings.settings_version < 3 {
        if settings.settings_version == 0 {
            migrate_v0_thresholds(&mut settings);
        }
        if settings.settings_version < 2 {
            migrate_v1_capture(&mut settings);
        }
        // Version 3: the overlay's warning colours start off; they were on
        // for everyone before, never chosen. Turning them on again stays.
        settings.overlay_state_colors = false;
        settings.settings_version = 3;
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

/// The settings of a first start: the defaults, with the CPU driver's switch
/// off when the driver was declined in the installer.
fn first_settings(driver_declined: bool) -> Settings {
    Settings {
        cpu_driver: !driver_declined,
        ..Settings::default()
    }
}

/// Whether the installer was told not to install the CPU driver (it leaves
/// `NoCpuDriver` under HKLM\Software\VANTA).
fn driver_declined() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
        // The installer is a 32-bit program: its key may be in either view.
        [KEY_WOW64_64KEY, KEY_WOW64_32KEY].into_iter().any(|view| {
            winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey_with_flags(r"Software\VANTA", KEY_READ | view)
                .and_then(|key| key.get_value::<u32, _>("NoCpuDriver"))
                .is_ok_and(|v| v == 1)
        })
    }
    #[cfg(not(windows))]
    false
}

/// The settings from a file that doesn't parse as a whole: each top-level
/// field is taken when the defaults with that one field from the file still
/// parse, so one value this build doesn't know — e.g. an update channel a
/// newer build added — costs only that setting (#676). Also returns the
/// fields left at their defaults; `None` when the file isn't a JSON object.
fn parse_field_by_field(raw: &str) -> (Settings, Option<Vec<String>>) {
    let Ok(serde_json::Value::Object(file)) = serde_json::from_str(raw) else {
        return (Settings::default(), None);
    };
    let mut merged = serde_json::to_value(Settings::default()).unwrap_or_default();
    let mut dropped = Vec::new();
    for (key, value) in file {
        let mut candidate = merged.clone();
        candidate[&key] = value.clone();
        if serde_json::from_value::<Settings>(candidate).is_ok() {
            merged[&key] = value;
        } else {
            dropped.push(key);
        }
    }
    let settings = serde_json::from_value(merged).unwrap_or_default();
    (settings, Some(dropped))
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
        s.capture_quality = default_capture_quality();
    }
    if s.capture_in_memory {
        s.capture_keep = "memory".to_string();
        s.capture_in_memory = false;
    }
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
        ("ram", s.warning_ram_temp, s.critical_ram_temp),
        ("disk", s.warning_disk_temp, s.critical_disk_temp),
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
    fn a_neutral_filter_changes_nothing() {
        let mut f = super::ScreenFilter::default();
        assert!(f.matrix().is_none());
        f.on = true;
        assert!(f.matrix().is_none());
        f.saturation = 1.2;
        let m = f.matrix().unwrap();
        assert!((m[0][0] - (0.2126 * -0.2 + 1.2)).abs() < 1e-4);
        assert_eq!(m[3][3], 1.0);
        assert_eq!(m[4][4], 1.0);
    }

    #[test]
    fn every_adjustment_keeps_white_close_to_white() {
        let base = super::ScreenFilter {
            on: true,
            ..super::ScreenFilter::default()
        };
        let cases = [
            super::ScreenFilter {
                temperature: 1.0,
                ..base.clone()
            },
            super::ScreenFilter {
                temperature: -1.0,
                ..base.clone()
            },
            super::ScreenFilter {
                tint: 1.0,
                ..base.clone()
            },
            super::ScreenFilter {
                tint: -1.0,
                ..base.clone()
            },
            super::ScreenFilter {
                hue: 120.0,
                ..base.clone()
            },
            super::ScreenFilter {
                saturation: 0.0,
                ..base.clone()
            },
            super::ScreenFilter {
                saturation: 2.0,
                ..base
            },
        ];
        for f in cases {
            let m = f.matrix().unwrap();
            for (c, offset) in m[4].iter().take(3).enumerate() {
                let white: f32 = m.iter().take(3).map(|row| row[c]).sum::<f32>() + offset;
                assert!(white > 0.75, "{f:?}: channel {c} of white is {white}");
            }
        }
    }

    #[test]
    fn a_hue_turn_all_the_way_round_changes_nothing() {
        let m = super::hue_matrix(0.0);
        for (r, row) in m.iter().take(3).enumerate() {
            for (c, v) in row.iter().take(3).enumerate() {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-3);
            }
        }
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
        assert_eq!(super::interface_scale(9.0), 1.3);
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
            language in proptest::sample::select(vec!["en", "ar"]),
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
            proptest::prop_assert_eq!(first.settings_version, 3);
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
        assert_eq!(s.settings_version, 3);
        // Chosen again after the change, it stays.
        std::fs::write(&path, r#"{"settingsVersion":3,"overlayStateColors":true}"#).unwrap();
        assert!(super::load_settings(dir.path()).overlay_state_colors);
    }

    #[test]
    fn a_first_start_keeps_the_cpu_driver_off_when_the_installer_was_told_no() {
        assert!(super::first_settings(false).cpu_driver);
        assert!(!super::first_settings(true).cpu_driver);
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
            first.settings_version, 3,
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
        assert_eq!(second.settings_version, 3);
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
        assert_eq!(s.capture_quality, "standard");
        assert_eq!(s.capture_keep, "memory");
        assert_eq!(s.capture_when, "games");

        // Chosen again afterwards, it stays as chosen.
        let mut again = s;
        again.capture_seconds = 1200;
        again.capture_quality = "high".into();
        super::persist_settings(dir.path(), &again).unwrap();
        let s = super::load_settings(dir.path());
        assert_eq!(
            (s.capture_seconds, s.capture_quality.as_str()),
            (1200, "high")
        );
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

#[cfg(test)]
mod profile_look_tests {
    use super::*;

    fn with_theme(theme: &str) -> Settings {
        Settings {
            theme: theme.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_first_switch_keeps_the_look_and_remembers_it_for_the_profile() {
        let mut s = with_theme("amber");
        assert_eq!(switch_profile_look(&mut s, "gaming"), Some(false));
        assert_eq!(s.theme, "amber");
        assert_eq!(s.look_profile.as_deref(), Some("gaming"));
        assert_eq!(s.profile_looks["gaming"].theme, "amber");
    }

    #[test]
    fn switching_stores_the_outgoing_look_and_loads_the_incoming_one() {
        let mut s = with_theme("amber");
        switch_profile_look(&mut s, "gaming");
        s.theme = "red".into(); // changed while Gaming was active
        switch_profile_look(&mut s, "silent");
        assert_eq!(s.profile_looks["gaming"].theme, "red");
        s.theme = "blue".into();
        assert_eq!(switch_profile_look(&mut s, "gaming"), Some(true));
        assert_eq!(s.theme, "red");
        assert_eq!(s.profile_looks["silent"].theme, "blue");
    }

    #[test]
    fn the_desktop_background_belongs_to_the_profile() {
        let calm = DesktopBackground {
            path: r"C:\calm.jpg".into(),
            fit: crate::desktop_background::Fit::Fit,
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        };
        let mut s = Settings::default();
        switch_profile_look(&mut s, "silent");
        s.desktop_background = Some(calm.clone());
        s.desktop_background_before = Some(DesktopBackground {
            path: r"C:\own.jpg".into(),
            fit: Default::default(),
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        });
        assert_eq!(switch_profile_look(&mut s, "gaming"), Some(false));
        assert_eq!(
            s.desktop_background,
            Some(calm.clone()),
            "a new profile starts from the current look"
        );
        s.desktop_background = None;
        assert_eq!(switch_profile_look(&mut s, "silent"), Some(true));
        assert_eq!(s.desktop_background, Some(calm));
        assert_eq!(s.profile_looks["gaming"].desktop_background, None);
        s.wallpaper_engine = Some(WeChoice::Pause);
        switch_profile_look(&mut s, "gaming");
        assert_eq!(
            s.profile_looks["silent"].wallpaper_engine,
            Some(WeChoice::Pause),
            "Wallpaper Engine's choice belongs to the profile too"
        );
        assert_eq!(s.wallpaper_engine, None);
        assert!(
            s.desktop_background_before.is_some(),
            "app-wide, not in a look"
        );
    }

    #[test]
    fn the_same_profile_again_changes_nothing() {
        // A restart or reconnect on the profile keeps the user's changes.
        let mut s = with_theme("amber");
        switch_profile_look(&mut s, "gaming");
        s.theme = "light".into();
        assert_eq!(switch_profile_look(&mut s, "gaming"), None);
        assert_eq!(s.theme, "light");
    }

    #[test]
    fn only_the_look_follows_the_profile() {
        let mut s = Settings::default();
        switch_profile_look(&mut s, "a");
        s.window_layer = "wallpaper".into();
        s.overlay_enabled = true;
        switch_profile_look(&mut s, "b");
        s.overlay_enabled = false;
        switch_profile_look(&mut s, "a");
        assert!(s.overlay_enabled, "the overlay belongs to the profile");
        assert_eq!(s.window_layer, "wallpaper", "the window layer is app-wide");
    }

    #[test]
    fn values_are_clamped() {
        let mut s = Settings::default();
        let look = ProfileLook {
            opacity: 5.0,
            overlay_columns: 40,
            ..ProfileLook::capture(&s)
        };
        look.apply_to(&mut s);
        assert_eq!(s.opacity, 1.0);
        assert_eq!(s.overlay_columns, 6);
    }

    #[test]
    fn store_and_prune() {
        let mut s = with_theme("amber");
        switch_profile_look(&mut s, "gaming");
        s.theme = "red".into();
        store_active_look(&mut s);
        assert_eq!(s.profile_looks["gaming"].theme, "red");
        s.profile_looks
            .insert("gone".into(), ProfileLook::capture(&s));
        assert!(prune_profile_looks(&mut s, &["gaming"]));
        assert!(!s.profile_looks.contains_key("gone"));
        assert!(!prune_profile_looks(&mut s, &["gaming"]));
    }

    #[test]
    fn round_trips_through_json_and_old_files_load() {
        let mut s = Settings::default();
        switch_profile_look(&mut s, "gaming");
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"profileLooks\""));
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.profile_looks, s.profile_looks);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.profile_looks.is_empty());
        // A look written by an older version without a field gets its default.
        let look: ProfileLook = serde_json::from_str(r#"{"theme":"red"}"#).unwrap();
        assert_eq!(look.visible_panels, default_visible_panels());
        assert!(look.compact_panels.is_empty());
    }

    /// The compact panels (#596) belong to the profile's look: switching
    /// profiles switches them, and a profile without the field stays full.
    #[test]
    fn the_spectrum_style_and_colour_follow_the_profile() {
        let mut s = Settings::default();
        assert_eq!(s.spectrum_style, SpectrumStyle::Bars);
        assert_eq!(s.spectrum_color, SpectrumColor::Accent);
        s.spectrum_style = SpectrumStyle::Mountain;
        s.spectrum_color = SpectrumColor::Gradient;
        let look = ProfileLook::capture(&s);
        let mut other = Settings::default();
        assert!(look.apply_to(&mut other));
        assert_eq!(other.spectrum_style, SpectrumStyle::Mountain);
        assert_eq!(other.spectrum_color, SpectrumColor::Gradient);

        let json = serde_json::to_string(&look).unwrap();
        assert!(json.contains(r#""spectrumStyle":"mountain""#), "{json}");
        let unknown: ProfileLook =
            serde_json::from_str(r#"{"spectrumStyle":"lasers","spectrumColor":"plaid"}"#).unwrap();
        assert_eq!(unknown.spectrum_style, SpectrumStyle::Bars);
        assert_eq!(unknown.spectrum_color, SpectrumColor::Accent);

        // Rounds 2 and 3's styles (#732) by name; only round 3's are drawn
        // around the cover.
        for (style, name) in [
            (SpectrumStyle::Stars, "stars"),
            (SpectrumStyle::Scope, "scope"),
            (SpectrumStyle::Ring, "ring"),
            (SpectrumStyle::Pulse, "pulse"),
        ] {
            assert_eq!(serde_json::to_value(style).unwrap(), name);
            let back: SpectrumStyle = serde_json::from_value(name.into()).unwrap();
            assert_eq!(back, style);
            assert_eq!(style.around_cover(), matches!(name, "ring" | "pulse"));
        }
        assert!(!SpectrumStyle::ALL[..9].iter().any(|s| s.around_cover()));
    }

    #[test]
    fn the_spectrum_follows_the_profile_and_only_known_rates() {
        let mut s = Settings::default();
        assert_eq!(s.spectrum_fps, 0, "off by default");
        s.spectrum_fps = 30;
        let balanced = ProfileLook::capture(&s);
        s.spectrum_fps = 0;
        assert!(balanced.apply_to(&mut s));
        assert_eq!(s.spectrum_fps, 30);

        let odd = ProfileLook {
            spectrum_fps: 17,
            ..balanced.clone()
        };
        odd.apply_to(&mut s);
        assert_eq!(s.spectrum_fps, 0, "an unknown rate is off");

        let old: ProfileLook = serde_json::from_str("{}").unwrap();
        assert_eq!(old.spectrum_fps, 0, "a look from before is off");
    }

    #[test]
    fn compact_panels_follow_the_profile() {
        let mut s = Settings::default();
        assert!(s.compact_panels.is_empty());
        s.compact_panels = vec!["cpu".into(), "net".into()];
        let gaming = ProfileLook::capture(&s);
        assert_eq!(gaming.compact_panels, ["cpu", "net"]);

        s.compact_panels.clear();
        assert!(
            gaming.apply_to(&mut s),
            "applying a different look changes it"
        );
        assert_eq!(s.compact_panels, ["cpu", "net"]);
        assert!(!gaming.apply_to(&mut s), "the same look again is no change");

        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""compactPanels":["cpu","net"]"#), "{json}");
    }

    #[test]
    fn floating_mode_and_size_follow_the_profile() {
        let mut s = Settings::default();
        assert_eq!(switch_profile_look(&mut s, "balanced"), Some(false));
        s.floating_mode = true;
        s.floating_panel_scale = 1.7;
        // To Gaming (first time: it starts from the current look), then the
        // fixed dashboard there.
        switch_profile_look(&mut s, "gaming");
        s.floating_mode = false;
        s.floating_panel_scale = 1.0;
        // Back to Balanced: floating again, at its own size.
        assert_eq!(switch_profile_look(&mut s, "balanced"), Some(true));
        assert!(s.floating_mode);
        assert_eq!(s.floating_panel_scale, 1.7);
        assert_eq!(switch_profile_look(&mut s, "gaming"), Some(true));
        assert!(!s.floating_mode);
        assert_eq!(s.floating_panel_scale, 1.0);
    }

    #[test]
    fn a_look_saved_before_floating_was_in_profiles_leaves_it_alone() {
        // A look saved before #599 has no floatingMode / floatingPanelScale.
        let old: ProfileLook = serde_json::from_str(r#"{"theme":"red"}"#).unwrap();
        assert_eq!(old.floating_mode, None);
        assert_eq!(old.floating_panel_scale, None);
        let mut s = Settings {
            floating_mode: true,
            floating_panel_scale: 1.2,
            ..Settings::default()
        };
        old.apply_to(&mut s);
        assert!(s.floating_mode, "floating stays on");
        assert_eq!(s.floating_panel_scale, 1.2);
        assert_eq!(s.theme, "red");
    }

    fn at(x: i32, y: i32) -> PanelLayout {
        PanelLayout { x, y }
    }

    #[test]
    fn floating_positions_follow_the_profile() {
        let mut s = Settings::default();
        switch_profile_look(&mut s, "silent");
        s.panel_layouts.insert("cpu".into(), at(100, 100));
        s.panel_layouts.insert("gpu".into(), at(100, 400));
        // Gaming, first time: the panels stay where they are, then move.
        switch_profile_look(&mut s, "gaming");
        assert_eq!(s.panel_layouts["cpu"], at(100, 100));
        s.panel_layouts.insert("cpu".into(), at(2000, 50));
        // Back to Silent: its own places, and the switch says so.
        assert_eq!(switch_profile_look(&mut s, "silent"), Some(true));
        assert_eq!(s.panel_layouts["cpu"], at(100, 100));
        assert_eq!(s.panel_layouts["gpu"], at(100, 400));
        assert_eq!(switch_profile_look(&mut s, "gaming"), Some(true));
        assert_eq!(s.panel_layouts["cpu"], at(2000, 50));
    }

    #[test]
    fn a_panel_without_a_place_in_the_profile_stays_where_it_is() {
        let mut s = Settings::default();
        switch_profile_look(&mut s, "silent");
        s.panel_layouts.insert("cpu".into(), at(10, 10));
        switch_profile_look(&mut s, "gaming");
        // Shown for the first time in Gaming, placed there.
        s.panel_layouts.insert("ram".into(), at(500, 500));
        switch_profile_look(&mut s, "silent");
        assert_eq!(s.panel_layouts["cpu"], at(10, 10));
        assert_eq!(
            s.panel_layouts["ram"],
            at(500, 500),
            "Silent has none for it"
        );
    }

    #[test]
    fn deleted_profiles_lose_their_positions_too() {
        let mut s = Settings::default();
        switch_profile_look(&mut s, "silent");
        switch_profile_look(&mut s, "custom");
        switch_profile_look(&mut s, "silent");
        assert!(s.profile_panel_layouts.contains_key("custom"));
        assert!(prune_profile_looks(&mut s, &["silent"]));
        assert!(!s.profile_panel_layouts.contains_key("custom"));
        assert!(!s.profile_looks.contains_key("custom"));
    }
}
