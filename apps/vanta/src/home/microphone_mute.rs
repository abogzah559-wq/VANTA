//! Muting the microphone from anywhere (`06` M6): its shortcuts, the tray
//! menu's switch, the red dot on the tray's icon and the overlay's sign
//! while it is muted, and a word when the user speaks and nobody hears it.
//!
//! Muted is muted at the device: Windows records silence, in every app
//! ([`vanta_shell::audio::set_mute`]), VANTA's effect or not. Push to talk
//! and push to mute wait for their key to come up on a thread of their own,
//! which is there only while it is held.
//!
//! That the user speaks is heard by the effect, before Windows makes it
//! silent, and only while some app listens to the microphone; where the
//! device itself is silent there is nothing to hear, and nothing is said.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta_audio::chain::{Levels, Stage};
use vanta_core::shortcut::{Action, Shortcut};
use vanta_ui::icon::Icon;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use vanta_ui::Ui;
use windows::core::Result;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use super::microphone_page::{self as page, Following};
use super::overlay;
use crate::i18n::tr;
use crate::microphone::desk::Look;
use crate::microphone::ear::Ear;

const MUTE: i32 = 30;
const TALK: i32 = 31;
const HUSH: i32 = 32;
const RAW: i32 = 33;

/// The shortcuts, each with the number it is held with.
pub const KEYS: [(Action, i32); 4] = [
    (Action::Microphone, MUTE),
    (Action::HoldToTalk, TALK),
    (Action::HoldToMute, HUSH),
    (Action::MicrophoneRaw, RAW),
];

/// How often it is looked whether a key that is held came up.
const HELD_LOOK: Duration = Duration::from_millis(15);
/// So long at most is it waited for Windows to say whether the microphone
/// is muted.
const ANSWERS: Duration = Duration::from_millis(500);
/// How often it is listened whether the user speaks while muted, and for
/// how long they do before it is said.
const LISTENS: Duration = Duration::from_millis(250);
const SPEAKS_FOR: f32 = 2.0;
/// So sure that it is a voice, and so loud, decibels.
const VOICE: f32 = 0.6;
const LOUD: f32 = -50.0;

/// Whether the microphone is muted, for threads: 0, it is not known.
static MUTED: AtomicU8 = AtomicU8::new(0);
/// A key is held to talk or to mute.
static HELD: AtomicBool = AtomicBool::new(false);
/// The user speaks while muted: to be said on the app's thread.
static SPEAKS: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct State {
    /// Windows' default microphone is followed: from the effect on, or from
    /// the first shortcut on.
    following: Option<Following>,
    /// Windows' default one, while it is followed.
    default: Option<String>,
    muted: Option<bool>,
    /// Ends the thread that listens.
    listens: Option<Arc<AtomicBool>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The number `action`'s shortcut is held with, for one of these.
pub fn key_of(action: Action) -> Option<i32> {
    KEYS.iter().find(|k| k.0 == action).map(|k| k.1)
}

/// Whether shortcut `id` lasts as long as it is held: a modifier alone
/// counts for it as it goes down.
pub fn lasts(id: i32) -> bool {
    matches!(id, TALK | HUSH)
}

/// Whether the microphone is muted; none: it is not followed.
pub fn muted() -> Option<bool> {
    state(|s| s.muted)
}

/// The effect is on, or a shortcut was used: from now on Windows' default
/// microphone is followed.
pub fn follow() {
    if state(|s| s.following.is_some()) {
        listen();
        return;
    }
    let following = page::follow_muted(|default, muted| {
        MUTED.store(1 + u8::from(muted), Ordering::Release);
        move || told_of(default, muted)
    });
    state(|s| s.following = following);
}

/// Windows' default microphone is `default` now, and muted or not.
fn told_of(default: Option<String>, muted: bool) {
    let same = state(|s| {
        let same = s.default == default;
        s.default = default;
        same
    });
    told(muted);
    // Another one may be the one the effect is on, muted as before.
    if !same {
        listen();
    }
}

/// The island follows the sound too, and says what it sees.
pub fn told(muted: bool) {
    if state(|s| s.muted.replace(muted)) == Some(muted) {
        return;
    }
    show(muted);
    listen();
}

/// The island is gone: without it only [`follow`]ing knows.
pub fn island_gone() {
    if state(|s| s.following.is_some()) {
        return;
    }
    if state(|s| s.muted.take()) == Some(true) {
        show(false);
    }
}

fn show(muted: bool) {
    overlay::set_mic_muted(muted);
    if let Some(app) = super::App::running() {
        app.set_mic_badge(muted);
        if let Some(menu) = app.menu() {
            menu.set_muted(muted);
        }
    }
}

/// Mutes the microphone, or no longer; none: turns it over.
pub fn mute(to: Option<bool>) {
    follow();
    page::mute(to);
}

/// The shortcut `id` was pressed; false for one that is not of these.
pub fn shortcut(id: i32) -> bool {
    match id {
        MUTE => mute(None),
        RAW => page::turn_raw(),
        TALK | HUSH => {
            let action = if id == TALK {
                Action::HoldToTalk
            } else {
                Action::HoldToMute
            };
            if let Some(chord) = super::keys::now().get(action) {
                hold(chord, id == TALK);
            }
        }
        _ => return false,
    }
    true
}

/// Heard, or muted, for as long as the key is held.
fn hold(chord: Shortcut, talk: bool) {
    if HELD.swap(true, Ordering::AcqRel) {
        return;
    }
    follow();
    let mics = page::mics();
    let named = std::thread::Builder::new().name("vanta-microphone-held".into());
    let begun = named.spawn(move || {
        // Muted from the first time one talks by a key; one held to mute
        // leaves what was.
        let after = talk || was_muted(|| MUTED.load(Ordering::Acquire));
        mics.mute(Some(!talk));
        while down(chord.vk) {
            std::thread::sleep(HELD_LOOK);
        }
        mics.mute(Some(after));
        HELD.store(false, Ordering::Release);
    });
    if let Err(e) = begun {
        HELD.store(false, Ordering::Release);
        crate::log::error("microphone", &e);
    }
}

/// Whether the microphone is muted, by what [`MUTED`] has: the first time
/// a key is held Windows was asked just now. It stays muted when that is
/// never known: nobody is heard who did not ask to be.
fn was_muted(now: impl Fn() -> u8) -> bool {
    let begun = Instant::now();
    loop {
        match now() {
            0 if begun.elapsed() < ANSWERS => std::thread::sleep(HELD_LOOK),
            0 => return true,
            known => return known == 2,
        }
    }
}

fn down(vk: u32) -> bool {
    // SAFETY: a plain read of a key's state.
    let state = unsafe { GetAsyncKeyState(i32::try_from(vk).unwrap_or(0)) };
    state < 0
}

/// Whether what was heard is the user speaking.
fn speaks(l: &Levels) -> bool {
    l.voice >= VOICE && l.peaks[Stage::In as usize] >= LOUD
}

/// For how long the user has spoken: a breath between two words takes
/// some of it back, a silence all.
#[derive(Debug, Default)]
struct Speaking(f32);

impl Speaking {
    /// `secs` more; true once it is long enough.
    fn go(&mut self, speaks: bool, secs: f32) -> bool {
        self.0 = (self.0 + if speaks { secs } else { -secs }).max(0.0);
        self.0 >= SPEAKS_FOR
    }
}

/// Whether the effect hears the microphone that is muted: Windows' default
/// one is, and the effect may be `on` another.
pub(super) fn hears(default: Option<&str>, on: Option<&str>) -> bool {
    default
        .zip(on)
        .is_some_and(|(default, on)| default.eq_ignore_ascii_case(on))
}

/// Listens whether the user speaks as long as the microphone is muted, the
/// effect on it and the setting too; no longer else.
pub(super) fn listen() {
    let (default, on) = (state(|s| s.default.clone()), page::on());
    let wanted = muted() == Some(true)
        && hears(default.as_deref(), on.as_deref())
        && super::capture_page::saved().microphone_muted_alert;
    let look = page::desk(crate::microphone::desk::Desk::look).filter(|_| wanted);
    let was = state(|s| s.listens.take());
    if let Some(stop) = was {
        stop.store(true, Ordering::Release);
    }
    let (Some(look), Some(wake)) = (look, page::wake()) else {
        return;
    };
    let stop = Arc::new(AtomicBool::new(false));
    state(|s| s.listens = Some(Arc::clone(&stop)));
    let named = std::thread::Builder::new().name("vanta-microphone-muted".into());
    let begun = named.spawn(move || {
        if hears_them(&look, &stop) {
            SPEAKS.store(true, Ordering::Release);
            wake();
        }
    });
    if let Err(e) = begun {
        crate::log::error("microphone", &e);
    }
}

/// Waits until the user has spoken long enough; false when told to stop.
/// Said once each time the microphone is muted.
fn hears_them(look: &Look, stop: &AtomicBool) -> bool {
    let (mut ear, mut speaking) = (Ear::default(), Speaking::default());
    loop {
        std::thread::sleep(LISTENS);
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let heard = look.page(|p| ear.hear(p)).flatten();
        let now = heard.is_some_and(|h| speaks(&h.levels));
        if speaking.go(now, LISTENS.as_secs_f32()) {
            return true;
        }
    }
}

/// What the thread heard, on the app's thread: said with `ui` (made only
/// then). True when a toast showed.
pub fn arrived(ui: &dyn Fn() -> Result<Rc<Ui>>) -> Result<bool> {
    if !SPEAKS.swap(false, Ordering::AcqRel) || muted() != Some(true) {
        return Ok(false);
    }
    let says = tr("You are speaking, and nobody hears you.");
    let message = Message::new(Icon::MicOff, tr("The mic is muted"), says)
        .tone(Tone::Warn)
        .action(tr("Unmute"));
    super::toasts::show_with(&ui()?, message, || mute(Some(false)))?;
    Ok(true)
}

/// Tests: nothing is followed any more.
pub fn let_go() {
    let old = state(std::mem::take);
    if let Some(stop) = &old.listens {
        stop.store(true, Ordering::Release);
    }
    MUTED.store(0, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::microphone::desk::Desk;
    use vanta_audio::link::{self, State};
    use vanta_audio::settings::Settings;

    /// The effect on the headset heard its user speak, and "Unmute" opened
    /// the desk's microphone.
    #[test]
    fn only_the_microphone_that_is_muted_is_listened_to() {
        assert!(hears(Some("{5D16}"), Some("{5d16}")));
        assert!(!hears(Some("{4ed8}"), Some("{5d16}")));
        assert!(!hears(None, Some("{5d16}")), "none is there");
        assert!(!hears(Some("{4ed8}"), None), "the effect is off");
    }

    #[test]
    fn two_seconds_of_speech_are_said_and_a_cough_is_not() {
        let mut s = Speaking::default();
        // A cough, a pause.
        for speaks in [true, true, false, false, false] {
            assert!(!s.go(speaks, 0.25));
        }
        // Words with breaths between them.
        let mut said = 0;
        for i in 0..40 {
            if s.go(i % 4 != 3, 0.25) {
                said = i;
                break;
            }
        }
        assert!((8..=20).contains(&said), "{said}");
    }

    #[test]
    fn a_fan_and_a_whisper_far_away_are_no_speech() {
        let mut l = Levels::default();
        l.peaks[Stage::In as usize] = -20.0;
        l.voice = 0.1;
        assert!(!speaks(&l), "loud, but no voice");
        l.voice = 0.9;
        assert!(speaks(&l));
        l.peaks[Stage::In as usize] = -70.0;
        assert!(!speaks(&l));
    }

    /// The effect says that somebody speaks: it is told, and once stopped it
    /// is not.
    #[test]
    fn a_voice_the_effect_hears_is_told() {
        let shared = Arc::new(link::Page::default());
        shared.begin();
        let seat = shared.sit(1, 48_000, 1).unwrap();
        let mut levels = Levels {
            voice: 0.9,
            ..Levels::default()
        };
        levels.peaks[Stage::In as usize] = -18.0;
        let desk = Desk::with(Arc::clone(&shared), &Settings::RAW).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (look, theirs) = (desk.look(), Arc::clone(&stop));
        let thread = std::thread::spawn(move || hears_them(&look, &theirs));
        let begun = std::time::Instant::now();
        while !thread.is_finished() && begun.elapsed() < Duration::from_secs(20) {
            seat.meters.write(&levels.numbers());
            seat.beat(State::Processed);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(begun.elapsed() >= Duration::from_secs_f32(SPEAKS_FOR));
        assert!(thread.join().unwrap());
        let look = desk.look();
        stop.store(true, Ordering::Release);
        assert!(!hears_them(&look, &stop));
    }

    /// "Push to mute", the first time it was held, opened a microphone that
    /// was muted: that was not known yet.
    #[test]
    fn a_microphone_that_was_muted_stays_muted() {
        let looks = std::cell::Cell::new(0);
        let answers = |known: u8| {
            looks.set(0);
            was_muted(|| {
                looks.set(looks.get() + 1);
                if looks.get() > 2 {
                    known
                } else {
                    0
                }
            })
        };
        assert!(answers(2));
        assert!(!answers(1));
        assert!(was_muted(|| 0), "never known");
    }

    #[test]
    fn each_shortcut_has_a_number_of_its_own() {
        for (i, (action, id)) in KEYS.iter().enumerate() {
            assert_eq!(key_of(*action), Some(*id));
            assert!(KEYS[..i].iter().all(|k| k.1 != *id));
            assert!(super::super::capture_host::KEYS.iter().all(|k| k.1 != *id));
        }
    }
}
