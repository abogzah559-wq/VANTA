//! VANTA's own look as the settings keep it (`07` P8, General's
//! Appearance): the theme (Windows' own mode, or one chosen), the accent
//! (chosen, or the main colour of Windows' wallpaper), the settings
//! window's background, and how large windows are drawn.
//!
//! The wallpaper's colour is read when that choice is made, when VANTA
//! starts, and when Windows says a setting changed and the wallpaper is
//! another file or was written again: on a thread, as the picture is
//! decoded, whose answer comes through the tray's window. No timer.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use vanta_core::bar_look::{Glass, Rgb};
use vanta_core::settings::{self, Settings};
use vanta_ui::glass::Material;
use vanta_ui::tokens::Theme;

use crate::lock_ext::LockSafe;

/// The wallpaper: its file and when it was written.
type Stamp = (PathBuf, SystemTime);

/// The wallpaper whose colour was read last, or is being read.
static READ: Mutex<Option<Stamp>> = Mutex::new(None);
/// A colour read, for the app's thread.
static FOUND: Mutex<Option<Rgb>> = Mutex::new(None);
/// A wallpaper of the tests'.
static FAKE: Mutex<Option<(Stamp, Rgb)>> = Mutex::new(None);

fn stored() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| settings::load_settings(&dir))
        .unwrap_or_default()
}

/// Saves `change`: the settings after it.
fn save(change: impl FnOnce(&mut Settings)) -> Settings {
    let mut s = stored();
    change(&mut s);
    if let Some(dir) = vanta_core::paths::data_dir() {
        if let Err(e) = settings::persist_settings(&dir, &s) {
            super::toasts::unsaved("appearance", &e);
        }
    }
    s
}

/// The theme of VANTA's windows now: a contrast theme goes before the mode
/// chosen, as it does in Windows.
pub fn theme() -> Theme {
    if let Some(theme) = vanta_ui::glass::contrast_theme() {
        return theme;
    }
    let windows_dark = super::windows_theme() == Theme::Dark;
    if settings::wants_dark(&stored().appearance, windows_dark) {
        Theme::Dark
    } else {
        Theme::Light
    }
}

/// The settings window's background: glass, or none for its own colour.
pub fn background() -> Option<Material> {
    match stored().window_glass {
        Glass::Solid => None,
        glass => Some(Material::new(super::bar_parts::kind(glass))),
    }
}

/// `choice`: "auto", "light" or "dark".
pub fn set_theme(choice: &str) {
    save(|s| s.appearance = choice.to_owned());
    if let Some(app) = super::App::running() {
        report(app.follow_theme());
    }
}

/// The accent chosen; none: VANTA's violet.
pub fn set_accent(accent: Option<Rgb>) {
    let s = save(|s| s.accent = accent);
    show_accent(&s);
}

/// Whether the accent is the wallpaper's.
pub fn set_from_wallpaper(on: bool) {
    let s = save(|s| s.accent_from_wallpaper = on);
    if on {
        // Read again even when it is the one read before.
        READ.lock_safe().take();
        if let Some(app) = super::App::running() {
            app.follow_wallpaper();
        }
    }
    show_accent(&s);
}

/// The settings window's background.
pub fn set_background(glass: Glass) {
    save(|s| s.window_glass = glass);
    if let Some(s) = super::App::running().and_then(|app| app.settings()) {
        report(s.follow_background());
    }
}

/// `choice`: "on", "off" or "windows".
pub fn set_motion(choice: &str) {
    let s = save(|s| s.motion = choice.to_owned());
    if let Some(ui) = super::App::running().and_then(|app| app.ui()) {
        ui.motion()
            .force_reduced(settings::reduced_motion(&s.motion));
    }
}

/// How large VANTA's windows are drawn, 1 as Windows scales them.
pub fn set_scale(scale: f64) {
    let s = save(|s| s.interface_scale = scale);
    if let Some(ui) = super::App::running().and_then(|app| app.ui()) {
        ui.set_zoom(settings::interface_scale(s.interface_scale));
    }
}

fn show_accent(s: &Settings) {
    if let Some(app) = super::App::running() {
        report(app.set_accent(s.accent_now()));
    }
}

fn report(done: windows::core::Result<()>) {
    if let Err(e) = done {
        crate::log::error("appearance", &e);
    }
}

/// A wallpaper of the tests' in place of Windows'.
pub fn use_fake(wallpaper: Option<(PathBuf, Rgb)>) {
    *FAKE.lock_safe() = wallpaper.map(|(file, c)| ((file, SystemTime::UNIX_EPOCH), c));
    READ.lock_safe().take();
    FOUND.lock_safe().take();
}

/// How often a wallpaper that does not read is tried, and how long is
/// waited between.
const READS: u32 = 3;
const BETWEEN_READS: Duration = Duration::from_secs(1);

/// The wallpaper `was` could not be read: it is not taken for read, and is
/// tried again the next time Windows says something changed.
fn unread(was: &Stamp) {
    READ.lock_safe().take_if(|now| *now == *was);
}

/// Reads the wallpaper's colour when the accent is taken from it and it is
/// not the one read last; `post` wakes the app's thread once it is read.
pub fn follow_wallpaper(post: impl Fn() + Send + 'static) {
    if !stored().accent_from_wallpaper {
        return;
    }
    let fake = FAKE.lock_safe().clone();
    let now = match &fake {
        Some((stamp, _)) => Some(stamp.clone()),
        None => crate::accent::background_stamp(),
    };
    let Some(now) = now else {
        return;
    };
    if READ.lock_safe().replace(now.clone()).as_ref() == Some(&now) {
        return;
    }
    let read = std::thread::Builder::new()
        .name("wallpaper-colour".into())
        .spawn(move || {
            let colour = match fake {
                Some((_, c)) => Some(c),
                None => (0..READS).find_map(|i| {
                    if i > 0 {
                        // Windows may still be writing it.
                        std::thread::sleep(BETWEEN_READS);
                    }
                    crate::accent::from_background()
                }),
            };
            match colour {
                Some(c) => {
                    *FOUND.lock_safe() = Some(c);
                    post();
                }
                None => unread(&now),
            }
        });
    if let Err(e) = read {
        crate::log::error("appearance", &e);
        READ.lock_safe().take();
    }
}

/// A colour a thread read becomes the accent, on the app's thread.
pub fn arrived() {
    let Some(colour) = FOUND.lock_safe().take() else {
        return;
    };
    let before = stored();
    if !before.accent_from_wallpaper || before.wallpaper_accent == Some(colour) {
        return;
    }
    let s = save(|s| s.wallpaper_accent = Some(colour));
    show_accent(&s);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wallpaper that could not be read is not taken for read: the next
    /// word of Windows' reads it again. One read since stays.
    #[test]
    fn a_wallpaper_that_did_not_read_is_tried_again() {
        let one = (PathBuf::from("one"), SystemTime::UNIX_EPOCH);
        let other = (PathBuf::from("other"), SystemTime::UNIX_EPOCH);
        *READ.lock_safe() = Some(one.clone());
        unread(&other);
        assert_eq!(*READ.lock_safe(), Some(one.clone()));
        unread(&one);
        assert_eq!(*READ.lock_safe(), None);
    }
}
