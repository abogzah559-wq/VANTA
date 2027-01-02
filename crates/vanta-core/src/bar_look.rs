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
    /// Nothing: what is under the bar shows as it is.
    None,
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
    /// The icon under the pointer while the apps magnify, percent.
    pub const MAGNIFY: RangeInclusive<u8> = 100..=200;
    /// The neighbours on each side that grow with it.
    pub const REACH: RangeInclusive<u8> = 0..=3;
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

/// How much of an app's plate shows by itself (0.1.0's), and of its line.
pub const PLATE: u8 = 15;

/// Clear's strength by itself before a clear bar was clear: 2 DIP of blur
/// of the 6 it may have.
const CLEAR_WAS: u8 = 33;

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
    /// shows. `None`: the glass's own, which for Clear is none; a colour
    /// shows whole.
    pub back_strength: Option<u8>,
    /// How much the bar is darkened, 0–100.
    pub back_dim: u8,
    /// Glass's tint colour; `None`: the material's own.
    pub back_tint: Option<Rgb>,
    /// The hairline along the bar's inner side.
    pub line: bool,
    /// The light line round each of the bar's plates: at its ends where it
    /// stands at the screen's edge, all round where it floats.
    pub outline: bool,
    pub plate: Plate,
    /// What a plate is made of.
    pub plate_glass: Glass,
    pub plate_radius: u8,
    /// Its line, DIP (an outline's, or round a plate).
    pub plate_border: u8,
    /// How much of the plate shows, 0–100: nothing of a Clear one unless
    /// more is asked for.
    pub plate_opacity: u8,
    /// How much of its line (or the outline) shows, 0–100. `None`: written
    /// before the line had its own ([`BarLook::bring_up`]).
    #[serde(default)]
    pub plate_line: Option<u8>,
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
    /// The icon under the pointer while the apps magnify, percent of its
    /// size.
    pub magnify_by: u8,
    /// How many neighbours on each side grow with it.
    pub magnify_reach: u8,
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
            outline: false,
            plate: Plate::Windows,
            plate_glass: Glass::Clear,
            plate_radius: 8,
            plate_border: 1,
            plate_opacity: 0,
            plate_line: Some(PLATE),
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
            magnify_by: 160,
            magnify_reach: 2,
            corner: None,
            margin: None,
            hide: Hide::Never,
            bounce: false,
            minimise: Minimise::Windows,
        }
    }
}

impl BarLook {
    /// A look written before Clear painted nothing: a Clear bar as strong as
    /// it was by itself, or less, starts at none; so does a Clear plate as
    /// strong as it was by itself, its line staying as it was.
    pub fn bring_up(&mut self) {
        if self.plate_line.is_some() {
            return;
        }
        self.plate_line = Some(self.plate_opacity);
        if self.back == Back::Glass(Glass::Clear) {
            self.back_strength = self.back_strength.filter(|s| *s > CLEAR_WAS);
        }
        if self.plate_glass == Glass::Clear && self.plate_opacity == PLATE {
            self.plate_opacity = 0;
        }
    }

    /// The bar laid on `back`: Clear starts at none, and what it was given
    /// does not go to another glass.
    pub fn lay_on(&mut self, back: Back) {
        let clear = Back::Glass(Glass::Clear);
        if back != self.back && (back == clear || self.back == clear) {
            self.back_strength = None;
        }
        self.back = back;
    }

    /// The apps' plates made of `glass`: a Clear one starts at none, and
    /// another shows when Clear's was none.
    pub fn make_plates_of(&mut self, glass: Glass) {
        match (self.plate_glass, glass) {
            (Glass::Clear, Glass::Clear) => {}
            (_, Glass::Clear) => self.plate_opacity = 0,
            (Glass::Clear, _) if self.plate_opacity == 0 => self.plate_opacity = PLATE,
            _ => {}
        }
        self.plate_glass = glass;
    }

    /// The same parts with every number in its range.
    pub fn clamped(&self) -> BarLook {
        let fit = |v: u8, r: &std::ops::RangeInclusive<u8>| v.clamp(*r.start(), *r.end());
        let mut look = self.clone();
        look.bring_up();
        look.fitted(fit)
    }

    fn fitted(&self, fit: impl Fn(u8, &std::ops::RangeInclusive<u8>) -> u8) -> BarLook {
        BarLook {
            back_strength: self.back_strength.map(|s| fit(s, &range::PERCENT)),
            back_dim: fit(self.back_dim, &range::PERCENT),
            plate_radius: fit(self.plate_radius, &range::PLATE_RADIUS),
            plate_border: fit(self.plate_border, &range::BORDER),
            plate_opacity: fit(self.plate_opacity, &range::PERCENT),
            plate_line: self.plate_line.map(|l| fit(l, &range::PERCENT)),
            icon: fit(self.icon, &range::ICON),
            height: fit(self.height, &range::HEIGHT),
            gap: fit(self.gap, &range::GAP),
            magnify_by: fit(self.magnify_by, &range::MAGNIFY),
            magnify_reach: fit(self.magnify_reach, &range::REACH),
            corner: self.corner.map(|c| fit(c, &range::CORNER)),
            margin: self.margin.map(|m| fit(m, &range::MARGIN)),
            ..self.clone()
        }
    }
}

/// `parts`, with what a kit leaves as the user set it taken
/// from `keep`: the icons' size, the bar's depth and gaps, the names, the
/// magnifying, the floating, the hiding, the bounce and the minimising.
pub fn keeping(parts: &BarLook, keep: &BarLook) -> BarLook {
    BarLook {
        icon: keep.icon,
        height: keep.height,
        gap: keep.gap,
        labels: keep.labels,
        magnify: keep.magnify,
        magnify_by: keep.magnify_by,
        magnify_reach: keep.magnify_reach,
        corner: keep.corner,
        margin: keep.margin,
        hide: keep.hide,
        bounce: keep.bounce,
        minimise: keep.minimise,
        ..parts.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_kit_s_parts_keep_the_sizes_names_motion_floating_and_hiding() {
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
        let parts = BarLook {
            back_dim: 10,
            ..BarLook::default()
        };
        let pills = keeping(&parts, &mine);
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
        assert_eq!((pills.plate, pills.back_dim), (Plate::Windows, 10));
    }

    #[test]
    fn written_names_are_the_parts_own() {
        let json = serde_json::to_value(BarLook::default()).unwrap();
        assert_eq!(json["back"], serde_json::json!({ "glass": "frosted" }));
        assert_eq!(json["plate"], "windows");
        assert_eq!(json["hide"], "never");
        assert_eq!(json["minimise"], "windows");
        assert_eq!(json["bounce"], false);
        assert_eq!(json["outline"], false);
        // A file from before a part existed takes its default.
        let old: BarLook = serde_json::from_str(r#"{ "icon": 32, "plate_opacity": 15 }"#).unwrap();
        assert_eq!(
            old.clamped(),
            BarLook {
                icon: 32,
                ..BarLook::default()
            }
        );
    }

    /// What was Clear by default before it painted nothing is none now; what
    /// was asked for stays, and is not taken for the old one again.
    #[test]
    fn a_clear_look_of_before_starts_at_none() {
        let old = |strength: &str, glass: &str, opacity: u8| -> BarLook {
            serde_json::from_str(&format!(
                r#"{{"back":{{"glass":"clear"}},"back_strength":{strength},"plate":"square",
                "plate_glass":"{glass}","plate_opacity":{opacity}}}"#
            ))
            .unwrap()
        };
        for strength in ["null", "0", "20", "33"] {
            let look = old(strength, "clear", 15).clamped();
            assert_eq!(look.back_strength, None, "{strength}");
            assert_eq!((look.plate_opacity, look.plate_line), (0, Some(15)));
        }
        let asked = old("60", "clear", 40).clamped();
        assert_eq!(asked.back_strength, Some(60));
        assert_eq!((asked.plate_opacity, asked.plate_line), (40, Some(40)));
        let frosted = old("null", "frosted", 15).clamped();
        assert_eq!((frosted.plate_opacity, frosted.plate_line), (15, Some(15)));
        // A strength given since is the user's.
        let mut now = old("20", "clear", 15).clamped();
        now.back_strength = Some(20);
        now.plate_opacity = 15;
        assert_eq!(now.clamped(), now);
    }

    #[test]
    fn clear_starts_at_none_each_time_it_is_chosen() {
        let mut look = BarLook {
            back_strength: Some(70),
            ..BarLook::default()
        };
        look.lay_on(Back::Glass(Glass::Satin));
        assert_eq!(look.back_strength, Some(70), "from one glass to another");
        look.lay_on(Back::Glass(Glass::Clear));
        assert_eq!(look.back_strength, None);
        look.back_strength = Some(10);
        look.lay_on(Back::Glass(Glass::Clear));
        assert_eq!(look.back_strength, Some(10), "chosen again");
        look.lay_on(Back::Glass(Glass::Frosted));
        assert_eq!(look.back_strength, None);
        // The apps' plates: nothing of Clear, something of the others.
        assert_eq!(
            (look.plate_glass, look.plate_opacity, look.plate_line),
            (Glass::Clear, 0, Some(PLATE))
        );
        look.make_plates_of(Glass::Solid);
        assert_eq!(look.plate_opacity, PLATE);
        look.plate_opacity = 60;
        look.make_plates_of(Glass::Satin);
        assert_eq!(look.plate_opacity, 60);
        look.make_plates_of(Glass::Clear);
        assert_eq!((look.plate_opacity, look.plate_line), (0, Some(PLATE)));
    }

    fn any_look() -> impl Strategy<Value = BarLook> {
        (
            (
                0usize..6,
                0usize..4,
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
                        2 => Back::Gradient,
                        _ => Back::None,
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
                    plate_line: d.2,
                    mark: MARKS[c.1],
                    highlight: c.2,
                    icon: c.3,
                    height: c.4,
                    gap: c.5,
                    labels: LABELS[d.0],
                    magnify: d.1,
                    magnify_by: b.4,
                    magnify_reach: b.5,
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
            prop_assert!(range::MAGNIFY.contains(&once.magnify_by));
            prop_assert!(range::REACH.contains(&once.magnify_reach));
            prop_assert!(once.corner.is_none_or(|c| range::CORNER.contains(&c)));
            let twice = once.clamped();
            prop_assert_eq!(twice, once);
        }
    }
}
