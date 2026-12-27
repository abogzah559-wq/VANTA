//! The look every app's icon takes (`07` P1.6): its own, or one of six
//! drawn by VANTA, as a phone's home screen offers them. Auto is Dark
//! while Windows' apps are dark and Light while they are light.
//!
//! What a look draws is `vanta`'s (`icon_art::looks`); this is what is
//! saved and how a look is named in the names of the files made with it.

use serde::{Deserialize, Serialize};

/// The look of every app's icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// The app's own icon.
    #[default]
    Original,
    /// Dark while Windows' apps are dark, Light while they are light.
    Auto,
    /// The symbol in the app's colour on a dark plate.
    Dark,
    /// The symbol in the app's colour on a light plate.
    Light,
    /// A plain symbol on clear glass.
    Clear,
    /// A plain symbol on smoked glass.
    Smoked,
    /// One colour for every icon ([`Tint`]).
    Tinted,
}

impl Look {
    /// Its name, English (the key of its words).
    pub fn name(self) -> &'static str {
        match self {
            Look::Original => "Original",
            Look::Auto => "Auto",
            Look::Dark => "Dark",
            Look::Light => "Light",
            Look::Clear => "Clear glass",
            Look::Smoked => "Smoked glass",
            Look::Tinted => "Tinted",
        }
    }

    /// The look drawn when Windows' apps are dark (`dark`) or not: Auto's
    /// Dark or Light, any other itself.
    #[must_use]
    pub fn resolved(self, dark: bool) -> Look {
        match self {
            Look::Auto if dark => Look::Dark,
            Look::Auto => Look::Light,
            other => other,
        }
    }

    /// Whether it is drawn otherwise while Windows is light: Auto, and
    /// glass, on which a symbol light enough for a dark taskbar is not seen
    /// on a light one.
    #[must_use]
    pub fn follows_windows(self) -> bool {
        matches!(self, Look::Auto | Look::Clear | Look::Smoked)
    }
}

/// Tinted's colour: the hue in degrees, how strong it is and how light the
/// symbol is, each 0–1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tint {
    pub hue: f32,
    pub strength: f32,
    pub brightness: f32,
}

impl Default for Tint {
    /// 0.1.0's: a blue (its hue 0.58 of the circle), strength 0.8, the
    /// symbol at lightness 0.62.
    fn default() -> Self {
        Self {
            hue: 209.0,
            strength: 0.8,
            brightness: 0.62,
        }
    }
}

impl Tint {
    /// This tint with every value inside its range.
    #[must_use]
    pub fn clamped(self) -> Self {
        let d = Self::default();
        let unit = |v: f32, or: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { or };
        Self {
            hue: if self.hue.is_finite() {
                self.hue.rem_euclid(360.0)
            } else {
                d.hue
            },
            strength: unit(self.strength, d.strength),
            brightness: unit(self.brightness, d.brightness),
        }
    }

    /// The colour at lightness `l` (0–1) in this tint's hue and strength,
    /// sRGB.
    #[must_use]
    pub fn at(self, l: f32) -> [u8; 3] {
        let t = self.clamped();
        hsl(t.hue / 360.0, t.strength, l.clamp(0.0, 1.0))
    }
}

/// The look as saved in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppLook {
    pub look: Look,
    pub tint: Tint,
}

impl AppLook {
    #[must_use]
    pub fn clamped(self) -> Self {
        Self {
            look: self.look,
            tint: self.tint.clamped(),
        }
    }

    /// The look drawn now (see [`Look::resolved`]), named for the files
    /// made with it: the same name for the same drawing. `None` for the
    /// apps' own icons.
    #[must_use]
    pub fn key(self, dark: bool) -> Option<String> {
        let me = self.clamped();
        Some(match me.look.resolved(dark) {
            Look::Original => return None,
            Look::Tinted => format!(
                "tinted-{}-{}-{}",
                me.tint.hue.round() as u32 % 360,
                (me.tint.strength * 100.0).round() as u32,
                (me.tint.brightness * 100.0).round() as u32
            ),
            l if l.follows_windows() && !dark => format!("{l:?}-light").to_lowercase(),
            l => format!("{l:?}").to_lowercase(),
        })
    }
}

/// A colour from its hue (0–1 of the circle), saturation and lightness,
/// sRGB (CSS's HSL).
#[must_use]
pub fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h * 12.0).rem_euclid(12.0);
        let v = l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [f(0.0), f(8.0), f(4.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_looks_files_are_named_by_what_it_draws() {
        let mut look = AppLook::default();
        assert_eq!(look.key(true), None, "the apps' own icons: no file");
        look.look = Look::Auto;
        assert_eq!(look.key(true).as_deref(), Some("dark"));
        assert_eq!(look.key(false).as_deref(), Some("light"));
        look.look = Look::Smoked;
        assert_eq!(look.key(true).as_deref(), Some("smoked"));
        assert_eq!(look.key(false).as_deref(), Some("smoked-light"));
        look.look = Look::Tinted;
        assert_eq!(look.key(true).as_deref(), Some("tinted-209-80-62"));
        look.tint.hue = 360.4;
        assert_eq!(look.key(true).as_deref(), Some("tinted-0-80-62"));
    }

    #[test]
    fn a_tint_out_of_range_is_brought_in() {
        let t = Tint {
            hue: -30.0,
            strength: 2.0,
            brightness: f32::NAN,
        }
        .clamped();
        assert_eq!(t.hue, 330.0);
        assert_eq!(t.strength, 1.0);
        assert_eq!(t.brightness, Tint::default().brightness);
    }

    #[test]
    fn hsl_gives_css_colours() {
        assert_eq!(hsl(0.0, 1.0, 0.5), [255, 0, 0]);
        assert_eq!(hsl(120.0 / 360.0, 1.0, 0.5), [0, 255, 0]);
        assert_eq!(hsl(240.0 / 360.0, 1.0, 0.25), [0, 0, 128]);
        assert_eq!(hsl(0.3, 0.0, 0.5), [128, 128, 128]);
        assert_eq!(hsl(0.0, 1.0, 1.0), [255, 255, 255]);
    }

    #[test]
    fn a_settings_file_without_a_look_reads_as_the_apps_own() {
        let s: AppLook = serde_json::from_str("{}").unwrap();
        assert_eq!(s, AppLook::default());
        let s: AppLook = serde_json::from_str(r#"{"look":"smoked"}"#).unwrap();
        assert_eq!(s.look, Look::Smoked);
        assert_eq!(s.tint, Tint::default());
    }

    #[test]
    fn auto_is_dark_or_light_as_windows_is() {
        assert_eq!(Look::Auto.resolved(true), Look::Dark);
        assert_eq!(Look::Auto.resolved(false), Look::Light);
        for l in [
            Look::Original,
            Look::Dark,
            Look::Light,
            Look::Clear,
            Look::Smoked,
            Look::Tinted,
        ] {
            assert_eq!(l.resolved(true), l);
            assert_eq!(l.resolved(false), l);
        }
        // Glass keeps its name, but not its symbol's lightness.
        for l in [Look::Auto, Look::Clear, Look::Smoked] {
            assert!(l.follows_windows());
        }
        for l in [Look::Original, Look::Dark, Look::Light, Look::Tinted] {
            assert!(!l.follows_windows());
        }
    }
}
