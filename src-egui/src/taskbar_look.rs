//! The taskbar's look as independent parts: what the bar is laid on, what
//! lies behind each app's button, the mark under a running app, and the
//! bar's corners and margins. A ready-made theme is only a starting point:
//! a set of values for these parts, each of which can then be changed by
//! itself.
//!
//! Everything here is plain data and text: the parts become rules for the
//! engine in Explorer (`shell_mods`), which applies them.

use serde::{Deserialize, Serialize};

/// What the bar is laid on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Back {
    /// As Windows draws it.
    #[default]
    Windows,
    /// Nothing: the desktop shows through.
    Clear,
    /// Frosted glass over the desktop.
    Glass,
    /// One colour.
    Colour,
    /// Two colours, one into the other along the bar.
    Gradient,
}

/// What lies behind each app's button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    /// As Windows draws it (a plate under the pointer and the open app).
    #[default]
    Windows,
    /// Nothing at all.
    None,
    /// A soft plate with the corners chosen.
    Square,
    /// A plate rounded all the way.
    Pill,
    /// A line round the button, nothing inside.
    Outline,
}

/// The mark under a running app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    #[default]
    Windows,
    Hidden,
}

/// A colour: red, green, blue.
pub type Rgb = [u8; 3];

const WHITE: Rgb = [255, 255, 255];
const BLACK: Rgb = [0, 0, 0];

/// The taskbar's parts. The default is Windows' own taskbar, untouched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarLook {
    pub back: Back,
    /// The colour of a coloured bar, the tint of a glass one, the first
    /// colour of a gradient.
    pub back_colour: Rgb,
    /// A gradient's other colour.
    pub back_colour2: Rgb,
    /// How much of the colour shows, 0–100 (glass: how strong the tint).
    pub back_strength: u8,
    /// How much the bar is darkened, 0–100 (for words to stay readable over
    /// a bright desktop).
    pub back_dim: u8,
    /// The thin line along the bar's edge.
    pub line: bool,
    /// How round the bar's own corners are, 0–20, and how far it stands
    /// from the screen's edges, 0–12 (a bar that floats).
    pub bar_corner: u8,
    pub bar_inset: u8,

    pub button: Button,
    /// The plate's (or the outline's) corners, 0–16.
    pub button_corner: u8,
    /// The line round the button, 0–3.
    pub button_border: u8,
    /// How much of the plate (or the line) shows, 0–100.
    pub button_opacity: u8,
    /// Its colour; none is white.
    pub button_colour: Option<Rgb>,

    pub mark: Mark,
    /// The mark's colour; none is Windows' own (the accent colour).
    pub mark_colour: Option<Rgb>,
}

impl Default for TaskbarLook {
    fn default() -> Self {
        TaskbarLook {
            back: Back::Windows,
            back_colour: [16, 16, 20],
            back_colour2: [44, 38, 84],
            back_strength: 60,
            back_dim: 0,
            line: true,
            bar_corner: 0,
            bar_inset: 0,
            button: Button::Windows,
            button_corner: 8,
            button_border: 1,
            button_opacity: 15,
            button_colour: None,
            mark: Mark::Windows,
            mark_colour: None,
        }
    }
}

/// The ready-made themes: id and name. "" is Windows' own; "custom" is what
/// a theme becomes once one of its parts is changed.
pub const THEMES: &[(&str, &str)] = &[
    ("", "Windows"),
    ("clear", "Clear"),
    ("glass", "Glass"),
    ("pills", "Pills"),
    ("outline", "Outline"),
    ("midnight", "Midnight"),
    ("frosted", "Frosted"),
    ("dusk", "Dusk"),
];

/// The id a theme takes once its parts were changed by hand.
pub const CUSTOM: &str = "custom";

/// The parts a ready-made theme starts from; `None` for an id that is not
/// one of them (and for "custom", which has no parts of its own).
pub fn theme(id: &str) -> Option<TaskbarLook> {
    let base = TaskbarLook::default();
    Some(match id {
        "" => base,
        "clear" => TaskbarLook {
            back: Back::Clear,
            line: false,
            ..base
        },
        // Neutral glass, the bar and nothing else.
        "glass" => TaskbarLook {
            back: Back::Glass,
            back_colour: [28, 28, 32],
            back_strength: 35,
            line: true,
            ..base
        },
        "pills" => TaskbarLook {
            back: Back::Clear,
            line: false,
            button: Button::Pill,
            button_opacity: 15,
            button_border: 0,
            mark_colour: Some([96, 205, 255]),
            ..base
        },
        // Glass squares with a line round them, on a clear bar.
        "outline" => TaskbarLook {
            back: Back::Clear,
            line: false,
            button: Button::Outline,
            button_corner: 8,
            button_border: 1,
            button_opacity: 30,
            ..base
        },
        "midnight" => TaskbarLook {
            back: Back::Colour,
            back_colour: BLACK,
            back_strength: 100,
            line: false,
            mark_colour: Some(WHITE),
            ..base
        },
        "frosted" => TaskbarLook {
            back: Back::Glass,
            back_colour: WHITE,
            back_strength: 25,
            line: true,
            button: Button::Square,
            button_corner: 8,
            button_border: 0,
            button_opacity: 12,
            ..base
        },
        "dusk" => TaskbarLook {
            back: Back::Gradient,
            back_colour: [24, 20, 44],
            back_colour2: [70, 36, 86],
            back_strength: 85,
            line: false,
            button: Button::Square,
            button_corner: 10,
            button_border: 0,
            button_opacity: 10,
            mark_colour: Some([255, 178, 220]),
            ..base
        },
        _ => return None,
    })
}

/// The theme these parts are, or "custom" when they are nobody's.
pub fn theme_of(look: &TaskbarLook) -> &'static str {
    THEMES
        .iter()
        .map(|(id, _)| *id)
        .find(|id| theme(id).as_ref() == Some(look))
        .unwrap_or(CUSTOM)
}

/// `#AARRGGBB`, as the engine's rules write a colour.
fn argb(alpha: u8, c: Rgb) -> String {
    format!("#{alpha:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// A share of 255 from a 0–100 value.
fn part(pct: u8) -> u8 {
    ((u32::from(pct.min(100)) * 255 + 50) / 100) as u8
}

/// A colour shown at `strength` with black over it at `dim`, as the one
/// colour that looks the same: its alpha and its red, green, blue.
pub fn wash(colour: Rgb, strength: u8, dim: u8) -> (u8, Rgb) {
    let (s, d) = (
        f32::from(strength.min(100)) / 100.0,
        f32::from(dim.min(100)) / 100.0,
    );
    // Black at `d` over the colour at `s`.
    let alpha = d + s * (1.0 - d);
    if alpha <= 0.0 {
        return (0, colour);
    }
    let k = s * (1.0 - d) / alpha;
    let mix = |c: u8| (f32::from(c) * k).round().clamp(0.0, 255.0) as u8;
    (
        (alpha * 255.0).round() as u8,
        [mix(colour[0]), mix(colour[1]), mix(colour[2])],
    )
}

impl TaskbarLook {
    /// Whether anything of the taskbar is changed at all.
    pub fn any(&self) -> bool {
        self.back != Back::Windows
            || self.button != Button::Windows
            || self.mark != Mark::Windows
            || self.mark_colour.is_some()
            || self.bar_corner > 0
            || self.bar_inset > 0
    }

    /// What Windows shows behind the taskbar's own drawing: the desktop
    /// ("clear"), frosted glass ("acrylic"), or its own ("normal").
    pub fn effect(&self) -> &'static str {
        match self.back {
            Back::Windows => "normal",
            Back::Glass => "acrylic",
            // A colour is laid over the desktop, so one not at full
            // strength lets it through.
            Back::Clear | Back::Colour | Back::Gradient => "clear",
        }
    }

    /// What fills the bar, as a rule's value.
    fn fill(&self) -> Option<String> {
        Some(match self.back {
            Back::Windows => return None,
            Back::Clear => {
                let (a, c) = wash(BLACK, 0, self.back_dim);
                if a == 0 {
                    "Transparent".to_owned()
                } else {
                    argb(a, c)
                }
            }
            Back::Glass | Back::Colour => {
                let (a, c) = wash(self.back_colour, self.back_strength, self.back_dim);
                argb(a, c)
            }
            Back::Gradient => {
                let (a1, c1) = wash(self.back_colour, self.back_strength, self.back_dim);
                let (a2, c2) = wash(self.back_colour2, self.back_strength, self.back_dim);
                format!("gradient({},{})", argb(a1, c1), argb(a2, c2))
            }
        })
    }

    /// The rules of these parts, one per line; none for Windows' own.
    pub fn rules(&self) -> String {
        const FILL: &str = "Taskbar.TaskbarBackground > Rectangle#BackgroundFill";
        const STROKE: &str = "Taskbar.TaskbarBackground > Rectangle#BackgroundStroke";
        const PLATE: &str = "TaskListButton > Border#BackgroundElement";
        const START: &str = "ExperienceToggleButton > Border#BackgroundElement";
        const MARK: &str = "TaskListButton > Rectangle#RunningIndicator";
        let mut out = String::new();
        let mut add = |sel: &str, prop: &str, value: &str| {
            out.push_str(&format!("{sel} | {prop}={value}\n"));
        };

        if let Some(fill) = self.fill() {
            add(FILL, "Fill", &fill);
            if !self.line {
                add(STROKE, "Visibility", "Collapsed");
            }
        }
        if self.bar_corner > 0 {
            let r = self.bar_corner.min(20).to_string();
            add(FILL, "RadiusX", &r);
            add(FILL, "RadiusY", &r);
        }
        if self.bar_inset > 0 {
            let m = self.bar_inset.min(12);
            add(FILL, "Margin", &format!("{m},{},{m},{}", m / 2, m / 2));
            // The line would stay at the screen's edge.
            if self.fill().is_none() || self.line {
                add(STROKE, "Opacity", "0");
            }
        }

        let ink = self.button_colour.unwrap_or(WHITE);
        let shown = part(self.button_opacity);
        let corner = match self.button {
            Button::Pill => 20,
            _ => self.button_corner.min(16),
        };
        match self.button {
            Button::Windows => {}
            Button::None => add(PLATE, "Background", "Transparent"),
            Button::Square | Button::Pill => {
                add(PLATE, "Background", &argb(shown, ink));
                add(PLATE, "CornerRadius", &corner.to_string());
                add(PLATE, "Margin", "2,4,2,4");
                if self.button_border > 0 {
                    add(
                        PLATE,
                        "BorderThickness",
                        &self.button_border.min(3).to_string(),
                    );
                    add(PLATE, "BorderBrush", &argb(shown.saturating_add(40), ink));
                }
                add(START, "CornerRadius", &corner.to_string());
            }
            Button::Outline => {
                // Glass inside the line: a tenth of the line's own weight.
                add(PLATE, "Background", &argb(shown / 4, ink));
                add(PLATE, "CornerRadius", &corner.to_string());
                add(PLATE, "Margin", "2,4,2,4");
                add(
                    PLATE,
                    "BorderThickness",
                    &self.button_border.clamp(1, 3).to_string(),
                );
                add(PLATE, "BorderBrush", &argb(shown, ink));
                add(START, "CornerRadius", &corner.to_string());
            }
        }

        match self.mark {
            Mark::Hidden => add(MARK, "Opacity", "0"),
            Mark::Windows => {
                if let Some(c) = self.mark_colour {
                    add(MARK, "Fill", &argb(255, c));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn windows_own_taskbar_has_no_rules() {
        let look = TaskbarLook::default();
        assert!(!look.any());
        assert_eq!(look.rules(), "");
        assert_eq!(look.effect(), "normal");
        assert_eq!(theme("").unwrap(), look);
        assert_eq!(theme_of(&look), "");
    }

    #[test]
    fn every_theme_is_its_own_and_changes_something() {
        for (id, _) in THEMES {
            let look = theme(id).unwrap_or_else(|| panic!("{id} has parts"));
            assert_eq!(theme_of(&look), *id, "{id} is told from the others");
            assert_eq!(look.any(), !id.is_empty(), "{id}");
            assert_eq!(look.rules().is_empty(), id.is_empty(), "{id}");
        }
        assert_eq!(theme(CUSTOM), None);
        assert_eq!(theme("no such theme"), None);
    }

    #[test]
    fn a_theme_changed_by_hand_is_custom() {
        let mut look = theme("pills").unwrap();
        look.button_opacity = 40;
        assert_eq!(theme_of(&look), CUSTOM);
    }

    #[test]
    fn the_users_example_is_glass_squares_with_a_line_on_a_clear_bar() {
        let look = theme("outline").unwrap();
        assert_eq!(look.effect(), "clear");
        let rules = look.rules();
        assert!(rules.contains("Rectangle#BackgroundFill | Fill=Transparent\n"));
        assert!(rules.contains("Rectangle#BackgroundStroke | Visibility=Collapsed\n"));
        assert!(rules.contains("Border#BackgroundElement | BorderThickness=1\n"));
        assert!(rules.contains("Border#BackgroundElement | BorderBrush=#4DFFFFFF\n"));
        assert!(rules.contains("Border#BackgroundElement | CornerRadius=8\n"));
        // A little glass inside the line.
        assert!(rules.contains("Border#BackgroundElement | Background=#13FFFFFF\n"));
    }

    #[test]
    fn each_part_writes_only_its_own_rules() {
        let base = TaskbarLook::default();
        // The bar alone.
        let bar = TaskbarLook {
            back: Back::Colour,
            back_colour: [10, 20, 30],
            back_strength: 100,
            ..base.clone()
        };
        assert_eq!(
            bar.rules(),
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#FF0A141E\n"
        );
        // The buttons alone.
        let none = TaskbarLook {
            button: Button::None,
            ..base.clone()
        };
        assert_eq!(
            none.rules(),
            "TaskListButton > Border#BackgroundElement | Background=Transparent\n"
        );
        // The mark alone.
        let hidden = TaskbarLook {
            mark: Mark::Hidden,
            ..base.clone()
        };
        assert_eq!(
            hidden.rules(),
            "TaskListButton > Rectangle#RunningIndicator | Opacity=0\n"
        );
        let pink = TaskbarLook {
            mark_colour: Some([255, 0, 128]),
            ..base
        };
        assert_eq!(
            pink.rules(),
            "TaskListButton > Rectangle#RunningIndicator | Fill=#FFFF0080\n"
        );
    }

    #[test]
    fn a_gradient_is_two_colours_and_glass_frosts_the_window() {
        let look = theme("dusk").unwrap();
        assert!(
            look.rules()
                .contains("| Fill=gradient(#D918142C,#D9462456)\n"),
            "{}",
            look.rules()
        );
        assert_eq!(theme("glass").unwrap().effect(), "acrylic");
        assert_eq!(theme("midnight").unwrap().effect(), "clear");
    }

    #[test]
    fn a_wash_is_the_colour_under_black() {
        // Nothing of either: nothing.
        assert_eq!(wash([9, 9, 9], 0, 0).0, 0);
        // The colour alone, and black alone.
        assert_eq!(wash([200, 100, 50], 100, 0), (255, [200, 100, 50]));
        assert_eq!(wash([200, 100, 50], 0, 100), (255, [0, 0, 0]));
        assert_eq!(wash([200, 100, 50], 50, 0), (128, [200, 100, 50]));
        // Both: more covered than either, and darker than the colour.
        let (a, c) = wash([200, 100, 50], 50, 50);
        assert_eq!(a, 191);
        assert!(c[0] < 200 && c[0] > 0);
        // Out of range is the range's end.
        assert_eq!(wash([1, 2, 3], 250, 0), wash([1, 2, 3], 100, 0));
    }

    fn any_look() -> impl Strategy<Value = TaskbarLook> {
        (
            (
                0u8..5,
                any::<[u8; 3]>(),
                any::<[u8; 3]>(),
                any::<u8>(),
                any::<u8>(),
                any::<bool>(),
            ),
            (any::<u8>(), any::<u8>()),
            (
                0u8..5,
                any::<u8>(),
                any::<u8>(),
                any::<u8>(),
                proptest::option::of(any::<[u8; 3]>()),
            ),
            (any::<bool>(), proptest::option::of(any::<[u8; 3]>())),
        )
            .prop_map(|(b, bar, btn, m)| TaskbarLook {
                back: [
                    Back::Windows,
                    Back::Clear,
                    Back::Glass,
                    Back::Colour,
                    Back::Gradient,
                ][b.0 as usize],
                back_colour: b.1,
                back_colour2: b.2,
                back_strength: b.3,
                back_dim: b.4,
                line: b.5,
                bar_corner: bar.0,
                bar_inset: bar.1,
                button: [
                    Button::Windows,
                    Button::None,
                    Button::Square,
                    Button::Pill,
                    Button::Outline,
                ][btn.0 as usize],
                button_corner: btn.1,
                button_border: btn.2,
                button_opacity: btn.3,
                button_colour: btn.4,
                mark: if m.0 { Mark::Hidden } else { Mark::Windows },
                mark_colour: m.1,
            })
    }

    proptest! {
        /// Whatever the parts hold (a file edited by hand, values out of
        /// range), the rules are well formed, no property of an element is
        /// set twice, and numbers stay within what the taskbar can take.
        #[test]
        fn any_parts_give_sound_rules(look in any_look()) {
            let rules = look.rules();
            let mut seen = std::collections::HashSet::new();
            for line in rules.lines() {
                let (target, set) = line.split_once(" | ").expect("a target and a property");
                let (prop, value) = set.split_once('=').expect("a property and a value");
                prop_assert!(!target.is_empty() && !prop.is_empty() && !value.is_empty());
                prop_assert!(seen.insert((target.to_owned(), prop.to_owned())), "{} set twice", line);
                if matches!(prop, "CornerRadius" | "RadiusX" | "RadiusY" | "BorderThickness") {
                    let n: u32 = value.parse().expect("a number");
                    prop_assert!(n <= 20);
                }
            }
            prop_assert_eq!(rules.is_empty(), !look.any());
            prop_assert!(matches!(look.effect(), "normal" | "clear" | "acrylic"));
        }

        /// The parts are saved and read back the same.
        #[test]
        fn parts_survive_being_saved(look in any_look()) {
            let text = serde_json::to_string(&look).unwrap();
            prop_assert_eq!(serde_json::from_str::<TaskbarLook>(&text).unwrap(), look);
        }
    }
}
