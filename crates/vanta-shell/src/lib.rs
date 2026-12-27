//! VANTA's shell (`01` §2, `04` Phase S): what lets VANTA draw its own
//! taskbar in place of Windows' one. Ported from Muelle 0.1.34
//! (`crates/muelle-shell`, MIT), file by file, each with its tests.
//!
//! - [`taskbar`]: Windows' taskbar made invisible and click-through, and
//!   given back.
//! - [`appbar`]: a window registered as an AppBar, so maximised windows
//!   end at it.
//! - [`tracker`]: the open windows and the app each belongs to.
//! - [`taskband`]: the overlay icons and progress bars apps put on their
//!   taskbar buttons.
//! - [`tasks`]: the bar's model of the open apps and their windows, kept
//!   up to date by Windows' events alone (VANTA's own).
//! - [`pins`]: the apps pinned to Windows' taskbar, read once, and the
//!   shortcuts that open them.
//! - [`order`]: the apps on the bar, their order, and what a click does
//!   (VANTA's own).
//! - [`launcher`]: opening apps and bringing their windows forward.
//! - [`icons`], [`icon_cache`], [`imagery`]: apps' icons at the exact pixel
//!   size the bar draws them, kept on disk between starts.
//! - [`jumplist`]: an app's jump list, as the taskbar reads it.
//! - [`thumbnails`], [`peek`]: windows' live pictures from DWM, small in the
//!   bar's previews and full size where the window is.
//! - [`tray`], [`status`], [`notifications`], [`flyouts`]: the system area
//!   (`04` S1.6): the notification area's icons and buttons, the network,
//!   volume, battery and input language, the notifications' count, and
//!   Windows' own panels opened from the bar.
//! - [`screen`]: a rectangle of the composed desktop copied (`04` S1.9).
//! - [`watch`]: a registry key watched for changes.
//! - [`media`]: what is playing, from Windows' media sessions: the track,
//!   its artwork, timeline and seeking, and the player's buttons (Muelle's
//!   `apps/dock`).
//! - [`names`]: apps' readable names.
//! - [`accessories`]: the Bluetooth accessories connected and their batteries,
//!   where Windows exposes them (`04` S4; Muelle 0.1.34's, MIT).
//! - [`audio`]: the default output's and input's volume, mute and device,
//!   and each app's volume (`04` S4; Lucent 2.1.5's, MIT).
//! - [`quiet`]: Windows' do not disturb, read and set (`04` S4).

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

/// A line in VANTA's log: what Windows refused that nobody sees refused.
#[cfg(windows)]
pub(crate) fn log(what: &str) {
    if let Some(dir) = vanta_core::paths::data_dir() {
        vanta_core::debug::append_debug_log_lvl(&dir, vanta_core::debug::LogLevel::Warning, what);
    }
}

pub mod accessories;
#[cfg(windows)]
pub mod appbar;
pub mod attention;
pub mod audio;
#[cfg(windows)]
pub mod browser_profiles;
#[cfg(windows)]
mod command_line;
#[cfg(windows)]
mod control_panel;
#[cfg(windows)]
pub mod flyouts;
#[cfg(windows)]
pub mod icon_cache;
#[cfg(windows)]
pub mod icons;
#[cfg(windows)]
pub mod imagery;
#[cfg(windows)]
pub mod jumplist;
#[cfg(windows)]
pub mod launcher;
#[cfg(windows)]
pub mod media;
#[cfg(windows)]
pub mod names;
#[cfg(windows)]
pub mod notifications;
pub mod order;
#[cfg(windows)]
pub mod peek;
#[cfg(windows)]
pub mod pins;
#[cfg(windows)]
pub mod quiet;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod status;
#[cfg(windows)]
pub mod taskband;
#[cfg(windows)]
pub mod taskbar;
#[cfg(windows)]
pub mod tasks;
#[cfg(windows)]
pub mod thumbnails;
#[cfg(windows)]
pub mod tracker;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod watch;
