//! Search across the app: the box at the top of the sidebar finds any
//! option on any page by its name, in the language shown or in English,
//! and opens the page (and, in Aesthetics, the section) it is on.

use super::control::Page;
use crate::i18n::tr;

/// One thing that can be found: its name as the page shows it, where it
/// is, and other words people type for it.
pub struct Entry {
    pub title: &'static str,
    pub page: Page,
    /// The section of Aesthetics it is in (`aesthetics_page::sec`).
    pub section: Option<usize>,
    pub also: &'static str,
}

const fn e(title: &'static str, page: Page, also: &'static str) -> Entry {
    Entry {
        title,
        page,
        section: None,
        also,
    }
}

const fn a(title: &'static str, section: usize, also: &'static str) -> Entry {
    Entry {
        title,
        page: Page::Aesthetics,
        section: Some(section),
        also,
    }
}

/// Every option worth finding, page by page.
pub const INDEX: &[Entry] = &[
    // Overview
    e(
        "Overview",
        Page::Overview,
        "home status health cpu gpu ram temperature حرارة حالة",
    ),
    // Overlay
    e("Overlay", Page::Overlay, "fps hud stats frames إطارات"),
    e("Show overlay", Page::Overlay, "fps hud"),
    e("Layout", Page::Overlay, "overlay order"),
    e(
        "Metrics",
        Page::Overlay,
        "fps cpu gpu ram temperature overlay",
    ),
    e("Presets", Page::Overlay, "overlay"),
    e(
        "Frame time graph",
        Page::Overlay,
        "fps frametime graph 1% low stutter رسم",
    ),
    e("Shape", Page::Overlay, "overlay"),
    e("Position", Page::Overlay, "overlay corner place"),
    e("Distance from the edge", Page::Overlay, "overlay margin"),
    e("Opacity", Page::Overlay, "overlay transparency"),
    e("Roundness", Page::Overlay, "overlay corners"),
    e("Warning colours", Page::Overlay, "overlay"),
    e("Hide from captures", Page::Overlay, "overlay recording"),
    e("Island", Page::Overlay, "notch music"),
    e("Click-through", Page::Overlay, "overlay mouse"),
    e(
        "Game profiles",
        Page::Overlay,
        "per game profile overlay recording screen لعبة بروفايل",
    ),
    // Capture
    e(
        "Capture",
        Page::Capture,
        "record recording clip video تسجيل",
    ),
    e("Instant replay", Page::Capture, "clip last seconds"),
    e("When", Page::Capture, "replay only in games always desktop"),
    e("Length", Page::Capture, "replay minutes size table"),
    e(
        "Where it is kept",
        Page::Capture,
        "replay memory drive buffer",
    ),
    e("Memory limit", Page::Capture, "replay ram size"),
    e("Drive folder", Page::Capture, "replay buffer disk location"),
    e("Quality", Page::Capture, "recording bitrate"),
    e("Frame rate", Page::Capture, "recording fps"),
    e("Microphone", Page::Capture, "mic recording voice"),
    e("Microphone level", Page::Capture, "mic volume"),
    e("Mouse pointer", Page::Capture, "cursor recording"),
    e("Folder", Page::Capture, "recordings saving path"),
    // Aesthetics: taskbar
    a("Kits", 7, "themes ready looks"),
    a("Widgets panel", 9, "tools clipboard history calendar prayer times world clocks notes timer pomodoro stopwatch usb eject screen time wifi bluetooth search calculator shelf desktops tray"),
    a("Taskbar theme", 0, "taskbar look pills glass clear"),
    a("Taskbar alignment", 0, "center left"),
    a("Taskbar buttons", 0, "combine labels"),
    a("Search on the taskbar", 0, "search box"),
    a("Task view button", 0, ""),
    a("Seconds on the clock", 4, ""),
    a("Hide the taskbar by itself", 0, "auto hide"),
    a("Start button", 0, "hide start"),
    a("Icon size", 0, "taskbar icons"),
    a("Space between icons", 0, "taskbar spacing"),
    a("Icons grow under the pointer", 0, "dock magnify hover"),
    a("Start menu", 1, "start look"),
    a("Quick settings", 1, "panel wifi volume"),
    a("File Explorer", 3, "folders tabs"),
    a("Settings app", 3, "windows settings look"),
    a("Clock and date", 4, "taskbar clock time"),
    a("Weather", 5, "taskbar temperature city"),
    // Aesthetics: desktop
    a("Shortcut arrows", 6, "icons"),
    a("Icons on the desktop", 6, "hide icons"),
    a("Double-click hides the icons", 6, "clean desktop"),
    // Aesthetics: windows and colours
    a("Apps", 2, "dark light mode"),
    a("Taskbar and Start", 2, "dark light mode"),
    a("Transparency effects", 2, "mica acrylic"),
    a("Accent colour", 2, "color highlight wallpaper"),
    a("Accent colour on title bars", 2, "color"),
    a("Window corners", 2, "round square"),
    a("Window border", 2, "outline colour"),
    a("Title bars", 2, "dark mica"),
    a("Windows that stick", 2, "snap edges magnet"),
    // Aesthetics: handy extras
    a("Dock", 8, "launcher"),
    a("Volume on the taskbar", 8, "wheel scroll sound"),
    a(
        "Middle click closes the app",
        8,
        "taskbar wheel click close",
    ),
    a("Taskbar hides for full windows", 8, "auto hide maximized"),
    a("Alt + drag moves windows", 8, "move window"),
    a(
        "Ctrl + Shift + wheel: see-through windows",
        8,
        "transparent opacity",
    ),
    a("Keep a window on top", 8, "pin always"),
    // Apps
    e("Apps", Page::Apps, "icons shortcuts change icon أيقونات"),
    // Tweaks
    e(
        "Tweaks",
        Page::Tweaks,
        "optimize performance gaming speed تسريع",
    ),
    // Desktop
    e("Desktop", Page::Desktop, "wallpaper background خلفية"),
    e("Wallpaper Engine", Page::Desktop, "live wallpaper"),
    e("Background", Page::Desktop, "wallpaper picture video"),
    e("Fit", Page::Desktop, "wallpaper fill stretch"),
    e("Darken", Page::Desktop, "wallpaper dim"),
    e(
        "Pause the video",
        Page::Desktop,
        "wallpaper battery fullscreen",
    ),
    // Display
    e(
        "Screen light and colour",
        Page::Display,
        "brightness contrast gamma night warm سطوع",
    ),
    e("Calibrate this screen", Page::Display, "test colours"),
    e(
        "Last calibration",
        Page::Display,
        "before after compare result معايرة",
    ),
    e("HDR", Page::Display, ""),
    // Alerts
    e("Alerts", Page::Alerts, "notifications warnings تنبيهات"),
    e("VANTA's notifications", Page::Alerts, "banner"),
    e("Critical alerts", Page::Alerts, "temperature"),
    e("Thresholds", Page::Alerts, "limits temperature usage"),
    e("Microphone muted or unmuted", Page::Alerts, "mic"),
    e(
        "Do not disturb",
        Page::Alerts,
        "quiet silence focus game recording عدم الازعاج",
    ),
    // Shortcuts
    e("Shortcuts", Page::Shortcuts, "hotkeys keys keyboard اختصار"),
    // General
    e("General", Page::General, "settings"),
    e("Start with Windows", Page::General, "startup boot"),
    e("Language", Page::General, "arabic english لغة"),
    e("Welcome tour", Page::General, "first run intro guide"),
    e(
        "CPU temperature",
        Page::General,
        "pawnio driver kernel anti-cheat sensors watts تعريف حرارة المعالج",
    ),
    e("Font", Page::General, "typeface"),
    e(
        "Backup",
        Page::General,
        "export import restore save settings another pc نسخ",
    ),
    e("Save a backup", Page::General, "export"),
    e("Restore from a backup", Page::General, "import"),
    e("Updates", Page::General, "version"),
    e(
        "Reset everything VANTA changed",
        Page::General,
        "restore defaults undo",
    ),
    e("Session recording", Page::General, "history"),
    e(
        "What VANTA changed",
        Page::General,
        "undo changes list applied revert تراجع",
    ),
];

/// Text made plain for matching: lower case; Arabic without its marks and
/// with the letters people type one for another made the same.
pub fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c, '\u{064B}'..='\u{0652}' | '\u{0670}' | '\u{0640}'))
        .map(|c| match c {
            'أ' | 'إ' | 'آ' => 'ا',
            'ة' => 'ه',
            'ى' => 'ي',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// How well `query` (already folded, split in words) finds an entry: lower
/// is better, `None` is no match. `shown` is the name as the page shows it.
fn rank(words: &[&str], title: &str, shown: &str, also: &str, page: &str) -> Option<u8> {
    let (title, shown) = (fold(title), fold(shown));
    let whole = words.join(" ");
    if title.starts_with(&whole) || shown.starts_with(&whole) {
        return Some(0);
    }
    let in_name = |w: &&str| title.contains(*w) || shown.contains(*w);
    if words.iter().all(in_name) {
        return Some(1);
    }
    let rest = format!("{} {}", fold(also), fold(page));
    words
        .iter()
        .all(|w| in_name(w) || rest.contains(*w))
        .then_some(2)
}

/// A found option: its name, the page's name, and where to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub page: Page,
    pub section: Option<usize>,
}

/// The page's name in the sidebar.
pub fn page_name(page: Page) -> &'static str {
    match page {
        Page::Overview => "Overview",
        Page::Overlay => "Overlay",
        Page::Capture => "Capture",
        Page::Tweaks => "Tweaks",
        Page::Aesthetics => "Aesthetics",
        Page::Apps => "Apps",
        Page::Alerts => "Alerts",
        Page::Desktop => "Desktop",
        Page::Display => "Screen light and colour",
        Page::Shortcuts => "Shortcuts",
        Page::General => "General",
    }
}

/// What `query` finds, best first, at most `limit`.
pub fn find(query: &str, limit: usize) -> Vec<Hit> {
    let folded = fold(query);
    let words: Vec<&str> = folded.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, Hit)> = Vec::new();
    for en in INDEX {
        let page = format!("{} {}", page_name(en.page), tr(page_name(en.page)));
        if let Some(r) = rank(&words, en.title, tr(en.title), en.also, &page) {
            found.push((
                r,
                Hit {
                    title: en.title.to_owned(),
                    page: en.page,
                    section: en.section,
                },
            ));
        }
    }
    // Every tweak, by its own name.
    for t in tzt_core::tweaks::catalog::all() {
        let page = format!("Tweaks {}", tr("Tweaks"));
        if let Some(r) = rank(&words, t.title, tr(t.title), "", &page) {
            found.push((
                r,
                Hit {
                    title: t.title.to_owned(),
                    page: Page::Tweaks,
                    section: None,
                },
            ));
        }
    }
    found.sort_by_key(|(r, _)| *r);
    // The same name on the same page once (a page and its first group can
    // share a name).
    let mut out: Vec<Hit> = Vec::new();
    for (_, hit) in found {
        if !out.contains(&hit) {
            out.push(hit);
        }
        if out.len() == limit {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_is_matched_however_it_is_typed() {
        assert_eq!(fold("الإِعدادات"), fold("الاعدادات"));
        assert_eq!(fold("خلفيّة"), fold("خلفيه"));
        assert_eq!(fold("Taskbar"), "taskbar");
    }

    #[test]
    fn a_name_is_found_by_its_start_before_anything_else() {
        let hits = find("accent", 10);
        assert_eq!(hits[0].title, "Accent colour");
        assert_eq!(hits[0].page, Page::Aesthetics);
        assert_eq!(hits[0].section, Some(2));
    }

    #[test]
    fn other_words_for_a_thing_find_it_too() {
        assert!(find("snap", 10)
            .iter()
            .any(|h| h.title == "Windows that stick"));
        assert!(find("fps", 10).iter().any(|h| h.page == Page::Overlay));
        assert!(find("hotkeys", 10)
            .iter()
            .any(|h| h.page == Page::Shortcuts));
    }

    #[test]
    fn every_word_must_be_there() {
        assert!(find("taskbar theme", 10)
            .iter()
            .any(|h| h.title == "Taskbar theme"));
        assert!(find("taskbar zzzz", 10).is_empty());
        assert!(find("   ", 10).is_empty());
    }

    #[test]
    fn the_list_is_cut_at_the_limit_and_has_no_twins() {
        let hits = find("a", 5);
        assert_eq!(hits.len(), 5);
        for (i, h) in hits.iter().enumerate() {
            assert!(!hits[..i].contains(h));
        }
    }

    #[test]
    fn sections_are_only_for_aesthetics_and_exist() {
        for en in INDEX {
            match en.section {
                Some(s) => {
                    assert_eq!(en.page, Page::Aesthetics, "{}", en.title);
                    assert!(
                        s <= crate::windows::aesthetics_page::sec::WIDGETS,
                        "{}",
                        en.title
                    );
                }
                None => assert_ne!(en.page, Page::Aesthetics, "{}", en.title),
            }
        }
    }
}
