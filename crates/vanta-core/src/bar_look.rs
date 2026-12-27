//! The VANTA bar's look by parts (`04` S1.8): what the bar is laid on,
//! what lies behind each app, the mark under a running app, the sizes, the
//! names, magnifying, the floating bar's corners and margins, and hiding.
//! A ready-made theme is only a set of values for these parts ([`theme`]);
//! once one of them is changed the look is nobody's ([`theme_of`]). The
//! default is Windows 11's taskbar. The parts and the themes they share
//! with it are 0.1.0's taskbar look (`taskbar_look.rs`), which changed
//! Windows' own taskbar.

use serde::{Deserialize, Serialize};

/// A colour: red, green, blue.
pub type Rgb = [u8; 3];

/// A glass material of `02` §3, or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Glass {
    /// No glass: the surface's own colour.
    Solid,
    Clear,
    /// Windows 11's taskbar is acrylic.
    #[default]
    Frosted,
    Liquid,
    Satin,
    Smoked,
}

impl Glass {
    pub const ALL: [Glass; 6] = [
        Glass::Solid,
        Glass::Clear,
        Glass::Frosted,
        Glass::Liquid,
        Glass::Satin,
        Glass::Smoked,
    ];
}

/// What the bar is laid on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Back {
    /// Glass, or the surface's own colour.
    Glass(Glass),
    /// One colour ([`BarLook::back_colour`]).
    Colour,
    /// Two colours, one into the other along the bar.
    Gradient,
}

impl Default for Back {
    fn default() -> Self {
        Back::Glass(Glass::default())
    }
}

/// What lies behind each app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plate {
    /// As Windows 11 draws it: a plate under the pointer and the app in
    /// front.
    #[default]
    Windows,
    /// Nothing.
    None,
    /// A plate with the corners chosen.
    Square,
    /// A plate rounded all the way.
    Pill,
    /// A line round the app, nothing inside.
    Outline,
}

/// The mark of a running app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    /// Windows 11's: a short line, longer for the app in front.
    #[default]
    Line,
    Dot,
    Pill,
    /// A soft light behind the icon.
    Glow,
    Hidden,
}

/// Which side of the app its mark is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkSide {
    /// The screen's edge, as Windows 11's under its apps.
    #[default]
    Edge,
    /// Away from it.
    Inner,
}

/// When an app's name shows beside its icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Labels {
    /// As Windows 11's taskbar does unless told otherwise.
    #[default]
    Never,
    /// The app in front only.
    Active,
    Always,
}

/// When the bar hides at its screen's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hide {
    #[default]
    Never,
    Always,
    /// Only while a window reaches under it.
    Smart,
}

/// How a window goes into its app when it is minimised (`04` S1.9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Minimise {
    /// As Windows 11 does: it shrinks toward its app and fades, when
    /// Windows animates windows.
    #[default]
    Windows,
    /// macOS's genie (Muelle's): it pours into its app.
    Genie,
}

/// The ranges the parts' numbers keep to.
pub mod range {
    use std::ops::RangeInclusive;

    /// `04` S1.8.
    pub const ICON: RangeInclusive<u8> = 20..=64;
    /// `04` S1.8.
    pub const HEIGHT: RangeInclusive<u8> = 36..=88;
    /// 0–100 %.
    pub const PERCENT: RangeInclusive<u8> = 0..=100;
    /// DIP between two apps' plates: from none to Muelle's widest (its
    /// "spacious" density).
    pub const GAP: RangeInclusive<u8> = 0..=16;
    /// A plate's corners, DIP (0.1.0's).
    pub const PLATE_RADIUS: RangeInclusive<u8> = 0..=16;
    /// A plate's line, DIP (0.1.0's).
    pub const BORDER: RangeInclusive<u8> = 0..=3;
    /// A floating bar's corners, DIP: up to half the deepest bar; a bar's
    /// own depth halves it again (`BarLook::corner_for`).
    pub const CORNER: RangeInclusive<u8> = 0..=44;
    /// How far a floating bar stands from the screen's edges, DIP
    /// (0.1.0's).
    pub const MARGIN: RangeInclusive<u8> = 0..=12;
}

/// Windows 11's taskbar, DIP (`_dev/research/taskbar-parity.md`).
pub mod windows {
    pub const ICON: u8 = 24;
    pub const HEIGHT: u8 = 48;
    /// 44-DIP slots, 40-DIP plates.
    pub const GAP: u8 = 4;
}

/// The bar's parts. The default is Windows 11's taskbar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarLook {
    pub back: Back,
    /// A coloured bar's colour; a gradient's first.
    pub back_colour: Rgb,
    /// A gradient's second colour.
    pub back_colour2: Rgb,
    /// How strong the back is, 0–100: glass, where its own knob (`02` §3)
    /// lies in the range the user may move it; a colour, how much of it
    /// shows. `None`: the glass's own; a colour shows whole.
    pub back_strength: Option<u8>,
    /// How much the bar is darkened, 0–100.
    pub back_dim: u8,
    /// Glass's tint colour; `None`: the material's own.
    pub back_tint: Option<Rgb>,
    /// The hairline along the bar's inner side.
    pub line: bool,
    pub plate: Plate,
    /// What a plate is made of.
    pub plate_glass: Glass,
    pub plate_radius: u8,
    /// Its line, DIP (an outline's, or round a plate).
    pub plate_border: u8,
    /// How much of the plate (or the outline) shows, 0–100.
    pub plate_opacity: u8,
    /// Its colour; `None`: white.
    pub plate_colour: Option<Rgb>,
    pub mark: Mark,
    pub mark_side: MarkSide,
    /// Its colour; `None`: the accent colour.
    pub mark_colour: Option<Rgb>,
    /// The app in front stands out (Windows 11's raised plate).
    pub highlight: bool,
    /// DIP.
    pub icon: u8,
    /// DIP.
    pub height: u8,
    /// DIP between two apps' plates.
    pub gap: u8,
    pub labels: Labels,
    /// An app under the pointer grows, its neighbours making room
    /// (Muelle's).
    pub magnify: bool,
    /// A floating bar's corners; `None`: `r.xl` (`04` S1.7).
    pub corner: Option<u8>,
    /// How far a floating bar stands from the screen's edges; `None`: 8
    /// (`04` S1.7).
    pub margin: Option<u8>,
    pub hide: Hide,
    /// An app hops while it opens and when it asks for attention (macOS's
    /// Dock, Muelle's); Windows 11's taskbar does not.
    pub bounce: bool,
    pub minimise: Minimise,
}

impl Default for BarLook {
    fn default() -> Self {
        BarLook {
            back: Back::default(),
            back_colour: [16, 16, 20],
            back_colour2: [44, 38, 84],
            back_strength: None,
            back_dim: 0,
            back_tint: None,
            line: true,
            plate: Plate::Windows,
            plate_glass: Glass::Clear,
            plate_radius: 8,
            plate_border: 1,
            plate_opacity: 15,
            plate_colour: None,
            mark: Mark::Line,
            mark_side: MarkSide::Edge,
            mark_colour: None,
            highlight: true,
            icon: windows::ICON,
            height: windows::HEIGHT,
            gap: windows::GAP,
            labels: Labels::Never,
            magnify: false,
            corner: None,
            margin: None,
            hide: Hide::Never,
            bounce: false,
            minimise: Minimise::Windows,
        }
    }
}

impl BarLook {
    /// The same parts with every number in its range.
    pub fn clamped(&self) -> BarLook {
        let fit = |v: u8, r: &std::ops::RangeInclusive<u8>| v.clamp(*r.start(), *r.end());
        BarLook {
            back_strength: self.back_strength.map(|s| fit(s, &range::PERCENT)),
            back_dim: fit(self.back_dim, &range::PERCENT),
            plate_radius: fit(self.plate_radius, &range::PLATE_RADIUS),
            plate_border: fit(self.plate_border, &range::BORDER),
            plate_opacity: fit(self.plate_opacity, &range::PERCENT),
            icon: fit(self.icon, &range::ICON),
            height: fit(self.height, &range::HEIGHT),
            gap: fit(self.gap, &range::GAP),
            corner: self.corner.map(|c| fit(c, &range::CORNER)),
            margin: self.margin.map(|m| fit(m, &range::MARGIN)),
            ..self.clone()
        }
    }
}

/// The ready-made themes, in the order they are offered: id and name.
pub const THEMES: [(&str, &str); 9] = [
    ("windows", "Windows"),
    ("clear", "Clear"),
    ("frosted", "Frosted"),
    ("liquid", "Liquid"),
    ("satin", "Satin"),
    ("smoked", "Smoked"),
    ("midnight", "Midnight"),
    ("outline", "Outline"),
    ("pills", "Pills"),
];

/// What a look is once one of a theme's parts was changed.
pub const CUSTOM: &str = "custom";

/// The parts theme `id` sets; `None` for an id that is not a theme's. Each
/// sets the look's parts and leaves its sizes, names, motion, floating and
/// hiding as they are (`keep`).
pub fn theme(id: &str, keep: &BarLook) -> Option<BarLook> {
    let base = keeping(&BarLook::default(), keep);
    let glass = |g: Glass| BarLook {
        back: Back::Glass(g),
        ..base.clone()
    };
    Some(match id {
        "windows" => base,
        // 0.1.0's: nothing round the bar.
        "clear" => BarLook {
            line: false,
            ..glass(Glass::Clear)
        },
        // 0.1.0's: square plates of glass on frosted glass.
        "frosted" => BarLook {
            plate: Plate::Square,
            plate_radius: 8,
            plate_border: 0,
            plate_opacity: 12,
            ..glass(Glass::Frosted)
        },
        "liquid" => glass(Glass::Liquid),
        "satin" => glass(Glass::Satin),
        "smoked" => glass(Glass::Smoked),
        // 0.1.0's: black, a white mark.
        "midnight" => BarLook {
            back: Back::Colour,
            back_colour: [0, 0, 0],
            line: false,
            mark_colour: Some([255, 255, 255]),
            ..base
        },
        // 0.1.0's: glass squares with a line round them on a clear bar.
        "outline" => BarLook {
            line: false,
            plate: Plate::Outline,
            plate_radius: 8,
            plate_border: 1,
            plate_opacity: 30,
            ..glass(Glass::Clear)
        },
        // 0.1.0's: pills on a clear bar, a light blue mark.
        "pills" => BarLook {
            line: false,
            plate: Plate::Pill,
            plate_border: 0,
            plate_opacity: 15,
            mark_colour: Some([96, 205, 255]),
            ..glass(Glass::Clear)
        },
        _ => return None,
    })
}

/// `parts`, with what a theme or a kit leaves as the user set it taken
/// from `keep`: the icons' size, the bar's depth and gaps, the names, the
/// magnifying, the floating, the hiding, the bounce and the minimising.
pub fn keeping(parts: &BarLook, keep: &BarLook) -> BarLook {
    BarLook {
        icon: keep.icon,
        height: keep.height,
        gap: keep.gap,
        labels: keep.labels,
        magnify: keep.magnify,
        corner: keep.corner,
        margin: keep.margin,
        hide: keep.hide,
        bounce: keep.bounce,
        minimise: keep.minimise,
        ..parts.clone()
    }
}

/// The theme `look` is, or [`CUSTOM`] when it is none of them.
pub fn theme_of(look: &BarLook) -> &'static str {
    THEMES
        .iter()
        .map(|(id, _)| *id)
        .find(|id| theme(id, look).as_ref() == Some(look))
        .unwrap_or(CUSTOM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_default_is_windows_and_every_theme_reads_back_as_itself() {
        assert_eq!(theme_of(&BarLook::default()), "windows");
        for (id, _) in THEMES {
            let look = theme(id, &BarLook::default()).unwrap();
            assert_eq!(theme_of(&look), id);
        }
        assert!(theme("dusk", &BarLook::default()).is_none());
        let changed = BarLook {
            back_dim: 10,
            ..BarLook::default()
        };
        assert_eq!(theme_of(&changed), CUSTOM);
    }

    #[test]
    fn a_theme_keeps_the_sizes_names_motion_floating_and_hiding() {
        let mine = BarLook {
            icon: 40,
            height: 64,
            gap: 10,
            labels: Labels::Always,
            magnify: true,
            corner: Some(12),
            margin: Some(4),
            hide: Hide::Smart,
            bounce: true,
            minimise: Minimise::Genie,
            plate: Plate::Pill,
            ..BarLook::default()
        };
        let pills = theme("midnight", &mine).unwrap();
        assert_eq!(
            (
                pills.icon,
                pills.height,
                pills.gap,
                pills.labels,
                pills.magnify
            ),
            (40, 64, 10, Labels::Always, true)
        );
        assert_eq!(
            (pills.corner, pills.margin, pills.hide),
            (Some(12), Some(4), Hide::Smart)
        );
        assert_eq!((pills.bounce, pills.minimise), (true, Minimise::Genie));
        assert_eq!(pills.plate, Plate::Windows);
        assert_eq!(theme_of(&pills), "midnight");
    }

    #[test]
    fn written_names_are_the_parts_own() {
        let json = serde_json::to_value(BarLook::default()).unwrap();
        assert_eq!(json["back"], serde_json::json!({ "glass": "frosted" }));
        assert_eq!(json["plate"], "windows");
        assert_eq!(json["hide"], "never");
        assert_eq!(json["minimise"], "windows");
        assert_eq!(json["bounce"], false);
        // A file from before a part existed takes its default.
        let old: BarLook = serde_json::from_str(r#"{ "icon": 32 }"#).unwrap();
        assert_eq!(
            old,
            BarLook {
                icon: 32,
                ..BarLook::default()
            }
        );
    }

    fn any_look() -> impl Strategy<Value = BarLook> {
        (
            (
                0usize..6,
                0usize..3,
                any::<[u8; 3]>(),
                proptest::option::of(any::<u8>()),
            ),
            (
                any::<u8>(),
                any::<bool>(),
                0usize..5,
                0usize..6,
                any::<u8>(),
                any::<u8>(),
            ),
            (
                any::<u8>(),
                0usize..5,
                any::<bool>(),
                any::<u8>(),
                any::<u8>(),
                any::<u8>(),
            ),
            (
                0usize..3,
                any::<bool>(),
                proptest::option::of(any::<u8>()),
                0usize..3,
                any::<bool>(),
                any::<bool>(),
            ),
        )
            .prop_map(|(a, b, c, d)| {
                const PLATES: [Plate; 5] = [
                    Plate::Windows,
                    Plate::None,
                    Plate::Square,
                    Plate::Pill,
                    Plate::Outline,
                ];
                const MARKS: [Mark; 5] =
                    [Mark::Line, Mark::Dot, Mark::Pill, Mark::Glow, Mark::Hidden];
                const LABELS: [Labels; 3] = [Labels::Never, Labels::Active, Labels::Always];
                const HIDES: [Hide; 3] = [Hide::Never, Hide::Always, Hide::Smart];
                BarLook {
                    back: match a.1 {
                        0 => Back::Glass(Glass::ALL[a.0]),
                        1 => Back::Colour,
                        _ => Back::Gradient,
                    },
                    back_colour: a.2,
                    back_strength: a.3,
                    back_dim: b.0,
                    line: b.1,
                    plate: PLATES[b.2],
                    plate_glass: Glass::ALL[b.3],
                    plate_radius: b.4,
                    plate_border: b.5,
                    plate_opacity: c.0,
                    mark: MARKS[c.1],
                    highlight: c.2,
                    icon: c.3,
                    height: c.4,
                    gap: c.5,
                    labels: LABELS[d.0],
                    magnify: d.1,
                    corner: d.2,
                    hide: HIDES[d.3],
                    bounce: d.4,
                    minimise: if d.5 {
                        Minimise::Genie
                    } else {
                        Minimise::Windows
                    },
                    ..BarLook::default()
                }
            })
    }

    proptest! {
        #[test]
        fn any_look_is_written_and_read_back_whole(look in any_look()) {
            let text = serde_json::to_string(&look).unwrap();
            let back: BarLook = serde_json::from_str(&text).unwrap();
            prop_assert_eq!(back, look);
        }

        #[test]
        fn clamping_keeps_every_number_in_its_range_and_twice_changes_nothing(look in any_look()) {
            let once = look.clamped();
            prop_assert!(range::ICON.contains(&once.icon));
            prop_assert!(range::HEIGHT.contains(&once.height));
            prop_assert!(range::GAP.contains(&once.gap));
            prop_assert!(range::PLATE_RADIUS.contains(&once.plate_radius));
            prop_assert!(range::BORDER.contains(&once.plate_border));
            prop_assert!(range::PERCENT.contains(&once.plate_opacity));
            prop_assert!(range::PERCENT.contains(&once.back_dim));
            prop_assert!(once.corner.is_none_or(|c| range::CORNER.contains(&c)));
            let twice = once.clamped();
            prop_assert_eq!(twice, once);
        }
    }
}
