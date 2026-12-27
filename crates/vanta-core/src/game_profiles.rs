//! A profile per game: while a chosen game runs, the overlay, the recording
//! and the screen filter are the ones kept for it, and when it closes they
//! are what they were. What was there before is kept in the settings
//! themselves, so a crash in the middle is put right at the next start.

use crate::settings::ScreenFilter;
use serde::{Deserialize, Serialize};

/// The overlay as a game wants it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameOverlay {
    pub enabled: bool,
    pub metrics: Vec<String>,
    pub columns: u8,
    pub anchor: String,
    pub scale: f64,
    pub opacity: f64,
    pub shape: String,
}

/// The recording as a game wants it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameCapture {
    pub replay: bool,
    pub seconds: u32,
    pub fps: u32,
    pub quality: String,
    pub max_height: u32,
}

/// The three things a game profile can switch; `None` leaves that one as
/// it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Parts {
    pub overlay: Option<GameOverlay>,
    pub capture: Option<GameCapture>,
    pub screen: Option<ScreenFilter>,
}

/// One game and what it switches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameProfile {
    /// The program's file name, lower case: `game.exe`.
    pub exe: String,
    /// Its name as the list shows it.
    pub name: String,
    #[serde(flatten)]
    pub parts: Parts,
}

/// What a running game's profile replaced, to put back when it closes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Before {
    pub exe: String,
    #[serde(flatten)]
    pub parts: Parts,
}

/// A program's file name as profiles keep it: no folder, lower case.
pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_lowercase()
}

#[cfg(test)]
mod tests {}
