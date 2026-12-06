//! The global shortcuts' chords (#569): which keys each action uses, or
//! none, as stored in `Settings.shortcuts`. Registering them with Windows is
//! `src-egui/src/hotkey.rs`; this module is the pure part — names, parsing,
//! the rules a new chord must pass and the defaults (the chords before #569,
//! so a settings file without the field changes nothing).
//!
//! A chord is stored as its name (`"Ctrl+Alt+O"`), off as `null`. A value
//! this version can't read falls back to that action's default rather than
//! failing the whole settings file.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The modifier keys of a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Mods {
    pub const ALT: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: false,
    };
    pub const CTRL_ALT: Mods = Mods {
        ctrl: true,
        alt: true,
        shift: false,
    };
    pub const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        alt: false,
        shift: true,
    };
    pub const ALT_SHIFT: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: true,
    };
    pub const CTRL_ALT_SHIFT: Mods = Mods {
        ctrl: true,
        alt: true,
        shift: true,
    };

    fn count(self) -> usize {
        usize::from(self.ctrl) + usize::from(self.alt) + usize::from(self.shift)
    }

    /// Ctrl and Alt together are AltGr on many keyboard layouts.
    pub fn is_alt_gr(self) -> bool {
        self.ctrl && self.alt
    }

    /// Parses `"Ctrl+Alt"` (any order and case); `None` for anything else.
    pub fn parse(text: &str) -> Option<Mods> {
        let mut mods = Mods::default();
        for part in text.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => mods.ctrl = true,
                "alt" => mods.alt = true,
                "shift" => mods.shift = true,
                _ => return None,
            }
        }
        (mods.count() > 0).then_some(mods)
    }
}

impl fmt::Display for Mods {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
        ];
        let text: Vec<&str> = names
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, name)| *name)
            .collect();
        f.write_str(&text.join("+"))
    }
}

/// Windows' virtual-key code of F1; F1…F24 follow in order.
pub const VK_F1: u32 = 0x70;
const VK_F24: u32 = 0x87;

/// The keys a chord can end in besides letters, digits and F-keys: Windows'
/// virtual-key code and the name shown.
const OTHER_KEYS: &[(u32, &str)] = &[
    (0x20, "Space"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
];

/// A key's name, or `None` for a key a chord can't end in.
pub fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from),
        VK_F1..=VK_F24 => Some(format!("F{}", vk - VK_F1 + 1)),
        _ => OTHER_KEYS
            .iter()
            .find(|(code, _)| *code == vk)
            .map(|(_, name)| (*name).to_owned()),
    }
}

fn key_from_name(name: &str) -> Option<u32> {
    let compact: String = name.chars().filter(|c| !c.is_whitespace()).collect();
    let upper = compact.to_ascii_uppercase();
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(VK_F1 + n - 1);
        }
    }
    OTHER_KEYS
        .iter()
        .find(|(_, key)| key.replace(' ', "").eq_ignore_ascii_case(&compact))
        .map(|(code, _)| *code)
}

/// One chord: modifiers and a key (a Windows virtual-key code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: Mods,
    pub vk: u32,
}

impl Shortcut {
    pub const fn new(mods: Mods, vk: u32) -> Self {
        Self { mods, vk }
    }

    /// Parses `"Ctrl+Alt+O"`: modifiers in any order and case, then a key
    /// [`key_name`] knows. `None` for anything else.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let (mods, key) = text.trim().rsplit_once('+')?;
        Some(Shortcut {
            mods: Mods::parse(mods)?,
            vk: key_from_name(key)?,
        })
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = key_name(self.vk).unwrap_or_else(|| format!("0x{:02X}", self.vk));
        write!(f, "{}+{key}", self.mods)
    }
}

impl Serialize for Shortcut {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// What a shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Overlay,
    Microphone,
    /// The tray menu's actions, off unless chosen (#594).
    ControlCenter,
    Settings,
    Status,
    Recording,
    OverlayLock,
    /// The capture panel (Alt+X).
    CapturePanel,
    /// Saves the instant replay (Alt+F10).
    SaveReplay,
    /// Starts or stops a video recording (Alt+F9).
    RecordVideo,
    /// Takes a screenshot (Alt+F1).
    Screenshot,
    /// Keeps the window in front on top of the others (Ctrl+Alt+T).
    PinOnTop,
    /// Opens the panel of small tools (Alt+W); taken only while the panel
    /// is switched on.
    Widgets,
}

/// Every action; each has one chord of its own.
pub const SINGLE_ACTIONS: [Action; 13] = [
    Action::Overlay,
    Action::Microphone,
    Action::ControlCenter,
    Action::Settings,
    Action::Status,
    Action::Recording,
    Action::OverlayLock,
    Action::CapturePanel,
    Action::SaveReplay,
    Action::RecordVideo,
    Action::Screenshot,
    Action::PinOnTop,
    Action::Widgets,
];

impl Action {
    /// What it does, in the words Settings and Status use.
    pub fn purpose(self) -> &'static str {
        match self {
            Action::Overlay => "shows or hides the overlay",
            Action::Microphone => "mutes the microphone",
            Action::ControlCenter => "opens VANTA",
            Action::Settings => "opens Settings",
            Action::Status => "opens Status",
            Action::Recording => "starts or stops logging",
            Action::OverlayLock => "locks or unlocks the overlay",
            Action::CapturePanel => "opens the capture panel",
            Action::SaveReplay => "saves the instant replay",
            Action::RecordVideo => "starts or stops a video recording",
            Action::Screenshot => "takes a screenshot",
            Action::PinOnTop => "keeps a window on top",
            Action::Widgets => "opens the widgets panel",
        }
    }
}

/// Why a new chord can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// Fewer than two of Ctrl, Alt and Shift (Alt with a letter, digit or
    /// F-key alone is allowed): it would take a key or a shortcut that programs
    /// use (Ctrl+C, Alt+F4) from every program.
    TooFewModifiers,
    /// Another action already uses it.
    InUse(Action),
}

/// Every global shortcut: a chord per action, `None` = off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shortcuts {
    pub overlay: Option<Shortcut>,
    pub microphone: Option<Shortcut>,
    pub control_center: Option<Shortcut>,
    pub settings: Option<Shortcut>,
    pub status: Option<Shortcut>,
    pub recording: Option<Shortcut>,
    pub overlay_lock: Option<Shortcut>,
    pub capture_panel: Option<Shortcut>,
    pub save_replay: Option<Shortcut>,
    pub record_video: Option<Shortcut>,
    pub screenshot: Option<Shortcut>,
    pub pin_on_top: Option<Shortcut>,
    pub widgets: Option<Shortcut>,
}

impl Default for Shortcuts {
    /// The overlay's and the microphone's chords, and the capture keys. The tray
    /// actions added in #594 are off: a chord of ours could take one another
    /// program uses, and these are wanted by fewer people.
    fn default() -> Self {
        Self {
            overlay: Some(Shortcut::new(Mods::ALT, 0x45)),
            microphone: Some(Shortcut::new(Mods::CTRL_ALT, 0x4D)),
            control_center: None,
            settings: None,
            status: None,
            recording: None,
            overlay_lock: None,
            // The capture keys games already know from NVIDIA's overlay.
            capture_panel: Some(Shortcut::new(Mods::ALT, 0x58)),
            save_replay: Some(Shortcut::new(Mods::ALT, 0x79)),
            record_video: Some(Shortcut::new(Mods::ALT, 0x78)),
            screenshot: Some(Shortcut::new(Mods::ALT, 0x70)),
            pin_on_top: Some(Shortcut::new(Mods::CTRL_ALT, 0x54)),
            widgets: Some(Shortcut::new(Mods::ALT, 0x57)),
        }
    }
}

impl<'de> Deserialize<'de> for Shortcuts {
    /// Lenient: a missing or unreadable value is that action's default,
    /// `null` is off.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let defaults = Shortcuts::default();
        let field = |name: &str| value.get(name);
        let chord = |name: &str, default: Option<Shortcut>| match field(name) {
            None => default,
            Some(serde_json::Value::Null) => None,
            Some(v) => v.as_str().and_then(Shortcut::parse).or(default),
        };
        Ok(Shortcuts {
            overlay: chord("overlay", defaults.overlay),
            microphone: chord("microphone", defaults.microphone),
            control_center: chord("controlCenter", defaults.control_center),
            settings: chord("settings", defaults.settings),
            status: chord("status", defaults.status),
            recording: chord("recording", defaults.recording),
            overlay_lock: chord("overlayLock", defaults.overlay_lock),
            capture_panel: chord("capturePanel", defaults.capture_panel),
            save_replay: chord("saveReplay", defaults.save_replay),
            record_video: chord("recordVideo", defaults.record_video),
            screenshot: chord("screenshot", defaults.screenshot),
            pin_on_top: chord("pinOnTop", defaults.pin_on_top),
            widgets: chord("widgets", defaults.widgets),
        })
    }
}

impl Shortcuts {
    /// The action's chord.
    pub fn get(&self, action: Action) -> Option<Shortcut> {
        match action {
            Action::Overlay => self.overlay,
            Action::Microphone => self.microphone,
            Action::ControlCenter => self.control_center,
            Action::Settings => self.settings,
            Action::Status => self.status,
            Action::Recording => self.recording,
            Action::OverlayLock => self.overlay_lock,
            Action::CapturePanel => self.capture_panel,
            Action::SaveReplay => self.save_replay,
            Action::RecordVideo => self.record_video,
            Action::Screenshot => self.screenshot,
            Action::PinOnTop => self.pin_on_top,
            Action::Widgets => self.widgets,
        }
    }

    /// Sets the action's chord.
    pub fn set(&mut self, action: Action, chord: Option<Shortcut>) {
        match action {
            Action::Overlay => self.overlay = chord,
            Action::Microphone => self.microphone = chord,
            Action::ControlCenter => self.control_center = chord,
            Action::Settings => self.settings = chord,
            Action::Status => self.status = chord,
            Action::Recording => self.recording = chord,
            Action::OverlayLock => self.overlay_lock = chord,
            Action::CapturePanel => self.capture_panel = chord,
            Action::SaveReplay => self.save_replay = chord,
            Action::RecordVideo => self.record_video = chord,
            Action::Screenshot => self.screenshot = chord,
            Action::PinOnTop => self.pin_on_top = chord,
            Action::Widgets => self.widgets = chord,
        }
    }

    /// The action other than `except` that uses `chord`.
    fn user_of(&self, chord: Shortcut, except: Action) -> Option<Action> {
        SINGLE_ACTIONS
            .into_iter()
            .filter(|&a| a != except)
            .find(|&a| self.get(a) == Some(chord))
    }

    /// Why `chord` can't be `action`'s, or `None` when it can. Whether
    /// AltGr types a character with it depends on the keyboard layouts, so
    /// Windows answers that (`hotkey::alt_gr_char`).
    pub fn check(&self, action: Action, chord: Shortcut) -> Option<Rejected> {
        if chord.mods.count() < 2 && !alt_with_letter_or_digit(chord) {
            return Some(Rejected::TooFewModifiers);
        }
        self.user_of(chord, action).map(Rejected::InUse)
    }
}

/// Alt with a letter, a digit or an F-key, the in-game overlay convention
/// (Alt+E, Alt+Z, Alt+F10). Not Alt+F4, Alt+Tab, Alt+Space or Alt+Enter,
/// which Windows and games use.
fn alt_with_letter_or_digit(chord: Shortcut) -> bool {
    chord.mods == Mods::ALT
        && (matches!(chord.vk, 0x30..=0x39 | 0x41..=0x5A)
            || (matches!(chord.vk, 0x70..=0x7B) && chord.vk != 0x73))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_reads_back_as_it_was_written() {
        for text in [
            "Ctrl+Alt+O",
            "Ctrl+Shift+F12",
            "Alt+Shift+Page Up",
            "Ctrl+Alt+Shift+7",
            "Ctrl+Alt+Delete",
        ] {
            let chord = Shortcut::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(chord.to_string(), text);
        }
        // Order and case don't matter when reading; the name is canonical.
        assert_eq!(
            Shortcut::parse("shift+ctrl+o").unwrap().to_string(),
            "Ctrl+Shift+O"
        );
        assert_eq!(
            Shortcut::parse("Ctrl+Alt+pageup").unwrap().to_string(),
            "Ctrl+Alt+Page Up"
        );
        assert_eq!(Shortcut::parse("Ctrl+Alt+F1").unwrap().vk, VK_F1);
    }

    #[test]
    fn what_is_not_a_chord_is_refused() {
        for text in [
            "",
            "O",
            "Ctrl+",
            "Ctrl+Alt+F25",
            "Win+O",
            "Ctrl+Alt+Ö",
            "Ctrl+Alt+Esc",
        ] {
            assert_eq!(Shortcut::parse(text), None, "{text}");
        }
    }

    #[test]
    fn the_defaults_are_the_chords_from_before() {
        let s = Shortcuts::default();
        assert_eq!(s.overlay.unwrap().to_string(), "Alt+E");
        assert_eq!(s.microphone.unwrap().to_string(), "Ctrl+Alt+M");
    }

    #[test]
    fn shortcuts_round_trip_through_json_and_null_is_off() {
        let s = Shortcuts {
            microphone: None,
            overlay: Shortcut::parse("Ctrl+Shift+F10"),
            ..Shortcuts::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(
            json,
            r#"{"overlay":"Ctrl+Shift+F10","microphone":null,"controlCenter":null,"settings":null,"status":null,"recording":null,"overlayLock":null,"capturePanel":"Alt+X","saveReplay":"Alt+F10","recordVideo":"Alt+F9","screenshot":"Alt+F1","pinOnTop":"Ctrl+Alt+T","widgets":"Alt+W"}"#
        );
        assert_eq!(serde_json::from_str::<Shortcuts>(&json).unwrap(), s);
    }

    #[test]
    fn a_file_with_removed_shortcuts_still_reads() {
        // Keys of shortcuts that no longer exist are ignored, and their
        // chords are free again.
        let s: Shortcuts = serde_json::from_str(
            r#"{"overlay":"Ctrl+Alt+O","recording":"Ctrl+Alt+R","floating":"Ctrl+Alt+L","nextProfile":"Ctrl+Alt+P","profiles":"Ctrl+Alt","deskLamp":"Ctrl+Shift+L"}"#,
        )
        .unwrap();
        assert_eq!(s.recording, Shortcut::parse("Ctrl+Alt+R"));
        assert_eq!(s.overlay, Shortcut::parse("Ctrl+Alt+O"));
        let json = serde_json::to_string(&s).unwrap();
        for gone in ["floating", "nextProfile", "profiles", "deskLamp"] {
            assert!(!json.contains(gone), "{gone}");
        }
        for chord in ["Ctrl+Alt+P", "Ctrl+Alt+F3", "Ctrl+Shift+L"] {
            assert_eq!(
                s.check(Action::Status, Shortcut::parse(chord).unwrap()),
                None
            );
        }
    }

    #[test]
    fn a_missing_or_unreadable_value_is_that_actions_default() {
        let s: Shortcuts =
            serde_json::from_str(r#"{"overlay":"Ctrl+Alt+Nope","settings":42,"microphone":null}"#)
                .unwrap();
        let d = Shortcuts::default();
        assert_eq!(s.overlay, d.overlay);
        assert_eq!(s.settings, d.settings);
        assert_eq!(s.microphone, None);
    }

    #[test]
    fn a_chord_needs_two_modifiers_and_must_be_free() {
        let s = Shortcuts::default();
        let chord = |t| Shortcut::parse(t).unwrap();
        assert_eq!(
            s.check(Action::Overlay, chord("Ctrl+F5")),
            Some(Rejected::TooFewModifiers)
        );
        assert_eq!(
            s.check(Action::Overlay, chord("Ctrl+Alt+M")),
            Some(Rejected::InUse(Action::Microphone))
        );
        assert_eq!(s.check(Action::Microphone, chord("Ctrl+Alt+F3")), None);
        // Its own chord is no clash.
        assert_eq!(s.check(Action::Overlay, chord("Alt+E")), None);
        // Alt with a letter or digit is allowed; Alt+F4 and Ctrl+key are not.
        assert_eq!(s.check(Action::Settings, chord("Alt+Z")), None);
        assert_eq!(
            s.check(Action::Settings, chord("Alt+F4")),
            Some(Rejected::TooFewModifiers)
        );
        assert_eq!(s.check(Action::Overlay, chord("Ctrl+Shift+O")), None);
    }

    /// The tray actions (#594) are off by default, and a settings file from
    /// #569 (without them) reads as off too — nothing new starts taking keys.
    #[test]
    fn the_tray_actions_are_off_until_chosen() {
        let d = Shortcuts::default();
        for action in [
            Action::ControlCenter,
            Action::Settings,
            Action::Status,
            Action::Recording,
            Action::OverlayLock,
        ] {
            assert_eq!(d.get(action), None, "{action:?}");
        }
        let older: Shortcuts =
            serde_json::from_str(r#"{"overlay":"Alt+E","microphone":"Ctrl+Alt+M"}"#).unwrap();
        assert_eq!(older, d);
    }

    #[test]
    fn the_capture_keys_are_nvidias() {
        let d = Shortcuts::default();
        let label = |a| d.get(a).map(|c: Shortcut| c.to_string());
        assert_eq!(label(Action::CapturePanel).as_deref(), Some("Alt+X"));
        assert_eq!(label(Action::SaveReplay).as_deref(), Some("Alt+F10"));
        assert_eq!(label(Action::RecordVideo).as_deref(), Some("Alt+F9"));
        assert_eq!(label(Action::Screenshot).as_deref(), Some("Alt+F1"));
        // Picked again in Settings, they are allowed; Alt+F4 still isn't.
        let mut s = d.clone();
        s.set(Action::SaveReplay, None);
        assert_eq!(
            s.check(Action::SaveReplay, Shortcut::parse("Alt+F10").unwrap()),
            None
        );
        assert_eq!(
            s.check(Action::SaveReplay, Shortcut::parse("Alt+F4").unwrap()),
            Some(Rejected::TooFewModifiers)
        );
    }

    #[test]
    fn a_tray_action_is_stored_and_clashes_like_the_others() {
        let mut s = Shortcuts::default();
        let chord = Shortcut::parse("Ctrl+Shift+L").unwrap();
        s.set(Action::Status, Some(chord));
        assert_eq!(s.status, Some(chord));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""status":"Ctrl+Shift+L""#), "{json}");
        assert_eq!(serde_json::from_str::<Shortcuts>(&json).unwrap(), s);
        // Taken now, for any other action; free for the action itself.
        assert_eq!(
            s.check(Action::Recording, chord),
            Some(Rejected::InUse(Action::Status))
        );
        assert_eq!(s.check(Action::Status, chord), None);
    }
}
