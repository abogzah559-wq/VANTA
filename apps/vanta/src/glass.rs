//! The glass the Start menu, quick settings, File Explorer's bars and the
//! Settings app can be laid on: neutral (grey, not Windows' blue and not
//! the accent colour), and adjustable: how strongly it is tinted, how much
//! it is darkened, its tint, and a thin bright line round it.
//!
//! It is drawn by Windows' own compositor (an acrylic brush the engine puts
//! in place of Windows' own), never by capturing the screen, so it costs
//! VANTA nothing while it shows.

use serde::{Deserialize, Serialize};

/// A colour: red, green, blue.
pub type Rgb = [u8; 3];

/// The glass, as chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glass {
    /// How much of the tint shows over what is behind, 0–100.
    pub strength: u8,
    /// How much what is behind is darkened, 0–100 (for words to stay
    /// readable over a bright desktop).
    pub dim: u8,
    pub tint: Rgb,
    /// A thin bright line round it, as a pane of glass has.
    pub edge: bool,
}

impl Default for Glass {
    fn default() -> Self {
        Glass {
            strength: 30,
            dim: 35,
            tint: [30, 30, 34],
            edge: true,
        }
    }
}

/// The tints offered: neutral ones first.
pub const TINTS: &[(Rgb, &str)] = &[
    ([30, 30, 34], "Graphite"),
    ([12, 12, 14], "Black"),
    ([120, 120, 128], "Silver"),
    ([236, 236, 240], "White"),
    ([24, 34, 58], "Night blue"),
    ([52, 32, 62], "Plum"),
    ([22, 48, 44], "Forest"),
];

impl Glass {
    fn clamped(self) -> Glass {
        Glass {
            strength: self.strength.min(100),
            dim: self.dim.min(100),
            ..self
        }
    }

    /// How much of the tint shows, 0–1.
    pub fn tint_share(self) -> f32 {
        f32::from(self.clamped().strength) / 100.0
    }

    /// How much of what is behind is held back as light, 0–1: a fifth even
    /// undimmed (glass is never perfectly clear), everything at full dim.
    pub fn light_share(self) -> f32 {
        0.2 + 0.8 * f32::from(self.clamped().dim) / 100.0
    }

    /// The glass as a rule's value: the compositor's acrylic over what is
    /// behind the window, and the plain colour shown instead where Windows
    /// turns glass off (battery saver, "Transparency effects" off).
    pub fn brush(self) -> String {
        let [r, g, b] = self.tint;
        format!(
            "acrylic(#{r:02X}{g:02X}{b:02X},{:.2},{:.2},#F2{r:02X}{g:02X}{b:02X})",
            self.tint_share(),
            self.light_share(),
        )
    }

    /// A plain see-through wash of the tint, for a surface that already
    /// lies on a material of the window's own (File Explorer's bars): what
    /// the tint and the dimming add to it.
    pub fn wash(self) -> String {
        let (alpha, [r, g, b]) =
            crate::taskbar_look::wash(self.tint, self.strength.min(100) / 2, self.dim.min(100) / 2);
        format!("#{alpha:02X}{r:02X}{g:02X}{b:02X}")
    }

    /// Whether its tint is light (white, not silver): dark words read on it.
    pub fn light(self) -> bool {
        let [r, g, b] = self.tint;
        299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) > 160_000
    }

    /// The bright line's colour, as a rule's value.
    pub fn edge_brush(self) -> &'static str {
        "#3DFFFFFF"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn the_default_glass_is_neutral() {
        let g = Glass::default();
        let [r, gr, b] = g.tint;
        // Grey: no channel far from the others.
        assert!(r.abs_diff(gr) <= 6 && gr.abs_diff(b) <= 6, "{:?}", g.tint);
        assert_eq!(g.brush(), "acrylic(#1E1E22,0.30,0.48,#F21E1E22)");
        assert_eq!(g.edge_brush().len(), 9);
    }

    #[test]
    fn dimming_holds_back_more_of_what_is_behind() {
        let at = |dim| {
            Glass {
                dim,
                ..Glass::default()
            }
            .light_share()
        };
        assert!(at(0) < at(50) && at(50) < at(100));
        assert!((at(100) - 1.0).abs() < 1e-6);
        assert!(at(0) > 0.0);
    }

    proptest! {
        /// Whatever a file holds, the rule's value is well formed: two
        /// colours and two shares from 0 to 1.
        #[test]
        fn any_glass_writes_a_well_formed_brush(
            strength in any::<u8>(), dim in any::<u8>(), tint in any::<[u8; 3]>(), edge in any::<bool>(),
        ) {
            let g = Glass { strength, dim, tint, edge };
            let text = g.brush();
            let inner = text.strip_prefix("acrylic(").and_then(|t| t.strip_suffix(')')).unwrap();
            let parts: Vec<&str> = inner.split(',').collect();
            prop_assert_eq!(parts.len(), 4);
            prop_assert!(parts[0].len() == 7 && parts[0].starts_with('#'));
            prop_assert!(parts[3].len() == 9 && parts[3].starts_with('#'));
            for share in [parts[1], parts[2]] {
                let v: f32 = share.parse().unwrap();
                prop_assert!((0.0..=1.0).contains(&v), "{}", share);
            }
            let wash = g.wash();
            prop_assert!(wash.len() == 9 && wash.starts_with('#'));
            prop_assert!(u32::from_str_radix(&wash[1..], 16).is_ok());
        }
    }
}
