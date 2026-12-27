#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod alerts;
pub mod app_look;
#[cfg(windows)]
pub mod aside;
pub mod autostart;
pub mod bar_look;
pub mod clock;
pub mod conflicts;
pub mod crash;
pub mod debug;
pub mod desktop;
pub mod desktop_background;
pub mod files;
pub mod game_profiles;
pub mod genie;
pub mod guard;
pub mod hardware;
pub mod island;
pub mod kit;
pub mod ledger;
pub mod nvml;
pub mod os;
pub mod overlay;
#[cfg(windows)]
pub mod pack;
pub mod panel_brightness;
pub mod paths;
pub mod process_list;
pub mod settings;
pub mod shortcut;
#[cfg(windows)]
pub mod sign_in;
pub mod speakers;
pub mod theme;
pub mod tweaks;
pub mod volume_health;
pub mod wallpaper_engine;
pub mod weather;
