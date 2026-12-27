//! 0.1.0's looks for an app's icon, as its icon choices were kept: only
//! read (`desktop_icons`), the drawing is `app_wear`'s now.

use serde::{Deserialize, Serialize};

/// The kind of look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// The app's own icon.
    #[default]
    Original,
    Dark,
    Clear,
    /// Clear on a dark tile: smoked glass.
    ClearDark,
    Tinted,
}

/// A look: its kind and, for Tinted, the colour (hue 0..1) and how strong
/// it is (0..1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub mode: Mode,
    pub hue: f32,
    pub strength: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            mode: Mode::Original,
            hue: 0.58,
            strength: 0.8,
        }
    }
}
