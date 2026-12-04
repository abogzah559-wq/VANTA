//! What VANTA Files needs to look like File Explorer: Windows' own fonts
//! (Segoe UI and its icon font, read from the machine), Windows' own names
//! for folders and file types, dates in the user's own format, and the
//! language File Explorer speaks.
#![allow(unsafe_code)] // Win32 FFI below.

use std::time::SystemTime;

/// The icon font's family name.
pub const ICONS: &str = "segoe-icons";

/// Segoe Fluent Icons code points used by File Explorer.
pub mod glyph {
    pub const BACK: char = '\u{E72B}';
    pub const FORWARD: char = '\u{E72A}';
    pub const UP: char = '\u{E74A}';
    pub const REFRESH: char = '\u{E72C}';
    pub const ADD: char = '\u{E710}';
    pub const NEW: char = '\u{ECC8}';
    pub const CLOSE: char = '\u{E8BB}';
    pub const MINIMIZE: char = '\u{E921}';
    pub const MAXIMIZE: char = '\u{E922}';
    pub const RESTORE: char = '\u{E923}';
    pub const SEARCH: char = '\u{E721}';
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const CHEVRON_LEFT: char = '\u{E76B}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
    pub const CHEVRON_UP: char = '\u{E70E}';
    pub const CUT: char = '\u{E8C6}';
    pub const COPY: char = '\u{E8C8}';
    pub const PASTE: char = '\u{E77F}';
    pub const RENAME: char = '\u{E8AC}';
    pub const SHARE: char = '\u{E72D}';
    pub const DELETE: char = '\u{E74D}';
    pub const SORT: char = '\u{E8CB}';
    pub const VIEW: char = '\u{E7B3}';
    pub const MORE: char = '\u{E712}';
    pub const DETAILS_PANE: char = '\u{E8A0}';
    pub const PIN: char = '\u{E718}';
    pub const PC: char = '\u{E7F4}';
    pub const LIST: char = '\u{E8FD}';
    pub const TILES: char = '\u{ECA5}';
    pub const CHECK: char = '\u{E73E}';
}

/// Whether Windows (and so File Explorer) speaks Arabic for this user.
pub fn arabic() -> bool {
    #[cfg(windows)]
    {
        // SAFETY: no arguments; returns a language id.
        let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        id & 0x3ff == 0x01
    }
    #[cfg(not(windows))]
    false
}

/// English or Arabic, as File Explorer would say it.
pub fn t(en: &'static str, ar: &'static str) -> &'static str {
    static AR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *AR.get_or_init(arabic) {
        ar
    } else {
        en
    }
}

/// VANTA's fonts with Segoe UI first (File Explorer's font) and the
/// Segoe icon font as [`ICONS`]; both read from Windows' font folder.
pub fn fonts() -> egui::FontDefinitions {
    let mut defs = crate::fonts::app_font_definitions();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    let read = |names: &[&str]| names.iter().find_map(|n| std::fs::read(dir.join(n)).ok());
    if let Some(bytes) = read(&["segoeui.ttf"]) {
        defs.font_data.insert(
            "segoe-ui".into(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        if let Some(list) = defs.families.get_mut(&egui::FontFamily::Proportional) {
            list.insert(0, "segoe-ui".into());
        }
    }
    if let Some(bytes) = read(&["seguisb.ttf"]) {
        defs.font_data.insert(
            "segoe-ui-semibold".into(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut list = vec!["segoe-ui-semibold".to_owned()];
        if let Some(rest) = defs.families.get(&egui::FontFamily::Proportional) {
            list.extend(rest.iter().cloned());
        }
        defs.families
            .insert(egui::FontFamily::Name("segoe-semibold".into()), list);
        SEMIBOLD.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(bytes) = read(&["SegoeIcons.ttf", "segmdl2.ttf"]) {
        defs.font_data.insert(
            ICONS.into(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        defs.families
            .insert(egui::FontFamily::Name(ICONS.into()), vec![ICONS.into()]);
    }
    defs
}

/// The semibold text font (falls back to the regular one).
pub fn semibold(size: f32) -> egui::FontId {
    if SEMIBOLD.load(std::sync::atomic::Ordering::Relaxed) {
        egui::FontId::new(size, egui::FontFamily::Name("segoe-semibold".into()))
    } else {
        egui::FontId::proportional(size)
    }
}

static SEMIBOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The icon font at `size`.
pub fn icons(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(ICONS.into()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The name File Explorer shows for a folder or drive ("Downloads" in the
/// user's language, "Local Disk (C:)").
#[cfg(windows)]
pub fn display_name(path: &std::path::Path) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_DISPLAYNAME};
    let w = wide(&path.to_string_lossy());
    let mut info = SHFILEINFOW::default();
    // SAFETY: `w` is NUL-terminated and outlives the call; `info` is a live
    // SHFILEINFOW and its exact size is passed; no icon is asked for.
    let got = unsafe {
        SHGetFileInfoW(
            PCWSTR(w.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        )
    };
    if got == 0 {
        return None;
    }
    let end = info
        .szDisplayName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDisplayName.len());
    let s = String::from_utf16_lossy(&info.szDisplayName[..end]);
    (!s.is_empty()).then_some(s)
}

#[cfg(not(windows))]
pub fn display_name(_path: &std::path::Path) -> Option<String> {
    None
}

/// A date and time the way File Explorer writes it for this user (short
/// date, time without seconds, in the user's own format and digits).
pub fn date_text(t: SystemTime) -> String {
    use chrono::{Datelike, Timelike};
    let local = chrono::DateTime::<chrono::Local>::from(t);
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::Globalization::{
            GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS,
        };
        let st = SYSTEMTIME {
            wYear: local.year() as u16,
            wMonth: local.month() as u16,
            wDayOfWeek: local.weekday().num_days_from_sunday() as u16,
            wDay: local.day() as u16,
            wHour: local.hour() as u16,
            wMinute: local.minute() as u16,
            wSecond: local.second() as u16,
            wMilliseconds: 0,
        };
        let mut d = [0u16; 80];
        let mut tm = [0u16; 80];
        // SAFETY: `st` is a valid SYSTEMTIME; the buffers are live and their
        // lengths are passed; a null locale name means the user's default.
        let (nd, nt) = unsafe {
            (
                GetDateFormatEx(
                    windows::core::PCWSTR::null(),
                    DATE_SHORTDATE,
                    Some(&st),
                    windows::core::PCWSTR::null(),
                    Some(&mut d),
                    windows::core::PCWSTR::null(),
                ),
                GetTimeFormatEx(
                    windows::core::PCWSTR::null(),
                    TIME_NOSECONDS,
                    Some(&st),
                    windows::core::PCWSTR::null(),
                    Some(&mut tm),
                ),
            )
        };
        if nd > 1 && nt > 1 {
            return format!(
                "{} {}",
                String::from_utf16_lossy(&d[..nd as usize - 1]),
                String::from_utf16_lossy(&tm[..nt as usize - 1])
            );
        }
    }
    local.format("%Y-%m-%d %H:%M").to_string()
}

/// Rounded corners for a window without Windows' frame (Windows 11).
pub fn round_corners(hwnd: isize) {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
        };
        let pref = DWMWCP_ROUND;
        // SAFETY: plain-value arguments; DWM validates the handle; the
        // attribute's value is a live 4-byte enum and its size is passed.
        unsafe {
            let _ = DwmSetWindowAttribute(
                windows::Win32::Foundation::HWND(hwnd as *mut _),
                DWMWA_WINDOW_CORNER_PREFERENCE,
                std::ptr::from_ref(&pref).cast(),
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = hwnd;
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_date_has_text() {
        assert!(!super::date_text(std::time::SystemTime::now()).is_empty());
    }
}
