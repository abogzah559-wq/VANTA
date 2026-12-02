//! The 3zT Rig app's library: everything the `3zt-rig` tray app and the
//! `3zt-rig-video` background player share. See `docs/architecture.md`.

pub mod aesthetics;
pub mod alerts;
pub mod app_icons;
pub mod app_rules;
#[cfg(windows)]
pub mod authenticode;
pub mod brand;
pub mod capture_link;
pub mod dcomp_burst;
pub mod devices;
pub mod dialog_reveal;
pub mod elevation;
pub mod fonts;
pub mod gallery;
#[cfg(windows)]
pub mod game_window;
pub mod geometry;
pub mod gpu_guard;
pub mod gpu_process;
#[cfg(windows)]
pub mod hotkey;
pub mod i18n;
pub mod island;
pub mod lock_ext;
pub mod menu_icons;
#[cfg(windows)]
pub mod notify;
pub mod overlay;
pub mod picture_dim;
pub mod poll;
pub mod problems;
pub mod ring;
pub mod runtime;
pub mod screen_color;
#[cfg(windows)]
pub mod single_instance;
pub mod spark;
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
pub mod we_link;
#[cfg(windows)]
pub mod win32_dark_mode;
#[cfg(windows)]
pub mod win32_wallpaper;
#[cfg(windows)]
pub mod win_opacity;
pub mod windows;

// Re-exported so the modules (and the binaries) can refer to `crate::PollStats`.
pub use poll::PollStats;

/// The title of the app's hidden host window (the root viewport, kept
/// off-screen); the window people see is titled "3zT Rig".
pub const HOST_TITLE: &str = "3zT Rig Host";
