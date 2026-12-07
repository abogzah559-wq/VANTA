//! Everything VANTA changed in Windows, put back.
//!
//! What VANTA changes in Windows stays when VANTA is closed or removed:
//! tweaks and the looks are Windows' own settings, the picture background
//! is a picture Windows shows. This module undoes all of it at once — the
//! "Reset everything" button — back to how Windows was before VANTA first
//! changed it (or Windows' own defaults when that wasn't recorded).

use std::path::{Path, PathBuf};
use tzt_core::settings::Settings;

pub(crate) fn looks_file(dir: &Path) -> PathBuf {
    dir.join("looks-before.json")
}

/// Records how Windows looked before VANTA's first change of its looks
/// (once: later calls keep the first record).
pub fn remember_looks(dir: &Path) {
    let file = looks_file(dir);
    if file.exists() {
        return;
    }
    let l = crate::aesthetics::read();
    let _ = std::fs::create_dir_all(dir);
    let json = serde_json::json!({
        "align": l.align,
        "combine": l.combine,
        "search": l.search,
        "taskView": l.task_view,
        "autoHide": l.auto_hide,
        "smallIcons": l.small_icons,
        "arrows": l.arrows,
        "desktopIcons": l.desktop_icons,
        "darkApps": l.dark_apps,
        "darkSystem": l.dark_system,
        "transparency": l.transparency,
        "accentTitles": l.accent_titles,
        "seconds": l.seconds,
    });
    let _ = tzt_core::settings::write_whole(file, json.to_string());
}

/// How Windows looked before VANTA, or Windows' own defaults.
pub(crate) fn looks_before(dir: &Path) -> crate::aesthetics::Looks {
    let win11 = crate::tweaks::is_windows_11();
    let defaults = crate::aesthetics::Looks {
        align: u32::from(win11),
        combine: 0,
        search: 2,
        task_view: true,
        auto_hide: false,
        small_icons: false,
        arrows: true,
        desktop_icons: true,
        dark_apps: false,
        dark_system: true,
        transparency: true,
        accent_titles: false,
        seconds: false,
    };
    let Some(v) = std::fs::read_to_string(looks_file(dir))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    else {
        return defaults;
    };
    let n = |k: &str, d: u32| {
        v.get(k)
            .and_then(serde_json::Value::as_u64)
            .map_or(d, |x| x as u32)
    };
    let b = |k: &str, d: bool| v.get(k).and_then(serde_json::Value::as_bool).unwrap_or(d);
    crate::aesthetics::Looks {
        align: n("align", defaults.align),
        combine: n("combine", defaults.combine),
        search: n("search", defaults.search),
        task_view: b("taskView", defaults.task_view),
        auto_hide: b("autoHide", defaults.auto_hide),
        small_icons: b("smallIcons", defaults.small_icons),
        arrows: b("arrows", defaults.arrows),
        desktop_icons: b("desktopIcons", defaults.desktop_icons),
        dark_apps: b("darkApps", defaults.dark_apps),
        dark_system: b("darkSystem", defaults.dark_system),
        transparency: b("transparency", defaults.transparency),
        accent_titles: b("accentTitles", defaults.accent_titles),
        seconds: b("seconds", defaults.seconds),
    }
}

/// How the reset went: what could not be put back.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub failed: Vec<String>,
    /// Explorer must start again for some of it to show.
    pub restart_explorer: bool,
}

/// Turns off VANTA's own effects and gives the background back to Windows:
/// the settings part of the reset.
pub fn reset_settings(s: &mut Settings) {
    let d = Settings::default();
    s.screen_filter = d.screen_filter.clone();
    s.picture_dim = 0.0;
    s.video_wallpaper_enabled = false;
    s.desktop_background = None;
    for look in s.profile_looks.values_mut() {
        look.desktop_background = None;
    }
    s.tweak_volume_wheel = d.tweak_volume_wheel;
    s.tweak_alt_drag = d.tweak_alt_drag;
    s.tweak_wheel_opacity = d.tweak_wheel_opacity;
    s.tweak_hide_start = d.tweak_hide_start;
    s.tweak_middle_close = d.tweak_middle_close;
    s.tweak_hide_filled = d.tweak_hide_filled;
    s.tweak_desktop_double = d.tweak_desktop_double;
    s.taskbar_style = d.taskbar_style;
}

/// Puts back what VANTA changed in Windows' own settings: every tweak and
/// the looks. Blocks for a few seconds: call it off the UI thread.
pub fn reset_windows(dir: &Path) -> Report {
    let mut report = Report::default();
    // Tweaks: every one that is on, off again (each puts back what was
    // there before it).
    let on: Vec<(String, bool)> = tzt_core::tweaks::catalog::all()
        .iter()
        .filter(|t| tzt_core::tweaks::is_on(t) == Some(true))
        .map(|t| (t.id.to_owned(), false))
        .collect();
    if !on.is_empty() {
        report.failed.extend(tzt_core::tweaks::apply(dir, &on));
    }
    // The looks of the taskbar, the colours and the icons.
    let have = crate::aesthetics::read();
    let want = looks_before(dir);
    if have != want {
        report.restart_explorer |= crate::aesthetics::apply(&have, &want);
    }
    // Folders open in File Explorer again.
    if crate::files_default::is_on() {
        crate::files_default::undo();
    }
    // The apps' icons on the desktop back to their own.
    crate::desktop_icons::restore_all();
    // The shortcuts to Store apps VANTA put on the desktop go with them.
    crate::store_apps::remove_made();
    // The dock closed and no longer started with Windows.
    if crate::dock_link::enabled() {
        crate::dock_link::set_enabled(false);
    }
    // The taskbar's own look: Windows 10's effect off, and on Windows 11
    // every add-on of the engine inside Explorer (theme, Start button,
    // clock, weather) cleared.
    crate::tweaks::set_taskbar("normal");
    crate::weather::reset();
    crate::taskbar_clock::reset();
    // The panel of small tools off, and the tray icons it moved back.
    crate::widgets::reset();
    crate::shell_mods::reset();
    // Every window's corners, border and title bar as Windows draws them.
    crate::window_look::reset();
    crate::window_snap::reset();
    // Windows' accent colour as it was before VANTA chose it.
    crate::accent::reset();
    // The taskbar back in view if VANTA hid it for a window filling the screen.
    crate::taskbar_extras::leave();
    // The taskbar back at the bottom (Windows 10).
    if !crate::tweaks::is_windows_11() && crate::tweaks::taskbar_edge().is_some_and(|e| e != 3) {
        crate::tweaks::set_taskbar_edge(3);
    }
    // Windows made see-through or pinned on top while VANTA ran.
    crate::tweaks::restore_windows();
    // Every screen's colour back to plain.
    crate::display_control::reset_all();
    crate::windows::display_page::forget_all();
    // What a replay kept on a drive left there.
    crate::capture_link::clear_buffers(dir);
    report
}
