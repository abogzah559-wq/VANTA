//! What the Shortcuts page sets (`07` P5): the actions it shows, what a new
//! shortcut for one of them means, keeping it, and holding every shortcut
//! again as the settings now say.
//!
//! A shortcut is refused when it is VANTA's restore key or one Windows
//! keeps for itself, and when another program holds it (the one before
//! stays); one another of VANTA's actions has waits for Swap or Replace.
//!
//! `#![allow(unsafe_code)]`: a key's character is asked of the keyboard's
//! layout.
#![allow(unsafe_code)]

use std::sync::Mutex;

use vanta_core::shortcut::{windows_use, Action, Mods, Shortcut, Shortcuts, PANIC};
use vanta_ui::icon::Icon;
use vanta_ui::widgets::hotkey::{Cap, Hotkey, MOUSE_4, MOUSE_5};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use windows::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_CHAR};

use crate::i18n::{tr, trf};

/// The number VANTA's settings window's shortcut is held with.
pub const SETTINGS: i32 = 4;

/// The actions the page shows: those VANTA runs now.
pub const SHOWN: [Action; 23] = [
    Action::Overlay,
    Action::Island,
    Action::Widgets,
    Action::Settings,
    Action::PinOnTop,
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
    Action::Microphone,
    Action::HoldToTalk,
    Action::HoldToMute,
    Action::MicrophoneRaw,
];

/// The number `action`'s shortcut is held with, for one VANTA runs.
pub fn id(action: Action) -> Option<i32> {
    match action {
        Action::Overlay => Some(super::overlay::SHORTCUT),
        Action::Island => Some(super::island::SHORTCUT),
        Action::Widgets => Some(super::widgets_panel::SHORTCUT),
        Action::Settings => Some(SETTINGS),
        Action::PinOnTop => Some(super::extras::SHORTCUT),
        _ => super::microphone_mute::key_of(action).or_else(|| super::capture_host::key_of(action)),
    }
}

/// An action's name, as the page writes it (English; `tr` gives it).
pub fn title(action: Action) -> &'static str {
    match action {
        Action::Overlay => "Show or hide the overlay",
        Action::Microphone => "Mute the microphone",
        Action::HoldToTalk => "Push to talk",
        Action::HoldToMute => "Push to mute",
        Action::MicrophoneRaw => "Microphone processing on or off",
        Action::ControlCenter => "Open VANTA",
        Action::Settings => "Open VANTA's settings",
        Action::Status => "Open Status",
        Action::Recording => "Start or stop logging",
        Action::OverlayLock => "Lock or unlock the overlay",
        Action::CapturePanel => "Open the capture panel",
        Action::Gallery => "Open the gallery",
        Action::SaveReplay => "Save the replay",
        Action::SaveHalfMinute => "Save the last 30 seconds",
        Action::SaveMinute => "Save the last minute",
        Action::SaveFiveMinutes => "Save the last 5 minutes",
        Action::RecordVideo => "Start or stop recording",
        Action::HoldRecording => "Pause the recording",
        Action::MarkRecording => "Mark this moment",
        Action::MutePc => "Mute the PC in videos",
        Action::MuteVoice => "Mute your voice in videos",
        Action::Screenshot => "Take a screenshot",
        Action::ScreenshotPart => "Screenshot of a part",
        Action::ScreenshotWindow => "Screenshot of a window",
        Action::PinOnTop => "Keep a window on top",
        Action::Widgets => "Open the widgets panel",
        Action::Island => "Open or close the island",
    }
}

/// A cap's name, as keyboards print it where they print one.
pub fn cap_name(cap: Cap) -> String {
    match cap {
        Cap::Win => tr("Win").to_owned(),
        Cap::Ctrl => tr("Ctrl").to_owned(),
        Cap::Alt => tr("Alt").to_owned(),
        Cap::Shift => tr("Shift").to_owned(),
        Cap::Key(vk) => key_name(vk),
    }
}

/// A key's name, by its virtual-key code.
pub fn key_name(vk: u16) -> String {
    let named = match vk {
        MOUSE_4 => tr("Mouse 4"),
        MOUSE_5 => tr("Mouse 5"),
        0x08 => tr("Backspace"),
        0x09 => tr("Tab"),
        0x0D => tr("Enter"),
        0x10 => tr("Shift"),
        0x11 => tr("Ctrl"),
        0x12 => tr("Alt"),
        0x13 => tr("Pause Break"),
        0x14 => tr("Caps Lock"),
        0x1B => tr("Esc"),
        0x20 => tr("Space"),
        0x21 => tr("PgUp"),
        0x22 => tr("PgDn"),
        0x23 => tr("End"),
        0x24 => tr("Home"),
        // The arrows point the way their keys do, in any language.
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x2C => tr("PrtSc"),
        0x2D => tr("Ins"),
        0x2E => tr("Del"),
        0x5B => tr("Left Win"),
        0x5C => tr("Right Win"),
        0x5D => tr("Menu"),
        0x90 => tr("Num Lock"),
        0x91 => tr("Scroll Lock"),
        0xA0 => tr("Left Shift"),
        0xA1 => tr("Right Shift"),
        0xA2 => tr("Left Ctrl"),
        0xA3 => tr("Right Ctrl"),
        0xA4 => tr("Left Alt"),
        0xA5 => tr("Right Alt"),
        0xA6 => tr("Browser back"),
        0xA7 => tr("Browser forward"),
        0xA8 => tr("Browser refresh"),
        0xA9 => tr("Browser stop"),
        0xAA => tr("Browser search"),
        0xAB => tr("Favourites"),
        0xAC => tr("Browser home"),
        0xAD => tr("Mute"),
        0xAE => tr("Volume down"),
        0xAF => tr("Volume up"),
        0xB0 => tr("Next track"),
        0xB1 => tr("Previous track"),
        0xB2 => tr("Stop"),
        0xB3 => tr("Play/Pause"),
        0xB4 => tr("Mail"),
        0xB5 => tr("Media"),
        0xB6 => tr("App 1"),
        0xB7 => tr("App 2"),
        _ => "",
    };
    if !named.is_empty() {
        return named.to_owned();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        // The numeric keypad's.
        0x60..=0x69 => trf("Num {}", &[&(vk - 0x60)]),
        0x6A => trf("Num {}", &[&"*"]),
        0x6B => trf("Num {}", &[&"+"]),
        0x6D => trf("Num {}", &[&"-"]),
        0x6E => trf("Num {}", &[&"."]),
        0x6F => trf("Num {}", &[&"/"]),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => {
            // A key that types a character: the one it types on this
            // keyboard layout (dead keys have the top bit set).
            // SAFETY: maps a virtual-key code; no memory is passed.
            let typed = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
            match char::from_u32(typed).filter(|c| !c.is_control() && *c != '\0') {
                Some(c) => c.to_uppercase().collect(),
                None => trf("Key {}", &[&vk]),
            }
        }
    }
}

/// A shortcut as a hotkey field shows it.
pub fn to_field(chord: Shortcut) -> Hotkey {
    Hotkey {
        win: chord.mods.win,
        ctrl: chord.mods.ctrl,
        alt: chord.mods.alt,
        shift: chord.mods.shift,
        key: u16::try_from(chord.vk).unwrap_or(0),
    }
}

/// What a hotkey field took, as a shortcut.
pub fn from_field(hotkey: Hotkey) -> Shortcut {
    Shortcut::new(
        Mods {
            ctrl: hotkey.ctrl,
            alt: hotkey.alt,
            shift: hotkey.shift,
            win: hotkey.win,
        },
        u32::from(hotkey.key),
    )
}

/// `chord`'s caps' names, in order (the cheat sheet's, the printed one's).
pub fn caps(chord: Shortcut) -> Vec<String> {
    to_field(chord).caps().into_iter().map(cap_name).collect()
}

/// What a new shortcut for an action means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is the action's already.
    Same,
    /// VANTA's restore key, which is fixed.
    Restore,
    /// Windows keeps it for itself: what Windows does with it.
    Windows(&'static str),
    /// Another of VANTA's actions has it: swap or replace.
    Taken(Action),
    /// Another program holds it.
    Held,
    /// It can be the action's, with a caution or none.
    Free(Option<Caution>),
}

/// What to know about a shortcut that is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caution {
    /// With a Windows key: Windows may take it first.
    Win,
    /// A key that types: no program gets it while VANTA holds it.
    Types,
}

/// The caution for `chord`, if any.
pub fn caution(chord: Shortcut) -> Option<Caution> {
    if chord.mods.win || matches!(chord.vk, 0x5B | 0x5C) {
        Some(Caution::Win)
    } else if chord.types() {
        Some(Caution::Types)
    } else {
        None
    }
}

/// What `chord` means for `action`, `now` being the shortcuts.
pub fn judge(now: &Shortcuts, action: Action, chord: Shortcut) -> Verdict {
    if now.get(action) == Some(chord) {
        return Verdict::Same;
    }
    if chord == PANIC {
        return Verdict::Restore;
    }
    if let Some(what) = windows_use(chord) {
        return Verdict::Windows(what);
    }
    // Only what the page shows: keys left in the settings of something
    // VANTA has no more are nobody's.
    if let Some(other) = SHOWN
        .into_iter()
        .find(|&a| a != action && now.get(a) == Some(chord))
    {
        return Verdict::Taken(other);
    }
    if !free(chord) {
        return Verdict::Held;
    }
    Verdict::Free(caution(chord))
}

/// A stand-in for Windows' hotkeys (tests): the shortcuts other programs
/// hold, the actions whose shortcut Windows refused, and what was held.
#[derive(Debug, Default)]
pub struct Fake {
    pub taken: Vec<Shortcut>,
    pub refused: Vec<Action>,
    pub log: Vec<String>,
}

static FAKE: Mutex<Option<Fake>> = Mutex::new(None);

/// Puts the stand-in in Windows' place (none: Windows again).
pub fn use_fake(fake: Option<Fake>) {
    *FAKE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = fake;
}

/// `f` on the stand-in, when there is one.
pub fn with_fake<T>(f: impl FnOnce(&mut Fake) -> T) -> Option<T> {
    FAKE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_mut()
        .map(f)
}

/// Whether VANTA could hold `chord`: no other program holds it.
fn free(chord: Shortcut) -> bool {
    if let Some(free) = with_fake(|f| !f.taken.contains(&chord)) {
        return free;
    }
    super::App::running().is_none_or(|app| app.free(chord))
}

/// Whether Windows refused `action`'s shortcut when VANTA last held it
/// (another program holds it).
pub fn refused(action: Action) -> bool {
    if let Some(refused) = with_fake(|f| f.refused.contains(&action)) {
        return refused;
    }
    let Some(id) = id(action) else {
        return false;
    };
    super::App::running().is_some_and(|app| app.refused(id))
}

/// Tries those again that another program held: it may have ended.
pub(super) fn try_again() {
    let s = now();
    for action in SHOWN.into_iter().filter(|a| refused(*a)) {
        let freed = with_fake(|f| {
            let free = s.get(action).is_none_or(|c| !f.taken.contains(&c));
            if free {
                f.refused.retain(|a| *a != action);
            }
        });
        if freed.is_none() {
            if let (Some(app), Some(id)) = (super::App::running(), id(action)) {
                app.hold(id, s.get(action));
            }
        }
    }
}

/// Those of `s` that another program holds, as [`refused`] says.
fn held(s: &Shortcuts) -> Vec<(Action, Shortcut)> {
    let refused = SHOWN.into_iter().filter(|a| refused(*a));
    refused.filter_map(|a| Some((a, s.get(a)?))).collect()
}

/// What to say of the shortcuts another program holds, when there is one
/// the user was not told of (`told`): the first of them, and the toast. It
/// has a button that opens its page.
pub fn message(held: &[(Action, Shortcut)], told: &[String]) -> Option<(Action, Message)> {
    let (action, chord) = held.iter().find(|(_, c)| !told.contains(&c.to_string()))?;
    let (title, line) = if held.len() == 1 {
        let chord = caps(*chord).join("+");
        (
            tr("A shortcut doesn't work"),
            trf("Another program has {}.", &[&chord]),
        )
    } else {
        (
            tr("Some shortcuts don't work"),
            trf("Another program has {} of them.", &[&held.len()]),
        )
    };
    let message = Message::new(Icon::Keyboard, title, line).tone(Tone::Warn);
    Some((*action, message.action(tr("Open"))))
}

/// VANTA has started and holds its shortcuts: says once which of them it
/// could not have.
pub(super) fn tell(app: &std::rc::Rc<super::App>) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    let held = held(&s.shortcuts);
    for (action, chord) in &held {
        crate::log::info(&format!("{chord} ({action:?}) is held by another program"));
    }
    let said = message(&held, &s.shortcuts_told);
    // One that is free again is told of again, once it is held.
    let now: Vec<String> = held.iter().map(|(_, c)| c.to_string()).collect();
    if now != s.shortcuts_told {
        s.shortcuts_told = now;
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            crate::log::error("the shortcuts told of", &e);
        }
    }
    let Some((action, message)) = said else {
        return;
    };
    let shows = || {
        let show = move || {
            let shown = super::App::running().map(|a| a.show_option(title(action), "Shortcuts"));
            if let Some(Err(e)) = shown {
                crate::log::error("shortcuts", &e);
            }
        };
        super::toasts::show_with(&app.for_a_window()?, message, show)
    };
    if let Err(e) = shows() {
        crate::log::error("shortcuts", &e);
    }
}

/// The shortcuts as the settings have them.
pub fn now() -> Shortcuts {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d).shortcuts)
        .unwrap_or_default()
}

/// Keeps `shortcuts` and holds them again.
fn keep(shortcuts: Shortcuts) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.shortcuts = shortcuts;
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("shortcuts", &e);
    }
    hold_all();
    // The pages that say a key of these.
    super::overlay_page::shown_again();
    super::island_page::shown_again();
    super::aesthetics_widgets::shown_again();
    super::capture_page::shown_again();
    super::conflicts::changed();
}

/// `action`'s shortcut is now `chord` (none: off). For a `chord` judged
/// [`Verdict::Free`].
pub fn set(action: Action, chord: Option<Shortcut>) {
    let mut s = now();
    s.set(action, chord);
    keep(s);
}

/// `action` takes `chord` from `other`, which takes `action`'s.
pub fn swap(action: Action, chord: Shortcut, other: Action) {
    let mut s = now();
    s.set(other, s.get(action));
    s.set(action, Some(chord));
    keep(s);
}

/// `action` takes `chord`; `other` is left without one.
pub fn replace(action: Action, chord: Shortcut, other: Action) {
    let mut s = now();
    s.set(other, None);
    s.set(action, Some(chord));
    keep(s);
}

/// Every action's shortcut as VANTA comes.
pub fn restore() {
    keep(Shortcuts::default());
}

/// Every shortcut VANTA runs, each with the number it is held with: none
/// where it is cleared, or what it opens is not `on`.
fn wanted(s: &Shortcuts, on: impl Fn(Action) -> bool) -> Vec<(i32, Option<Shortcut>)> {
    let all = SHOWN.into_iter();
    all.filter_map(|a| Some((id(a)?, s.get(a).filter(|_| on(a)))))
        .collect()
}

/// Holds every shortcut VANTA runs again, as the settings now say: the
/// island's and the widgets panel's only while they are on.
pub fn hold_all() {
    let s = now();
    let logged = with_fake(|f| {
        for action in SHOWN {
            let chord = s
                .get(action)
                .map_or_else(|| "none".to_owned(), |c| c.to_string());
            f.log
                .push(format!("hold {} {chord}", id(action).unwrap_or(0)));
        }
    });
    if logged.is_some() {
        return;
    }
    let Some(app) = super::App::running() else {
        return;
    };
    // All are let go of first: one that another of them had is free then.
    let wanted = wanted(&s, |action| match action {
        Action::Island => super::island::on(),
        Action::Widgets => crate::widgets::current().on,
        _ => true,
    });
    for (id, _) in &wanted {
        app.hold(*id, None);
    }
    let mut refused = false;
    for (id, chord) in wanted {
        refused |= !app.hold(id, chord);
    }
    if refused {
        crate::log::info("a shortcut is held by another program");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::shortcut::ALL_ACTIONS;

    fn chord(text: &str) -> Shortcut {
        Shortcut::parse(text).unwrap()
    }

    /// NVIDIA's overlay has five of VANTA's keys: that was said in the log.
    #[test]
    fn what_another_program_holds_is_said_once() {
        crate::i18n::set_language("en");
        let one = [(Action::RecordVideo, chord("Alt+F9"))];
        let two = [one[0], (Action::Screenshot, chord("Alt+F1"))];
        let told = |all: &[&str]| all.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        assert!(message(&[], &[]).is_none());
        let (action, m) = message(&one, &[]).unwrap();
        assert_eq!(action, Action::RecordVideo);
        assert_eq!(m.line, "Another program has Alt+F9.");
        assert!(message(&one, &told(&["Alt+F9"])).is_none());
        // Another one since.
        let (action, m) = message(&two, &told(&["Alt+F9"])).unwrap();
        assert_eq!(action, Action::Screenshot);
        assert_eq!(m.line, "Another program has 2 of them.");
        assert!(message(&two, &told(&["Alt+F1", "Alt+F9"])).is_none());
        for language in ["ar", "en"] {
            crate::i18n::set_language(language);
            for held in [&one[..], &two] {
                let (_, m) = message(held, &[]).unwrap();
                assert_eq!(super::super::toasts::cut(&m), None);
                // What it does: "Show" is a list's name in Arabic.
                let does = if language == "ar" { "فتح" } else { "Open" };
                assert_eq!(m.action.as_deref(), Some(does));
            }
        }
    }

    #[test]
    fn a_new_shortcut_is_judged_in_order() {
        let _one = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        use_fake(Some(Fake {
            taken: vec![chord("Ctrl+Alt+K")],
            ..Fake::default()
        }));
        let s = Shortcuts::default();
        let o = Action::Overlay;
        assert_eq!(judge(&s, o, chord("Alt+E")), Verdict::Same);
        assert_eq!(judge(&s, o, PANIC), Verdict::Restore);
        assert_eq!(
            judge(&s, o, chord("Win+L")),
            Verdict::Windows("locks the PC")
        );
        // The capture keys are taken though the page doesn't show them.
        assert_eq!(
            judge(&s, o, chord("Alt+X")),
            Verdict::Taken(Action::CapturePanel)
        );
        assert_eq!(judge(&s, o, chord("Ctrl+Alt+K")), Verdict::Held);
        assert_eq!(judge(&s, o, chord("F13")), Verdict::Free(None));
        assert_eq!(
            judge(&s, o, chord("Win+F13")),
            Verdict::Free(Some(Caution::Win))
        );
        assert_eq!(
            judge(&s, o, chord("Q")),
            Verdict::Free(Some(Caution::Types))
        );
        assert_eq!(judge(&s, o, chord("Right Ctrl")), Verdict::Free(None));
        use_fake(None);
    }

    /// Keys that only the settings of 0.1.0 still had were refused as taken,
    /// by something the page doesn't show.
    #[test]
    fn keys_of_what_is_gone_are_free() {
        let _one = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        use_fake(Some(Fake::default()));
        let mut s = Shortcuts::default();
        for gone in ALL_ACTIONS.into_iter().filter(|a| !SHOWN.contains(a)) {
            s.set(gone, Some(chord("Ctrl+Alt+J")));
            let now = judge(&s, Action::Overlay, chord("Ctrl+Alt+J"));
            assert_eq!(now, Verdict::Free(None), "{gone:?}");
            s.set(gone, None);
        }
        use_fake(None);
    }

    /// Those of the capture and the microphone were held at the start only:
    /// one that was changed did nothing until VANTA was started again.
    #[test]
    fn every_shortcut_shown_is_held_again() {
        let mut s = Shortcuts::default();
        s.set(Action::Screenshot, Some(chord("Ctrl+F1")));
        s.set(Action::HoldToTalk, Some(chord("F13")));
        s.set(Action::CapturePanel, None);
        let held = wanted(&s, |a| a != Action::Island);
        assert_eq!(held.len(), SHOWN.len());
        let of = |action| {
            let id = id(action).unwrap();
            held.iter().find(|h| h.0 == id).unwrap().1
        };
        assert_eq!(of(Action::Screenshot), Some(chord("Ctrl+F1")));
        assert_eq!(of(Action::HoldToTalk), Some(chord("F13")));
        assert_eq!(of(Action::CapturePanel), None);
        assert_eq!(of(Action::Island), None);
        assert_eq!(of(Action::Settings), s.settings);
    }

    #[test]
    fn keys_are_named_as_keyboards_print_them() {
        assert_eq!(key_name(0x53), "S");
        assert_eq!(key_name(0x37), "7");
        assert_eq!(key_name(0x7C), "F13");
        assert_eq!(key_name(0x87), "F24");
        assert_eq!(key_name(0x63), trf("Num {}", &[&3]));
        assert_eq!(key_name(0x25), "←");
        assert_eq!(cap_name(Cap::Key(MOUSE_5)), tr("Mouse 5"));
        assert_eq!(cap_name(Cap::Key(0xA3)), tr("Right Ctrl"));
        assert_eq!(cap_name(Cap::Key(0xB3)), tr("Play/Pause"));
        // A code no key has.
        assert_eq!(key_name(0xFF), trf("Key {}", &[&0xFF]));
    }

    #[test]
    fn a_field_and_a_shortcut_say_the_same() {
        for text in [
            "Ctrl+Alt+K",
            "Win+F13",
            "Right Ctrl",
            "Shift+Mouse 5",
            "Alt+Num 3",
        ] {
            let chord = chord(text);
            assert_eq!(from_field(to_field(chord)), chord, "{text}");
        }
        assert_eq!(
            caps(chord("Ctrl+Shift+Mouse 4")),
            [tr("Ctrl"), tr("Shift"), tr("Mouse 4")]
        );
    }

    /// The stand-in is the process's: one test at a time.
    static ONE: Mutex<()> = Mutex::new(());
}
