//! A profile per game: while a chosen game runs, the overlay, the recording
//! and the screen filter are the ones kept for it, and when it closes they
//! are what they were. What was there before is kept in the settings
//! themselves, so a crash in the middle is put right at the next start.

use crate::settings::{ScreenFilter, Settings};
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

impl GameOverlay {
    pub fn capture(s: &Settings) -> Self {
        Self {
            enabled: s.overlay_enabled,
            metrics: s.overlay_metrics.clone(),
            columns: s.overlay_columns,
            anchor: s.overlay_anchor.clone(),
            scale: s.overlay_scale,
            opacity: s.overlay_opacity,
            shape: s.overlay_shape.clone(),
        }
    }

    fn apply_to(&self, s: &mut Settings) {
        s.overlay_enabled = self.enabled;
        s.overlay_metrics = self.metrics.clone();
        s.overlay_columns = self.columns.min(6);
        s.overlay_anchor = self.anchor.clone();
        s.overlay_scale = self.scale;
        s.overlay_opacity = self.opacity;
        s.overlay_shape = self.shape.clone();
    }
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

impl GameCapture {
    pub fn capture(s: &Settings) -> Self {
        Self {
            replay: s.capture_replay,
            seconds: s.capture_seconds,
            fps: s.capture_fps,
            quality: s.capture_quality.clone(),
            max_height: s.capture_max_height,
        }
    }

    fn apply_to(&self, s: &mut Settings) {
        s.capture_replay = self.replay;
        s.capture_seconds = self.seconds;
        s.capture_fps = self.fps;
        s.capture_quality = self.quality.clone();
        s.capture_max_height = self.max_height;
    }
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

impl Parts {
    /// All three, as the settings have them now.
    pub fn capture(s: &Settings) -> Self {
        Self {
            overlay: Some(GameOverlay::capture(s)),
            capture: Some(GameCapture::capture(s)),
            screen: Some(s.screen_filter.clone()),
        }
    }

    /// The same parts as `self` has, with the settings' values now.
    fn the_same_of(&self, s: &Settings) -> Self {
        Self {
            overlay: self.overlay.as_ref().map(|_| GameOverlay::capture(s)),
            capture: self.capture.as_ref().map(|_| GameCapture::capture(s)),
            screen: self.screen.as_ref().map(|_| s.screen_filter.clone()),
        }
    }

    fn apply_to(&self, s: &mut Settings) {
        if let Some(o) = &self.overlay {
            o.apply_to(s);
        }
        if let Some(c) = &self.capture {
            c.apply_to(s);
        }
        if let Some(f) = &self.screen {
            s.screen_filter = f.clone();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.overlay.is_none() && self.capture.is_none() && self.screen.is_none()
    }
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

/// A name to show for a program: its file name without `.exe`, the first
/// letter large.
pub fn shown_name(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Run every few seconds with `running` telling whether a program (by file
/// name, lower case) runs now. Puts back what a closed game's profile
/// replaced and switches to a running game's. Returns whether the settings
/// changed (the caller then saves and applies them).
pub fn step(s: &mut Settings, running: &dyn Fn(&str) -> bool) -> bool {
    let mut changed = false;
    if let Some(before) = &s.game_profile_before {
        let still = running(&before.exe) && s.game_profiles.iter().any(|p| p.exe == before.exe);
        if still {
            return false;
        }
        if let Some(before) = s.game_profile_before.take() {
            before.parts.apply_to(s);
            changed = true;
        }
    }
    let next = s
        .game_profiles
        .iter()
        .find(|p| !p.parts.is_empty() && running(&p.exe))
        .cloned();
    if let Some(p) = next {
        let before = p.parts.the_same_of(s);
        p.parts.apply_to(s);
        s.game_profile_before = Some(Before {
            exe: p.exe,
            parts: before,
        });
        changed = true;
    }
    changed
}

/// While a game's profile is on, what it switched belongs to it: a
/// settings draft written back must not undo it. Copies those parts (and
/// what to put back) from `live` to `dst`.
pub fn carry_active(dst: &mut Settings, live: &Settings) {
    dst.game_profile_before = live.game_profile_before.clone();
    if let Some(before) = &live.game_profile_before {
        before.parts.the_same_of(live).apply_to(dst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(exe: &str, s: &Settings) -> GameProfile {
        GameProfile {
            exe: exe.into(),
            name: shown_name(exe),
            parts: Parts::capture(s),
        }
    }

    #[test]
    fn a_game_switches_its_parts_and_closing_it_puts_them_back() {
        let mut s = Settings::default();
        s.overlay_enabled = false;
        s.capture_fps = 60;
        let mut p = game("game.exe", &s);
        p.parts.overlay.as_mut().unwrap().enabled = true;
        p.parts.capture.as_mut().unwrap().fps = 120;
        // The screen is left alone by this one.
        p.parts.screen = None;
        s.game_profiles.push(p);

        assert!(!step(&mut s, &|_| false));
        assert!(step(&mut s, &|exe| exe == "game.exe"));
        assert!(s.overlay_enabled);
        assert_eq!(s.capture_fps, 120);
        assert_eq!(s.game_profile_before.as_ref().unwrap().exe, "game.exe");
        assert!(s
            .game_profile_before
            .as_ref()
            .unwrap()
            .parts
            .screen
            .is_none());
        // Still running: nothing more to do.
        assert!(!step(&mut s, &|exe| exe == "game.exe"));
        // A change made by hand to what the profile left alone stays.
        s.screen_filter.brightness = 0.2;
        assert!(step(&mut s, &|_| false));
        assert!(!s.overlay_enabled);
        assert_eq!(s.capture_fps, 60);
        assert_eq!(s.screen_filter.brightness, 0.2);
        assert!(s.game_profile_before.is_none());
    }

    #[test]
    fn a_crash_in_the_middle_is_put_right_at_the_next_start() {
        let mut s = Settings::default();
        let mut p = game("game.exe", &s);
        p.parts.overlay.as_mut().unwrap().enabled = !s.overlay_enabled;
        s.game_profiles.push(p);
        let at_first = s.overlay_enabled;
        step(&mut s, &|_| true);
        // Saved with the profile on, read again later with the game gone.
        let json = serde_json::to_string(&s).unwrap();
        let mut later: Settings = serde_json::from_str(&json).unwrap();
        assert_ne!(later.overlay_enabled, at_first);
        assert!(step(&mut later, &|_| false));
        assert_eq!(later.overlay_enabled, at_first);
    }

    #[test]
    fn one_game_closing_as_another_runs_goes_through_what_was_there_before() {
        let mut s = Settings::default();
        s.capture_fps = 60;
        let mut a = game("a.exe", &s);
        a.parts.capture.as_mut().unwrap().fps = 30;
        let mut b = game("b.exe", &s);
        b.parts.capture.as_mut().unwrap().fps = 144;
        s.game_profiles.extend([a, b]);
        step(&mut s, &|exe| exe == "a.exe");
        assert_eq!(s.capture_fps, 30);
        assert!(step(&mut s, &|exe| exe == "b.exe"));
        assert_eq!(s.capture_fps, 144);
        // What goes back at the end is what was there before any game.
        step(&mut s, &|_| false);
        assert_eq!(s.capture_fps, 60);
        // A profile removed while its game runs lets go at once.
        step(&mut s, &|exe| exe == "a.exe");
        s.game_profiles.clear();
        assert!(step(&mut s, &|exe| exe == "a.exe"));
        assert_eq!(s.capture_fps, 60);
    }

    #[test]
    fn a_draft_written_back_leaves_a_running_games_parts_alone() {
        let mut live = Settings::default();
        live.capture_fps = 60;
        let mut p = game("game.exe", &live);
        p.parts.capture.as_mut().unwrap().fps = 120;
        p.parts.overlay = None;
        p.parts.screen = None;
        live.game_profiles.push(p);
        let mut draft = live.clone();
        step(&mut live, &|_| true);
        draft.capture_fps = 30;
        draft.overlay_scale = 1.5;
        carry_active(&mut draft, &live);
        assert_eq!(draft.capture_fps, 120);
        assert_eq!(draft.overlay_scale, 1.5);
        assert!(draft.game_profile_before.is_some());
    }

    #[test]
    fn names_come_from_the_file() {
        assert_eq!(exe_name(r"C:\Games\Halo\HALO.exe"), "halo.exe");
        assert_eq!(exe_name("cs2.exe"), "cs2.exe");
        assert_eq!(shown_name("halo.exe"), "Halo");
        assert_eq!(shown_name(""), "");
    }
}
