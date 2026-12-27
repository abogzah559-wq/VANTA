//! The global shortcuts' chords (#569): which keys each action uses, or
//! none, as stored in `Settings.shortcuts`. Registering them with Windows is
//! `apps/vanta/src/hotkey.rs`; this module is the pure part — names, parsing,
//! the rules a new chord must pass and the defaults (the chords before #569,
//! so a settings file without the field changes nothing).
//!
//! A chord is stored as its name (`"Ctrl+Alt+O"`, `"Win+Num 1"`,
//! `"Mouse 4"`), off as `null`. A value this version can't read falls back
//! to that action's default rather than failing the whole settings file.
//! Any key is a chord's (`07` P5): with any of Win, Ctrl, Alt and Shift, or
//! none.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The modifier keys of a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Mods {
    pub const ALT: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: false,
        win: false,
    };
    pub const CTRL_ALT: Mods = Mods {
        ctrl: true,
        alt: true,
        shift: false,
        win: false,
    };
    pub const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        alt: false,
        shift: true,
        win: false,
    };
    pub const ALT_SHIFT: Mods = Mods {
        ctrl: false,
        alt: true,
        shift: true,
        win: false,
    };
    pub const CTRL_ALT_SHIFT: Mods = Mods {
        ctrl: true,
        alt: true,
        shift: true,
        win: false,
    };

    pub const NONE: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };
    pub const WIN: Mods = Mods {
        ctrl: false,
        alt: false,
        shift: false,
        win: true,
    };
    pub const CTRL: Mods = Mods {
        ctrl: true,
        alt: false,
        shift: false,
        win: false,
    };

    /// No modifier held.
    pub fn is_empty(self) -> bool {
        self == Mods::NONE
    }

    /// Parses `"Ctrl+Alt"` (any order and case); `None` for anything else.
    pub fn parse(text: &str) -> Option<Mods> {
        let mut mods = Mods::default();
        for part in text.split('+') {
            mods = mods.with(part)?;
        }
        (!mods.is_empty()).then_some(mods)
    }

    /// With the modifier named `part` too; `None` when it names none.
    fn with(mut self, part: &str) -> Option<Mods> {
        match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" => self.ctrl = true,
            "alt" => self.alt = true,
            "shift" => self.shift = true,
            "win" => self.win = true,
            _ => return None,
        }
        Some(self)
    }
}

impl fmt::Display for Mods {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Windows' order: Win, Ctrl, Alt, Shift.
        let names = [
            (self.win, "Win"),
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

/// The guard's panic-restore key, Ctrl+Alt+Shift+V (`01` §10): fixed,
/// so no action may take it ([`crate::conflicts`]).
pub const PANIC: Shortcut = Shortcut::new(Mods::CTRL_ALT_SHIFT, 0x56);

/// Windows' virtual-key code of F1; F1…F24 follow in order.
pub const VK_F1: u32 = 0x70;
const VK_F24: u32 = 0x87;

/// The keys besides letters, digits and F-keys that have a name of their
/// own: Windows' virtual-key code and the name stored. Any other key is
/// stored by its code ("VK 0xBA").
const OTHER_KEYS: &[(u32, &str)] = &[
    (0x05, "Mouse 4"),
    (0x06, "Mouse 5"),
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0D, "Enter"),
    (0x13, "Pause"),
    (0x14, "Caps Lock"),
    (0x1B, "Esc"),
    (0x20, "Space"),
    (0x21, "Page Up"),
    (0x22, "Page Down"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "Left"),
    (0x26, "Up"),
    (0x27, "Right"),
    (0x28, "Down"),
    (0x2C, "Print Screen"),
    (0x2D, "Insert"),
    (0x2E, "Delete"),
    (0x5B, "Left Win"),
    (0x5C, "Right Win"),
    (0x5D, "Menu"),
    (0x60, "Num 0"),
    (0x61, "Num 1"),
    (0x62, "Num 2"),
    (0x63, "Num 3"),
    (0x64, "Num 4"),
    (0x65, "Num 5"),
    (0x66, "Num 6"),
    (0x67, "Num 7"),
    (0x68, "Num 8"),
    (0x69, "Num 9"),
    (0x6A, "Num Multiply"),
    (0x6B, "Num Add"),
    (0x6D, "Num Subtract"),
    (0x6E, "Num Decimal"),
    (0x6F, "Num Divide"),
    (0x90, "Num Lock"),
    (0x91, "Scroll Lock"),
    (0xA0, "Left Shift"),
    (0xA1, "Right Shift"),
    (0xA2, "Left Ctrl"),
    (0xA3, "Right Ctrl"),
    (0xA4, "Left Alt"),
    (0xA5, "Right Alt"),
    (0xA6, "Browser Back"),
    (0xA7, "Browser Forward"),
    (0xA8, "Browser Refresh"),
    (0xA9, "Browser Stop"),
    (0xAA, "Browser Search"),
    (0xAB, "Favourites"),
    (0xAC, "Browser Home"),
    (0xAD, "Mute"),
    (0xAE, "Volume Down"),
    (0xAF, "Volume Up"),
    (0xB0, "Next Track"),
    (0xB1, "Previous Track"),
    (0xB2, "Stop"),
    (0xB3, "Play Pause"),
    (0xB4, "Mail"),
    (0xB5, "Media"),
    (0xB6, "App 1"),
    (0xB7, "App 2"),
];

/// The mouse's buttons 4 and 5, as keys (`VK_XBUTTON1`, `VK_XBUTTON2`).
pub const MOUSE_4: u32 = 0x05;
pub const MOUSE_5: u32 = 0x06;

/// A key's name, or `None` for a code that is no key (0, 0xFF and up, the
/// left and right mouse buttons, Shift, Ctrl and Alt without their side).
pub fn key_name(vk: u32) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(String::from),
        VK_F1..=VK_F24 => Some(format!("F{}", vk - VK_F1 + 1)),
        0x00..=0x04 | 0x07 | 0x10..=0x12 | 0xFF.. => None,
        _ => Some(
            OTHER_KEYS
                .iter()
                .find(|(code, _)| *code == vk)
                .map_or_else(|| format!("VK 0x{vk:02X}"), |(_, name)| (*name).to_owned()),
        ),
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
    if let Some(code) = upper
        .strip_prefix("VK0X")
        .and_then(|n| u32::from_str_radix(n, 16).ok())
    {
        return key_name(code).map(|_| code);
    }
    OTHER_KEYS
        .iter()
        .find(|(_, key)| key.replace(' ', "").eq_ignore_ascii_case(&compact))
        .map(|(code, _)| *code)
}

/// What Windows itself does with `chord`, for a chord Windows keeps for
/// itself (`07` P5): it takes them before any program, so none is VANTA's.
pub fn windows_use(chord: Shortcut) -> Option<&'static str> {
    let m = chord.mods;
    let win = Mods::WIN;
    let alt = Mods::ALT;
    let with = |mods: Mods, keys: &[u32]| m == mods && keys.contains(&chord.vk);
    let use_ = if m.is_empty() && matches!(chord.vk, 0x5B | 0x5C) {
        "opens Start"
    } else if m.is_empty() && chord.vk == 0x2C {
        "opens the Snipping Tool"
    } else if with(win, &[0x4C]) {
        "locks the PC"
    } else if with(win, &[0x44]) {
        "shows the desktop"
    } else if with(win, &[0x45]) {
        "opens File Explorer"
    } else if with(win, &[0x52]) {
        "opens Run"
    } else if with(win, &[0x49]) {
        "opens Settings"
    } else if with(win, &[0x41]) {
        "opens quick settings"
    } else if with(win, &[0x4E]) {
        "opens the notifications"
    } else if with(win, &[0x53]) {
        "opens search"
    } else if with(win, &[0x56]) {
        "opens the clipboard's history"
    } else if with(win, &[0x58]) {
        "opens the Start button's menu"
    } else if with(win, &[0x09]) {
        "opens Task View"
    } else if with(win, &[0x47]) {
        "opens Game Bar"
    } else if with(win, &[0x4D]) {
        "minimises every window"
    } else if with(win, &[0x25, 0x26, 0x27, 0x28]) {
        "snaps the window in front"
    } else if with(win, &[0x24]) {
        "minimises every window but the one in front"
    } else if with(win, &[0x20]) {
        "switches the keyboard's language"
    } else if with(win, &[0xBE]) {
        "opens the emoji panel"
    } else if with(win, &[0x48]) {
        "starts voice typing"
    } else if with(win, &[0x4B]) {
        "opens Cast"
    } else if with(win, &[0x50]) {
        "chooses how the screens show"
    } else if with(win, &[0x55]) {
        "opens Accessibility settings"
    } else if with(win, &[0x2C]) {
        "saves a screenshot"
    } else if m == win && (0x31..=0x39).contains(&chord.vk) {
        "opens the taskbar's app in that place"
    } else if with(Mods { shift: true, ..win }, &[0x53]) {
        "opens the Snipping Tool"
    } else if with(Mods { alt: true, ..win }, &[0x52]) {
        "records with Game Bar"
    } else if with(Mods { alt: true, ..win }, &[0x2C]) {
        "takes a Game Bar screenshot"
    } else if with(Mods { ctrl: true, ..win }, &[0x44]) {
        "adds a virtual desktop"
    } else if with(Mods { ctrl: true, ..win }, &[0x25, 0x27]) {
        "moves to the next virtual desktop"
    } else if with(Mods { ctrl: true, ..win }, &[0x73]) {
        "closes the virtual desktop"
    } else if with(alt, &[0x09]) || with(Mods::ALT_SHIFT, &[0x09]) {
        "switches between windows"
    } else if with(alt, &[0x73]) {
        "closes the window in front"
    } else if with(alt, &[0x1B]) {
        "moves to the next window"
    } else if with(alt, &[0x20]) {
        "opens the window's menu"
    } else if with(Mods::CTRL, &[0x1B]) {
        "opens Start"
    } else if with(Mods::CTRL_SHIFT, &[0x1B]) {
        "opens Task Manager"
    } else if with(Mods::CTRL_ALT, &[0x2E]) {
        "opens the security screen"
    } else {
        return None;
    };
    Some(use_)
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
    /// [`key_name`] knows, or that key alone. `None` for anything else.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let (mods, key) = match text.trim().rsplit_once('+') {
            Some((mods, key)) => (Mods::parse(mods)?, key),
            None => (Mods::NONE, text),
        };
        Some(Shortcut {
            mods,
            vk: key_from_name(key)?,
        })
    }

    /// Whether Windows' hotkeys can hold it (`RegisterHotKey`): not a
    /// mouse button, nor a modifier pressed on its own.
    pub fn is_hotkey(self) -> bool {
        !matches!(self.vk, MOUSE_4 | MOUSE_5 | 0x5B | 0x5C | 0xA0..=0xA5)
    }

    /// A key that types (a letter, a digit, a sign, Space, Enter, Tab,
    /// Backspace) with nothing or only Shift: held for VANTA, no program
    /// gets it.
    pub fn types(self) -> bool {
        let typing = matches!(
            self.vk,
            0x08 | 0x09 | 0x0D | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2
        );
        typing && !self.mods.ctrl && !self.mods.alt && !self.mods.win
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = key_name(self.vk).unwrap_or_else(|| format!("VK 0x{:02X}", self.vk));
        if self.mods.is_empty() {
            f.write_str(&key)
        } else {
            write!(f, "{}+{key}", self.mods)
        }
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
    /// Held: the microphone is on only as long as it is, or off (`06` M6). Off
    /// unless chosen, as is the next, which has apps hear the microphone as
    /// it comes, or processed again.
    HoldToTalk,
    HoldToMute,
    MicrophoneRaw,
    /// The tray menu's actions, off unless chosen (#594).
    ControlCenter,
    Settings,
    Status,
    Recording,
    OverlayLock,
    /// The capture panel (Alt+X), and what was captured (Alt+Z).
    CapturePanel,
    Gallery,
    /// Saves the instant replay (Alt+F10).
    SaveReplay,
    /// Saves the last 30 seconds, minute or five minutes of it; off unless
    /// chosen, as are the next two.
    SaveHalfMinute,
    SaveMinute,
    SaveFiveMinutes,
    /// Takes the PC's sound, or the user's voice, out of the videos, or
    /// back in.
    MutePc,
    MuteVoice,
    /// Starts or stops a video recording (Alt+F9).
    RecordVideo,
    /// Pauses the recording that runs or has it go on; marks a moment of it.
    /// Off unless chosen.
    HoldRecording,
    MarkRecording,
    /// Takes a screenshot (Alt+F1); of a part of the screen that is drawn,
    /// and of the window in front: off unless chosen.
    Screenshot,
    ScreenshotPart,
    ScreenshotWindow,
    /// Keeps the window in front on top of the others (Ctrl+Alt+T).
    PinOnTop,
    /// Opens the panel of small tools (Alt+W); taken only while the panel
    /// is switched on.
    Widgets,
    /// Opens or closes the island's panel (Alt+I; `04` S4), the new app's.
    Island,
}

/// Every action: no two take the same chord.
pub const ALL_ACTIONS: [Action; 27] = [
    Action::Overlay,
    Action::Microphone,
    Action::HoldToTalk,
    Action::HoldToMute,
    Action::MicrophoneRaw,
    Action::ControlCenter,
    Action::Settings,
    Action::Status,
    Action::Recording,
    Action::OverlayLock,
    Action::CapturePanel,
    Action::Gallery,
    Action::SaveReplay,
    Action::SaveHalfMinute,
    Action::SaveMinute,
    Action::SaveFiveMinutes,
    Action::RecordVideo,
    Action::HoldRecording,
    Action::MarkRecording,
    Action::MutePc,
    Action::MuteVoice,
    Action::Screenshot,
    Action::ScreenshotPart,
    Action::ScreenshotWindow,
    Action::PinOnTop,
    Action::Widgets,
    Action::Island,
];

/// Every global shortcut: a chord per action, `None` = off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shortcuts {
    pub overlay: Option<Shortcut>,
    pub microphone: Option<Shortcut>,
    pub hold_to_talk: Option<Shortcut>,
    pub hold_to_mute: Option<Shortcut>,
    pub microphone_raw: Option<Shortcut>,
    pub control_center: Option<Shortcut>,
    pub settings: Option<Shortcut>,
    pub status: Option<Shortcut>,
    pub recording: Option<Shortcut>,
    pub overlay_lock: Option<Shortcut>,
    pub capture_panel: Option<Shortcut>,
    pub gallery: Option<Shortcut>,
    pub save_replay: Option<Shortcut>,
    pub save_half_minute: Option<Shortcut>,
    pub save_minute: Option<Shortcut>,
    pub save_five_minutes: Option<Shortcut>,
    pub record_video: Option<Shortcut>,
    pub hold_recording: Option<Shortcut>,
    pub mark_recording: Option<Shortcut>,
    pub mute_pc: Option<Shortcut>,
    pub mute_voice: Option<Shortcut>,
    pub screenshot: Option<Shortcut>,
    pub screenshot_part: Option<Shortcut>,
    pub screenshot_window: Option<Shortcut>,
    pub pin_on_top: Option<Shortcut>,
    pub widgets: Option<Shortcut>,
    pub island: Option<Shortcut>,
}

impl Default for Shortcuts {
    /// The overlay's and the microphone's chords, and the capture keys. The tray
    /// actions added in #594 are off: a chord of ours could take one another
    /// program uses, and these are wanted by fewer people.
    fn default() -> Self {
        Self {
            overlay: Some(Shortcut::new(Mods::ALT, 0x45)),
            microphone: Some(Shortcut::new(Mods::CTRL_ALT, 0x4D)),
            hold_to_talk: None,
            hold_to_mute: None,
            microphone_raw: None,
            control_center: None,
            settings: None,
            status: None,
            recording: None,
            overlay_lock: None,
            // The capture keys games already know from NVIDIA's overlay.
            capture_panel: Some(Shortcut::new(Mods::ALT, 0x58)),
            gallery: Some(Shortcut::new(Mods::ALT, 0x5A)),
            save_replay: Some(Shortcut::new(Mods::ALT, 0x79)),
            save_half_minute: None,
            save_minute: None,
            save_five_minutes: None,
            record_video: Some(Shortcut::new(Mods::ALT, 0x78)),
            hold_recording: None,
            mark_recording: None,
            mute_pc: None,
            mute_voice: None,
            screenshot: Some(Shortcut::new(Mods::ALT, 0x70)),
            screenshot_part: None,
            screenshot_window: None,
            pin_on_top: Some(Shortcut::new(Mods::CTRL_ALT, 0x54)),
            widgets: Some(Shortcut::new(Mods::ALT, 0x57)),
            // The island's initial, as Alt+W is the widgets'.
            island: Some(Shortcut::new(Mods::ALT, 0x49)),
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
            hold_to_talk: chord("holdToTalk", defaults.hold_to_talk),
            hold_to_mute: chord("holdToMute", defaults.hold_to_mute),
            microphone_raw: chord("microphoneRaw", defaults.microphone_raw),
            control_center: chord("controlCenter", defaults.control_center),
            settings: chord("settings", defaults.settings),
            status: chord("status", defaults.status),
            recording: chord("recording", defaults.recording),
            overlay_lock: chord("overlayLock", defaults.overlay_lock),
            capture_panel: chord("capturePanel", defaults.capture_panel),
            gallery: chord("gallery", defaults.gallery),
            save_replay: chord("saveReplay", defaults.save_replay),
            save_half_minute: chord("saveHalfMinute", defaults.save_half_minute),
            save_minute: chord("saveMinute", defaults.save_minute),
            save_five_minutes: chord("saveFiveMinutes", defaults.save_five_minutes),
            record_video: chord("recordVideo", defaults.record_video),
            hold_recording: chord("holdRecording", defaults.hold_recording),
            mark_recording: chord("markRecording", defaults.mark_recording),
            mute_pc: chord("mutePc", defaults.mute_pc),
            mute_voice: chord("muteVoice", defaults.mute_voice),
            screenshot: chord("screenshot", defaults.screenshot),
            screenshot_part: chord("screenshotPart", defaults.screenshot_part),
            screenshot_window: chord("screenshotWindow", defaults.screenshot_window),
            pin_on_top: chord("pinOnTop", defaults.pin_on_top),
            widgets: chord("widgets", defaults.widgets),
            island: chord("island", defaults.island),
        })
    }
}

impl Shortcuts {
    /// The action's chord.
    pub fn get(&self, action: Action) -> Option<Shortcut> {
        match action {
            Action::Overlay => self.overlay,
            Action::Microphone => self.microphone,
            Action::HoldToTalk => self.hold_to_talk,
            Action::HoldToMute => self.hold_to_mute,
            Action::MicrophoneRaw => self.microphone_raw,
            Action::ControlCenter => self.control_center,
            Action::Settings => self.settings,
            Action::Status => self.status,
            Action::Recording => self.recording,
            Action::OverlayLock => self.overlay_lock,
            Action::CapturePanel => self.capture_panel,
            Action::Gallery => self.gallery,
            Action::SaveReplay => self.save_replay,
            Action::SaveHalfMinute => self.save_half_minute,
            Action::SaveMinute => self.save_minute,
            Action::SaveFiveMinutes => self.save_five_minutes,
            Action::RecordVideo => self.record_video,
            Action::HoldRecording => self.hold_recording,
            Action::MarkRecording => self.mark_recording,
            Action::MutePc => self.mute_pc,
            Action::MuteVoice => self.mute_voice,
            Action::Screenshot => self.screenshot,
            Action::ScreenshotPart => self.screenshot_part,
            Action::ScreenshotWindow => self.screenshot_window,
            Action::PinOnTop => self.pin_on_top,
            Action::Widgets => self.widgets,
            Action::Island => self.island,
        }
    }

    /// Sets the action's chord.
    pub fn set(&mut self, action: Action, chord: Option<Shortcut>) {
        match action {
            Action::Overlay => self.overlay = chord,
            Action::Microphone => self.microphone = chord,
            Action::HoldToTalk => self.hold_to_talk = chord,
            Action::HoldToMute => self.hold_to_mute = chord,
            Action::MicrophoneRaw => self.microphone_raw = chord,
            Action::ControlCenter => self.control_center = chord,
            Action::Settings => self.settings = chord,
            Action::Status => self.status = chord,
            Action::Recording => self.recording = chord,
            Action::OverlayLock => self.overlay_lock = chord,
            Action::CapturePanel => self.capture_panel = chord,
            Action::Gallery => self.gallery = chord,
            Action::SaveReplay => self.save_replay = chord,
            Action::SaveHalfMinute => self.save_half_minute = chord,
            Action::SaveMinute => self.save_minute = chord,
            Action::SaveFiveMinutes => self.save_five_minutes = chord,
            Action::RecordVideo => self.record_video = chord,
            Action::HoldRecording => self.hold_recording = chord,
            Action::MarkRecording => self.mark_recording = chord,
            Action::MutePc => self.mute_pc = chord,
            Action::MuteVoice => self.mute_voice = chord,
            Action::Screenshot => self.screenshot = chord,
            Action::ScreenshotPart => self.screenshot_part = chord,
            Action::ScreenshotWindow => self.screenshot_window = chord,
            Action::PinOnTop => self.pin_on_top = chord,
            Action::Widgets => self.widgets = chord,
            Action::Island => self.island = chord,
        }
    }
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
            "Ctrl+",
            "+O",
            "Ctrl+Alt+F25",
            "Hyper+O",
            "Ctrl+Alt+Ö",
            "Ctrl+Alt+Escape",
            "VK 0x00",
            "VK 0x11",
            "VK 0x100",
        ] {
            assert_eq!(Shortcut::parse(text), None, "{text}");
        }
    }

    #[test]
    fn any_key_with_any_modifiers_reads_back_as_it_was_written() {
        for text in [
            "O",
            "F13",
            "F24",
            "Win+O",
            "Win+Ctrl+Alt+Shift+F12",
            "Num 1",
            "Ctrl+Num Add",
            "Mouse 4",
            "Alt+Mouse 5",
            "Right Ctrl",
            "Left Win",
            "Volume Up",
            "Play Pause",
            "Win+Browser Back",
            "Esc",
            "Ctrl+Alt+Esc",
            "VK 0xBA",
            "Shift+VK 0xDE",
        ] {
            let chord = Shortcut::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(chord.to_string(), text);
        }
        // Windows' order, whatever the order written.
        assert_eq!(
            Shortcut::parse("shift+win+ctrl+o").unwrap().to_string(),
            "Win+Ctrl+Shift+O"
        );
        let x = Shortcut::parse("Mouse 4").unwrap();
        assert_eq!((x.vk, x.mods), (MOUSE_4, Mods::NONE));
        assert_eq!(Shortcut::parse("Win+O").unwrap().mods, Mods::WIN);
        // A key named by its code is read as its name.
        assert_eq!(Shortcut::parse("VK 0x60").unwrap().to_string(), "Num 0");
    }

    #[test]
    fn windows_hotkeys_hold_keys_but_not_buttons_nor_a_modifier_alone() {
        for text in ["Alt+E", "F13", "Volume Up", "Win+Num 1", "Esc"] {
            assert!(Shortcut::parse(text).unwrap().is_hotkey(), "{text}");
        }
        for text in [
            "Mouse 4",
            "Ctrl+Mouse 5",
            "Right Ctrl",
            "Left Win",
            "Left Alt",
        ] {
            assert!(!Shortcut::parse(text).unwrap().is_hotkey(), "{text}");
        }
    }

    #[test]
    fn a_key_that_types_is_told_from_one_that_does_not() {
        for text in ["A", "Shift+A", "Space", "Num 5", "VK 0xBA", "Enter"] {
            assert!(Shortcut::parse(text).unwrap().types(), "{text}");
        }
        for text in [
            "Ctrl+A",
            "Alt+A",
            "Win+A",
            "F13",
            "Volume Up",
            "Mouse 4",
            "Esc",
        ] {
            assert!(!Shortcut::parse(text).unwrap().types(), "{text}");
        }
    }

    #[test]
    fn windows_own_chords_are_named_with_what_windows_does() {
        let said = |text: &str| windows_use(Shortcut::parse(text).unwrap());
        assert_eq!(said("Win+L"), Some("locks the PC"));
        assert_eq!(said("Alt+Tab"), Some("switches between windows"));
        assert_eq!(said("Alt+F4"), Some("closes the window in front"));
        assert_eq!(said("Ctrl+Shift+Esc"), Some("opens Task Manager"));
        assert_eq!(said("Win+3"), Some("opens the taskbar's app in that place"));
        assert_eq!(said("Win+Shift+S"), Some("opens the Snipping Tool"));
        assert_eq!(said("Left Win"), Some("opens Start"));
        assert_eq!(said("Print Screen"), Some("opens the Snipping Tool"));
        for free in [
            "Alt+E",
            "Win+Ctrl+O",
            "Win+F13",
            "Ctrl+Alt+Shift+L",
            "Mouse 4",
        ] {
            assert_eq!(said(free), None, "{free}");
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
            r#"{"overlay":"Ctrl+Shift+F10","microphone":null,"holdToTalk":null,"holdToMute":null,"microphoneRaw":null,"controlCenter":null,"settings":null,"status":null,"recording":null,"overlayLock":null,"capturePanel":"Alt+X","gallery":"Alt+Z","saveReplay":"Alt+F10","saveHalfMinute":null,"saveMinute":null,"saveFiveMinutes":null,"recordVideo":"Alt+F9","holdRecording":null,"markRecording":null,"mutePc":null,"muteVoice":null,"screenshot":"Alt+F1","screenshotPart":null,"screenshotWindow":null,"pinOnTop":"Ctrl+Alt+T","widgets":"Alt+W","island":"Alt+I"}"#
        );
        assert_eq!(serde_json::from_str::<Shortcuts>(&json).unwrap(), s);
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
            Action::SaveHalfMinute,
            Action::SaveMinute,
            Action::SaveFiveMinutes,
            Action::MutePc,
            Action::MuteVoice,
        ] {
            assert_eq!(d.get(action), None, "{action:?}");
        }
        let older: Shortcuts =
            serde_json::from_str(r#"{"overlay":"Alt+E","microphone":"Ctrl+Alt+M"}"#).unwrap();
        assert_eq!(older, d);
    }

    /// The island's chord is
    /// Alt+I, and no other action's.
    #[test]
    fn the_island_s_chord_is_its_own() {
        let s = Shortcuts::default();
        let alt_i = Shortcut::parse("Alt+I").unwrap();
        assert_eq!(s.get(Action::Island), Some(alt_i));
        // No other action has it at the start.
        for a in ALL_ACTIONS.into_iter().filter(|a| *a != Action::Island) {
            assert_ne!(s.get(a), Some(alt_i), "{a:?}");
        }
    }

    #[test]
    fn the_capture_keys_are_nvidias() {
        let d = Shortcuts::default();
        let label = |a| d.get(a).map(|c: Shortcut| c.to_string());
        assert_eq!(label(Action::CapturePanel).as_deref(), Some("Alt+X"));
        assert_eq!(label(Action::SaveReplay).as_deref(), Some("Alt+F10"));
        assert_eq!(label(Action::RecordVideo).as_deref(), Some("Alt+F9"));
        assert_eq!(label(Action::Screenshot).as_deref(), Some("Alt+F1"));
    }

    #[test]
    fn a_file_with_removed_shortcuts_still_reads() {
        // Keys of shortcuts that no longer exist are ignored.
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
    }

    #[test]
    fn a_tray_action_is_stored_like_the_others() {
        let mut s = Shortcuts::default();
        let chord = Shortcut::parse("Ctrl+Shift+L").unwrap();
        s.set(Action::Status, Some(chord));
        assert_eq!(s.status, Some(chord));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""status":"Ctrl+Shift+L""#), "{json}");
        assert_eq!(serde_json::from_str::<Shortcuts>(&json).unwrap(), s);
    }
}
