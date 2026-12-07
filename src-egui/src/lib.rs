//! The VANTA app's library: everything the `vanta` tray app and the
//! `vanta-video` background player share. See `docs/architecture.md`.
// Tests build their inputs field by field, which reads best there.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]

pub mod accent;
pub mod aesthetics;
pub mod alerts;
pub mod app_icons;
#[cfg(windows)]
pub mod authenticode;
pub mod backup;
pub mod banner;
pub mod brand;
pub mod capture_link;
pub mod changes;
pub mod clock_draw;
pub mod clock_face;
pub mod conflicts;
pub mod counters;
pub mod data_tidy;
pub mod dcomp_burst;
pub mod desktop_click;
pub mod desktop_icons;
pub mod dialog_reveal;
pub mod display_control;
pub mod dock_link;
pub mod elevation;
pub mod files_default;
pub mod folder_guard;
pub mod fonts;
pub mod gallery;
pub mod game_watch;
#[cfg(windows)]
pub mod game_window;
pub mod geometry;
pub mod glass;
pub mod glyph_icon;
pub mod gpu_guard;
pub mod gpu_process;
pub mod hdr_cal;
#[cfg(windows)]
pub mod hotkey;
pub mod hub;
pub mod i18n;
pub mod icon_index;
pub mod icon_loader;
pub mod icon_looks;
pub mod icon_pack;
pub mod icon_suggest;
pub mod iconify;
pub mod island;
pub mod kits;
pub mod layered;
pub mod lock_ext;
pub mod media_player;
pub mod menu_icons;
#[cfg(windows)]
pub mod notify;
pub mod overlay;
pub mod picture_dim;
pub mod poll;
pub mod problems;
pub mod ring;
#[cfg(test)]
mod rtl_tests;
pub mod runtime;
pub mod sample_icons;
pub mod screen_color;
pub mod screen_fx;
pub mod screen_results;
#[cfg(windows)]
pub mod setup;
pub mod shell_guard;
pub mod shell_hosts;
pub mod shell_mods;
pub mod shell_select;
#[cfg(windows)]
pub mod single_instance;
pub mod spark;
pub mod steam_icons;
pub mod store_apps;
pub mod system_reset;
pub mod taskbar_clock;
pub mod taskbar_extras;
pub mod taskbar_look;
pub mod tempcolor;
#[cfg(all(test, windows))]
mod test_win;
pub mod theme;
pub mod tray;
pub mod tweaks;
pub mod tweaks_runner;
pub mod update_check;
pub mod update_flow;
pub mod video_supervisor;
pub mod wallpaper_preview;
pub mod we_link;
pub mod weather;
pub mod widgets;
#[cfg(windows)]
pub mod win32_dark_mode;
#[cfg(windows)]
pub mod win32_wallpaper;
#[cfg(windows)]
pub mod win_opacity;
pub mod window_look;
pub mod window_snap;
pub mod windows;
pub mod windows_sensors;

// Re-exported so the modules (and the binaries) can refer to `crate::PollStats`.
pub use poll::PollStats;

/// The title of the app's hidden host window (the root viewport, kept
/// off-screen); the window people see is titled "VANTA".
pub const HOST_TITLE: &str = "VANTA Host";
