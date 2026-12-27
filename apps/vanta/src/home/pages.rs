//! The settings window's pages (`02` §8): their groups in the sidebar's
//! order, their icons, titles and descriptions (the glossary's Sections
//! and Pages). The texts are English; the UI shows them through
//! [`tr`](crate::i18n::tr).

use vanta_ui::icon::Icon;
use vanta_ui::widgets::sidebar;

use crate::i18n::tr;

/// A page.
pub struct Page {
    pub icon: Icon,
    pub title: &'static str,
    pub description: &'static str,
}

/// Pages under an overline (none when `title` is empty).
pub struct Group {
    pub title: &'static str,
    pub pages: &'static [Page],
}

const fn page(icon: Icon, title: &'static str, description: &'static str) -> Page {
    Page {
        icon,
        title,
        description,
    }
}

/// The pages, in `02` §8's groups and order.
pub const GROUPS: &[Group] = &[
    Group {
        title: "",
        pages: &[page(
            Icon::LayoutDashboard,
            "Overview",
            "What your computer is doing now, and what VANTA is doing.",
        )],
    },
    Group {
        title: "Performance",
        pages: &[
            page(
                Icon::Gauge,
                "Overlay",
                "The readings shown over your games: which ones, where and how they look.",
            ),
            page(
                Icon::PanelTop,
                "Island",
                "A panel of music, sound, to-dos and more that opens from the overlay.",
            ),
            page(
                Icon::Video,
                "Capture",
                "Record your screen, and keep the last moments with instant replay.",
            ),
            page(
                Icon::Mic,
                "Microphone",
                "A clearer voice in every app: less noise, a steady volume.",
            ),
        ],
    },
    Group {
        title: "Look",
        pages: &[
            page(
                Icon::Palette,
                "Aesthetics",
                "How Windows looks: kits, the taskbar, the clock and the windows.",
            ),
            page(
                Icon::LayoutGrid,
                "Apps",
                "Change the icon of any app you see, and put it back whenever you like.",
            ),
            page(
                Icon::Monitor,
                "Desktop",
                "Your wallpaper: pictures, videos and Wallpaper Engine.",
            ),
        ],
    },
    Group {
        title: "System",
        pages: &[
            page(
                Icon::Wrench,
                "Tweaks",
                "Windows settings for games, privacy and speed; each one can be undone.",
            ),
            page(
                Icon::Sun,
                "Screen light and colour",
                "Your screen's light and colour, set with simple tests, one screen at a time.",
            ),
            page(
                Icon::HeartPulse,
                "Device health",
                "How your disks, battery, memory and temperatures are doing.",
            ),
        ],
    },
    Group {
        title: "App",
        pages: &[
            page(
                Icon::Bell,
                "Alerts",
                "Warnings when a reading goes too far, and when they stay quiet.",
            ),
            page(
                Icon::Keyboard,
                "Shortcuts",
                "The keys that run VANTA's actions; any keys you like.",
            ),
            page(
                Icon::Settings,
                "General",
                "Appearance, language, starting with Windows, updates and backup.",
            ),
        ],
    },
];

/// Every page, counted across the groups as the sidebar counts them.
pub fn all() -> impl Iterator<Item = &'static Page> {
    GROUPS.iter().flat_map(|g| g.pages.iter())
}

/// Where the page titled `title` is, counted across the groups.
pub fn index_of(title: &str) -> Option<usize> {
    all().position(|p| p.title == title)
}

/// The Overview, the first page.
pub fn overview() -> usize {
    index_of("Overview").unwrap_or(0)
}

/// The Aesthetics page (where the taskbar's options belong, `04` S7).
pub fn desktop() -> usize {
    index_of("Desktop").unwrap_or(0)
}

pub fn aesthetics() -> usize {
    index_of("Aesthetics").unwrap_or(0)
}

/// The Overlay page (`07` P9).
pub fn overlay() -> usize {
    index_of("Overlay").unwrap_or(0)
}

/// The Island page (`07` P9).
pub fn island() -> usize {
    index_of("Island").unwrap_or(0)
}

/// The Capture page (`05`).
pub fn capture() -> usize {
    index_of("Capture").unwrap_or(0)
}

/// The Apps page (`07` P1).
pub fn apps() -> usize {
    index_of("Apps").unwrap_or(0)
}

/// The Tweaks page (`07` P2).
pub fn tweaks() -> usize {
    index_of("Tweaks").unwrap_or(0)
}

/// The General page (where diagnostics belong, `07` P8).
pub fn general() -> usize {
    index_of("General").unwrap_or(0)
}

/// The sidebar's groups, in the UI's language.
pub fn sidebar() -> Vec<sidebar::Group<'static>> {
    GROUPS
        .iter()
        .map(|g| sidebar::Group {
            title: tr(g.title),
            pages: g
                .pages
                .iter()
                .map(|p| sidebar::Page {
                    icon: p.icon,
                    label: tr(p.title),
                })
                .collect(),
        })
        .collect()
}
