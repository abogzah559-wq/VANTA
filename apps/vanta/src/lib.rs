//! The VANTA app's library: everything the `vanta` tray app and the
//! `vanta-video` background player share. See `docs/architecture.md`.
// Tests build their inputs field by field, which reads best there.
#![cfg_attr(test, allow(clippy::field_reassign_with_default))]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod accent;
pub mod aesthetics;
#[cfg(windows)]
pub mod app_apply;
#[cfg(windows)]
pub mod app_choice;
pub mod app_list;
pub mod app_names;
pub mod app_pack;
#[cfg(windows)]
pub mod app_picture;
#[cfg(windows)]
pub mod app_wear;
#[cfg(windows)]
pub mod authenticode;
pub mod backup;
pub mod calibration;
pub mod calibration_device;
pub mod calibration_patterns;
#[cfg(windows)]
pub mod copy_files;
pub mod desktop_click;
pub mod desktop_copy;
pub mod desktop_icons;
#[cfg(windows)]
pub mod discord;
pub mod display_control;
pub mod driver;
pub mod elevated;
pub mod elevation;
#[cfg(windows)]
pub mod file_dialog;
#[cfg(windows)]
pub mod game_window;
pub mod glass;
pub mod glyph_icon;
pub mod gpu_process;
pub mod guarded;
pub mod hdr_cal;
pub mod home;
pub mod hub;
pub mod i18n;
pub mod icon_art;
pub mod icon_fonts;
pub mod icon_index;
pub mod icon_loader;
pub mod icon_looks;
pub mod icon_suggest;
pub mod iconify;
#[cfg(windows)]
pub mod icons_shown;
pub mod layered;
pub mod lock_ext;
pub mod log;
#[cfg(windows)]
pub mod microphone;
#[cfg(windows)]
pub mod news;
#[cfg(windows)]
pub mod pattern_window;
#[cfg(windows)]
pub mod raw_mouse;
#[cfg(windows)]
pub mod recorder;
#[cfg(windows)]
pub mod recorder_host;
#[cfg(windows)]
pub mod recycle;
#[cfg(windows)]
pub mod report;
pub mod screen_results;
pub mod screens;
/// What the computer is doing, read once a second while something shows it.
#[cfg(windows)]
pub mod sensors;
#[cfg(windows)]
pub mod shell_guard;
pub mod shell_hosts;
pub mod shell_mods;
#[cfg(windows)]
pub mod single_instance;
pub mod steam_icons;
pub mod store_apps;
pub mod taskbar_extras;
pub mod taskbar_look;
#[cfg(all(test, windows))]
mod test_win;
#[cfg(windows)]
pub mod there;
pub mod thumbnail;
pub mod tweaks;
/// The UI toolkit's Gallery (`vanta --gallery`, development builds).
#[cfg(windows)]
pub mod ui_gallery;
pub mod update_check;
pub mod video_facts;
#[cfg(windows)]
pub mod video_frames;
pub mod video_pause;
pub mod video_supervisor;
pub mod widgets;
#[cfg(windows)]
pub mod win32_wallpaper;
#[cfg(windows)]
pub mod win_opacity;
pub mod window_look;
pub mod window_snap;
