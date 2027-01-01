//! The Microphone page (`06` M1) in the settings window, over a stand-in
//! for the computer's microphones ([`vanta::home::microphone_page::use_fake`]):
//! nothing here touches Windows' sound. The window is off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta_audio::chain::{Levels, Stage};
use vanta_audio::link;
use vanta_audio::settings::{Profile, Settings};
use vanta_audio::wav::Wav;

use page_lab::{settle, wait, Lab, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE};
use vanta::elevated;
use vanta::file_dialog::Owner;
use vanta::home::microphone_mute;
use vanta::home::microphone_page::{self as page, Following, Mics};
use vanta::home::{microphone_page, pages, toasts};
use vanta::microphone::desk::Desk;
use vanta::microphone::places::Missing;
use vanta::microphone::sound;
use vanta_core::shortcut::Action;
use vanta_shell::audio::Device;
use vanta_ui::widgets::{Checked, Role};

const DESK: &str = "{4ed8903d-2c88-4eac-93e4-39b0bfe7475c}";
const HEAD: &str = "{5d16e8da-37a3-4657-8d52-57ffe97f4ef9}";

type Say<T> = Mutex<Option<Box<dyn Fn(T) + Send>>>;

/// Two microphones; what is asked of them is kept.
#[derive(Default)]
struct Fake {
    on: Mutex<Option<String>>,
    asked: Mutex<Vec<String>>,
    /// The next try ends so.
    fails: Mutex<Option<&'static str>>,
    missing: Say<Option<Missing>>,
    /// What the app shares with the effect.
    page: Arc<link::Page>,
    /// What is chosen when a file is asked for.
    file: Mutex<Option<PathBuf>>,
    /// Whether the effect handles the sound; none: nothing can be heard.
    proves: Mutex<Option<bool>>,
    /// Whether VANTA itself listens to it.
    listens: Arc<AtomicBool>,
    /// Told when the user no longer hears themselves.
    unheard: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

struct Listening(Arc<AtomicBool>);

impl Drop for Listening {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

fn device(guid: &str, name: &str, is_default: bool) -> Device {
    Device {
        id: format!("{{0.0.1.00000000}}.{guid}"),
        name: name.into(),
        is_default,
    }
}

impl Fake {
    fn ask(&self, what: &str) {
        self.asked.lock().unwrap().push(what.to_owned());
    }
}

impl Mics for Fake {
    fn follow(&self, say: Box<dyn Fn(Vec<Device>, bool) + Send + Sync>) -> Option<Following> {
        let all = vec![
            device(DESK, "Desk microphone", true),
            device(HEAD, "Headset", false),
        ];
        say(all, false);
        Some(Box::new(()))
    }

    fn on(&self) -> Option<String> {
        self.on.lock().unwrap().clone()
    }

    fn watch(&self, _: &str, say: Box<dyn Fn(Option<Missing>) + Send>) -> Option<Following> {
        say(None);
        *self.missing.lock().unwrap() = Some(say);
        Some(Box::new(()))
    }

    fn desk(&self, _: &str, settings: &Settings) -> Option<Desk> {
        Desk::with(self.page.clone(), settings).ok()
    }

    fn listen(&self, _: &str) -> Option<Following> {
        self.listens.store(true, Ordering::Relaxed);
        Some(Box::new(Listening(self.listens.clone())))
    }

    fn record(
        &self,
        _: &str,
        _: Duration,
        most: Duration,
        done: Box<dyn FnOnce(Option<Wav>) + Send>,
    ) -> Option<Following> {
        self.ask("record");
        done(Some(Wav {
            rate: 48_000,
            channels: 1,
            samples: vec![0.1; most.as_secs() as usize * 48_000],
        }));
        Some(Box::new(()))
    }

    fn play(&self, sound: Arc<Wav>, done: Box<dyn FnOnce(bool) + Send>) -> Option<Following> {
        let raw = sound.samples.iter().all(|s| *s == 0.1);
        self.ask(if raw { "play raw" } else { "play processed" });
        done(true);
        Some(Box::new(()))
    }

    fn monitor(&self, _: &str, done: Box<dyn FnOnce() + Send>) -> Option<Following> {
        self.ask("monitor");
        *self.unheard.lock().unwrap() = Some(done);
        Some(Box::new(()))
    }

    fn mute(&self, to: Option<bool>) {
        self.ask(&format!("mute {to:?}"));
    }

    fn save_as(&self, name: &str, _: Option<Owner>) -> Option<PathBuf> {
        self.ask(name);
        self.file.lock().unwrap().clone()
    }

    fn choose(&self, _: Option<Owner>) -> Option<PathBuf> {
        self.ask("choose");
        self.file.lock().unwrap().clone()
    }

    fn quieter(&self, guid: &str) {
        self.ask(&format!("quieter {guid}"));
    }

    fn proves(&self, _: &str) -> Option<bool> {
        self.ask("proves");
        *self.proves.lock().unwrap()
    }

    fn turn_on(&self, guid: &str) -> Result<(), String> {
        self.asked.lock().unwrap().push(guid.to_owned());
        if let Some(why) = self.fails.lock().unwrap().take() {
            return Err(why.to_owned());
        }
        *self.on.lock().unwrap() = Some(guid.to_owned());
        Ok(())
    }

    fn turn_off(&self) -> Result<(), String> {
        self.asked.lock().unwrap().push("off".into());
        *self.on.lock().unwrap() = None;
        Ok(())
    }
}

struct Page {
    lab: Lab,
    mics: Arc<Fake>,
    _only: std::sync::MutexGuard<'static, ()>,
}

impl Page {
    fn new(what: &str, on: Option<&str>, told: bool) -> Page {
        Page::with(what, on, |s| s.microphone_told = told)
    }

    fn with(
        what: &str,
        on: Option<&str>,
        change: impl FnOnce(&mut vanta_core::settings::Settings),
    ) -> Page {
        let only = common::exclusive();
        let mics = Arc::new(Fake::default());
        *mics.on.lock().unwrap() = on.map(str::to_owned);
        page::use_fake(Some(mics.clone()));
        sound::forget();
        let at = pages::index_of(page::PAGE).unwrap();
        let content = microphone_page::content();
        let lab = Lab::new(what, at, content, |s| {
            s.microphone_seen = env!("CARGO_PKG_VERSION").to_owned();
            change(s);
        });
        let p = Page {
            lab,
            mics,
            _only: only,
        };
        p.wait();
        p
    }

    fn wait(&self) {
        wait(&self.lab.ui, 250);
        settle(&self.lab.ui);
    }

    fn names(&self) -> Vec<String> {
        let all = self.lab.elements();
        all.into_iter().map(|(a, _)| a.name).collect()
    }

    fn says(&self, text: &str) -> bool {
        self.lab
            .elements()
            .iter()
            .any(|(a, _)| a.name.contains(text) || a.description.contains(text))
    }

    /// Whether the chip `name` is lit.
    fn chip(&self, name: &str) -> bool {
        self.lab.get(Role::ToggleButton, name).checked == Some(Checked::On)
    }

    fn is_on(&self) -> bool {
        self.lab.elements().iter().any(|(a, _)| {
            a.role == Role::Switch && a.name == page::SWITCH && a.checked == Some(Checked::On)
        })
    }

    /// What the effect was sent since this was asked last.
    fn sent(&self) -> Option<Settings> {
        let words = self.mics.page.seats[0].settings.take();
        words.map(|w| Settings::from_words(&w))
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.mics.asked.lock().unwrap())
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        page::use_fake(None);
        microphone_mute::let_go();
    }
}

#[test]
fn the_first_time_it_says_what_it_changes_and_waits_for_a_yes() {
    let p = Page::new("mic-first", None, false);
    assert!(!p.is_on());
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert!(
        p.says("Let VANTA work on the microphone?"),
        "{:?}",
        p.names()
    );
    assert!(p.asked().is_empty(), "nothing before the yes");
    p.lab.press(Role::Button, "Cancel", VK_RETURN);
    p.wait();
    assert!(!p.is_on() && p.asked().is_empty());
    assert!(!p.lab.stored().microphone_told);

    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    p.lab.press(Role::Button, "Turn on", VK_RETURN);
    p.wait();
    assert_eq!(p.asked(), [DESK], "Windows' default microphone");
    assert!(p.is_on() && p.lab.stored().microphone_told);

    // Off, and on again: said once is enough.
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert_eq!(p.asked(), ["off"]);
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert_eq!(p.asked(), [DESK]);
}

#[test]
fn the_effect_has_the_microphones_sound_as_long_as_it_is_on() {
    let p = Page::new("mic-sound", None, true);
    assert_eq!(p.sent(), None);
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    let chat = Profile::Chat.settings();
    assert_eq!(p.sent(), Some(chat), "what a new microphone starts with");
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert_eq!(p.sent(), Some(Settings::RAW), "off: as it comes");
}

#[test]
fn a_try_that_failed_says_why_and_leaves_it_off() {
    let p = Page::new("mic-fails", None, true);
    *p.mics.fails.lock().unwrap() = Some(elevated::AS_BEFORE);
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert_eq!(p.asked(), [DESK]);
    assert!(!p.is_on());
    assert!(p.says("didn't load VANTA's effect"), "{:?}", p.names());
    // A no to Windows' prompt is no failure.
    *p.mics.fails.lock().unwrap() = Some(elevated::DECLINED);
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert!(!p.is_on());
    assert!(!p.says("Everything is as it was"));
}

#[test]
fn windows_taking_it_away_is_said_with_a_repair() {
    let p = Page::new("mic-repair", Some(HEAD), true);
    assert!(p.is_on());
    assert!(!p.says("Repair"));
    for missing in [Missing::Off, Missing::Effect, Missing::Library] {
        let say = p.mics.missing.lock().unwrap().take().unwrap();
        say(Some(missing));
        p.wait();
        assert!(p.says("hear it raw"), "{missing:?}: {:?}", p.names());
        assert_eq!(page::now(), Some(false));
        assert_eq!(page::sign(), Some("Microphone: raw"));
        p.lab.press(Role::Button, "Repair", VK_RETURN);
        p.wait();
        assert_eq!(p.asked(), [HEAD], "the same microphone");
        assert!(p.is_on() && !p.says("Repair"));
        assert_eq!(page::sign(), Some("Microphone: through VANTA"));
    }
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert_eq!((page::now(), page::sign()), (None, None));
}

#[test]
fn a_profile_and_a_slider_are_heard_at_once_and_kept() {
    let p = Page::new("mic-profile", Some(DESK), true);
    p.sent();
    p.lab.press(Role::ToggleButton, "Streaming", VK_SPACE);
    p.wait();
    assert_eq!(p.sent(), Some(Profile::Streaming.settings()));
    assert!(p.chip("Streaming") && !p.chip("Chat"));

    // By hand it is the user's own.
    p.lab.press(Role::Slider, "Noise suppression", VK_RIGHT);
    p.wait();
    let sent = p.sent().expect("a change is heard");
    assert!(sent.strength > Profile::Streaming.settings().strength);
    assert!(p.chip("Custom") && !p.chip("Streaming"));
    assert_eq!(sound::of(DESK).sound, sent, "kept for this microphone");
    assert_eq!(sound::of(HEAD), sound::Kept::default(), "and no other");

    // The output is the microphone's own: no other profile for that.
    p.lab.press(Role::ToggleButton, "Chat", VK_SPACE);
    p.wait();
    p.lab.press(Role::Slider, "Output level", VK_LEFT);
    p.wait();
    assert_eq!(p.sent().unwrap().output, -0.5);
    assert!(p.chip("Chat"));
    // Bypassed, nothing else of it is lost.
    p.lab.press(Role::Switch, "Bypass", VK_SPACE);
    p.wait();
    let sent = p.sent().unwrap();
    assert!(!sent.on && sent.output == -0.5);
}

/// On a large screen all of it stood in one column beside an empty one.
#[test]
fn what_is_done_to_the_sound_stands_beside_how_it_is_heard() {
    use windows::Win32::Foundation::RECT;
    let p = Page::with("mic-large", Some(DESK), |s| {
        s.microphone_told = true;
        s.interface_scale = 0.8;
    });
    let (x, y) = common::offscreen();
    p.lab.s.window().set_bounds(RECT {
        left: x,
        top: y,
        right: x + 1900,
        bottom: y + 1000,
    });
    p.wait();
    let at = |role, name: &str| p.lab.rect(p.lab.get(role, name).node);
    let bypass = at(Role::Switch, "Bypass");
    let noise = at(Role::Slider, "Noise suppression");
    assert!(noise.x > bypass.x + bypass.w, "{noise:?} {bypass:?}");
    assert!(noise.y < bypass.y, "{noise:?} {bypass:?}");
    // A card that opens leaves the others in their column.
    let before = at(Role::Slider, "Voice clarity");
    p.lab
        .press(Role::Button, "More settings: Noise suppression", VK_RETURN);
    p.wait();
    let after = at(Role::Slider, "Voice clarity");
    assert!(
        after.x == before.x && after.y > before.y,
        "{after:?} {before:?}"
    );
}

/// "How much air" dragged to nothing went away under the hand, and the
/// focus with it.
#[test]
fn a_slider_turned_to_nothing_stays_until_something_else_is() {
    let p = Page::new("mic-held", Some(DESK), true);
    p.lab
        .press(Role::Button, "More settings: Voice clarity", VK_RETURN);
    p.wait();
    if !p.lab.is_on("Air") {
        p.lab.press(Role::Switch, "Air", VK_SPACE);
        p.wait();
    }
    p.lab.press(Role::Slider, "How much air", VK_HOME);
    p.wait();
    assert_eq!(sound::of(DESK).sound.air, 0.0);
    assert!(!p.lab.is_on("Air"));
    let slider = p.lab.get(Role::Slider, "How much air").node;
    assert_eq!(p.lab.s.window().focused(), Some(slider));
    p.lab.key(VK_RIGHT);
    assert!(sound::of(DESK).sound.air > 0.0, "and back again");
    // Its own switch does take it away.
    p.lab.press(Role::Switch, "Air", VK_SPACE);
    p.wait();
    assert!(p.lab.find(Role::Slider, "How much air").is_none());
}

/// "Custom" took only the name off a profile: what the user had made was
/// gone.
#[test]
fn custom_brings_the_users_own_settings_back() {
    let p = Page::new("mic-custom", Some(DESK), true);
    p.lab.press(Role::Slider, "Noise suppression", VK_RIGHT);
    p.wait();
    let own = p.sent().expect("a change is heard");
    assert!(p.chip("Custom"));
    p.lab.press(Role::ToggleButton, "Noisy room", VK_SPACE);
    p.wait();
    assert_eq!(p.sent(), Some(Profile::NoisyRoom.settings()));
    p.lab.press(Role::ToggleButton, "Custom", VK_SPACE);
    p.wait();
    assert_eq!(p.sent(), Some(own));
    assert!(p.chip("Custom") && !p.chip("Noisy room"));
}

/// The page said "Not in use" while apps heard the microphone raw.
#[test]
fn a_sound_vanta_only_hands_on_is_told_with_what_to_do() {
    let p = Page::new("mic-format", Some(DESK), true);
    let says = "This microphone's sound comes at 16000 Hz (channels: 1).";
    assert!(!p.says(says));
    assert_eq!(page::now(), Some(true));
    let seat = p.mics.page.sit(1, 16_000, 1).unwrap();
    seat.beat(link::State::Format);
    p.wait();
    assert!(p.says(says), "{:?}", p.names());
    assert!(p.says("VANTA can't work on this microphone's sound"));
    assert!(p.lab.find(Role::Button, "Sound settings").is_some());
    assert_eq!(page::now(), Some(false));
    // Another format was chosen in Windows.
    seat.leave();
    let seat = p.mics.page.sit(1, 48_000, 1).unwrap();
    seat.beat(link::State::Processed);
    p.wait();
    assert!(!p.says(says), "{:?}", p.names());
    assert_eq!(page::now(), Some(true));
}

/// "Fix" turned Windows' default microphone down, whichever one VANTA
/// works on; and that one is what "Muted warning" listens to.
#[test]
fn what_is_too_loud_is_turned_down_and_not_another_microphone() {
    let p = Page::new("mic-loud", Some(HEAD), true);
    assert!(!p.lab.get(Role::Switch, "Muted warning").enabled);
    assert!(p.says("Only for the microphone Windows uses by default."));
    p.asked();
    let seat = p.mics.page.sit(1, 48_000, 1).unwrap();
    let mut levels = Levels::default();
    levels.peaks[Stage::In as usize] = 0.0;
    // The first reading is from before the page looked.
    for _ in 0..3 {
        seat.meters.write(&levels.numbers());
        seat.beat(link::State::Processed);
        wait(&p.lab.ui, 80);
    }
    p.lab.press(Role::Button, "Fix", VK_RETURN);
    assert_eq!(p.asked(), [format!("quieter {HEAD}")]);
}

/// The meters need its sound; nobody else does.
#[test]
fn vanta_listens_only_while_the_page_is_seen() {
    let p = Page::new("mic-listens", Some(DESK), true);
    let listens = || p.mics.listens.load(Ordering::Relaxed);
    assert!(listens());
    p.lab.s.choose(pages::overview()).unwrap();
    p.wait();
    assert!(!listens());
    p.lab
        .s
        .choose(pages::index_of(page::PAGE).unwrap())
        .unwrap();
    p.wait();
    assert!(listens());
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert!(!listens(), "the effect is off");
}

#[test]
fn the_studio_shows_the_chosen_modules_settings_and_is_remembered() {
    let p = Page::new("mic-studio", Some(DESK), true);
    assert!(p.says("Voice clarity") && !p.says("Tone curve"));
    p.lab.press(Role::RadioButton, "Simple", VK_RIGHT);
    p.wait();
    assert!(p.lab.stored().microphone_studio);
    assert!(!p.says("Voice clarity"));
    for (module, holds) in [
        ("Rumble", "Takes out below"),
        ("Tone", "Shape of the voice"),
        ("Gate", "Opens at"),
        ("Output", "Never louder than"),
    ] {
        p.lab.press(Role::Button, module, VK_RETURN);
        p.wait();
        assert!(p.says(holds), "{module}: {:?}", p.names());
        assert_eq!(p.says("Tone curve"), module == "Tone", "{module}");
    }
    p.sent();
    p.lab.press(Role::Button, "Rumble", VK_RETURN);
    p.wait();
    p.lab.press(Role::Switch, "Rumble", VK_SPACE);
    p.wait();
    let before = Profile::Chat.settings().cut.on;
    assert_eq!(p.sent().unwrap().cut.on, !before);
}

#[test]
fn ten_seconds_are_recorded_raw_and_heard_both_ways() {
    let p = Page::new("mic-try", Some(DESK), true);
    assert!(!p.says("Play raw"), "nothing to play yet");
    p.asked();
    p.sent();
    p.lab.press(Role::Button, "Record", VK_RETURN);
    p.wait();
    assert_eq!(p.asked(), ["record"]);
    assert_eq!(p.sent(), Some(Profile::Chat.settings()), "as before again");
    for (button, plays) in [
        ("Play raw", "play raw"),
        ("Play processed", "play processed"),
    ] {
        p.lab.press(Role::Button, button, VK_RETURN);
        wait(&p.lab.ui, 1500);
        p.wait();
        assert_eq!(p.asked(), [plays]);
    }
    assert!(p.says("Record again"));
    p.lab.press(Role::Switch, "Hear yourself", VK_SPACE);
    p.wait();
    assert_eq!(p.asked(), ["monitor"]);

    // The headphones are pulled out: the switch goes off, and says why.
    let ended = p.mics.unheard.lock().unwrap().take().unwrap();
    ended();
    p.wait();
    assert!(!p.lab.is_on("Hear yourself"));
    assert!(p.says("No sound goes to your speakers"), "{:?}", p.names());
    p.lab.press(Role::Switch, "Hear yourself", VK_SPACE);
    p.wait();
    assert!(p.lab.is_on("Hear yourself"));
    assert!(!p.says("No sound goes to your speakers"));
}

/// As VANTA 0.0.9 left it.
fn updated() {
    let dir = vanta_core::paths::data_dir().unwrap();
    let mut s = vanta_core::settings::load_settings(&dir);
    s.microphone_seen = "0.0.9".into();
    vanta_core::settings::persist_settings(&dir, &s).unwrap();
}

/// The first start after an update (`06` M7): Windows does not load the new
/// effect, and the microphone gets back what it was.
#[test]
fn an_effect_that_is_not_at_work_after_an_update_is_taken_off() {
    let p = Page::new("mic-updated", Some(DESK), true);
    p.asked();
    let started = |proves| {
        *p.mics.proves.lock().unwrap() = proves;
        *p.mics.on.lock().unwrap() = Some(DESK.to_owned());
        page::use_fake(Some(p.mics.clone()));
        page::start();
        p.wait();
        p.asked()
    };
    assert_eq!(started(Some(false)), [""; 0], "this version's is known");
    updated();
    assert_eq!(started(None), ["proves"], "nothing to be heard: later");
    assert_eq!(started(Some(true)), ["proves"]);
    assert_eq!(started(Some(true)), [""; 0]);
    updated();
    assert_eq!(started(Some(false)), ["proves", "off"]);
    assert_eq!(page::now(), None);
}

#[test]
fn the_panic_hotkey_leaves_the_sound_raw() {
    let p = Page::new("mic-panic", Some(DESK), true);
    p.sent();
    page::panicked();
    p.wait();
    assert!(!p.sent().unwrap().on);
    let bypass = p.lab.get(Role::Switch, "Bypass");
    assert_eq!(bypass.checked, Some(Checked::On));
    // Turned on anew it is heard again.
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    p.lab.press(Role::Switch, page::SWITCH, VK_SPACE);
    p.wait();
    assert!(p.sent().unwrap().on);
}

#[test]
fn the_shortcuts_mute_and_turn_the_processing_over() {
    let p = Page::new("mic-keys", Some(DESK), true);
    p.asked();
    p.sent();
    let press = |action| {
        let id = microphone_mute::key_of(action).unwrap();
        assert!(microphone_mute::shortcut(id));
        p.wait();
    };
    press(Action::Microphone);
    assert_eq!(p.asked(), ["mute None"]);
    press(Action::MicrophoneRaw);
    assert!(!p.sent().unwrap().on);
    let bypass = p.lab.get(Role::Switch, "Bypass");
    assert_eq!(bypass.checked, Some(Checked::On), "the page shows it");
    press(Action::MicrophoneRaw);
    assert!(p.sent().unwrap().on);
    assert!(!microphone_mute::shortcut(1), "the overlay's");
}

#[test]
fn a_file_brings_another_sound_and_undo_the_old_one() {
    let dir = std::env::temp_dir().join(format!("vanta-mic-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mine.vantamic");
    let p = Page::new("mic-file", Some(DESK), true);
    p.asked();
    p.sent();
    // Left without a file: nothing.
    p.lab.press(Role::Button, "Export…", VK_RETURN);
    p.wait();
    assert_eq!(p.asked(), ["Desk microphone.vantamic"]);
    *p.mics.file.lock().unwrap() = Some(file.clone());
    p.lab.press(Role::ToggleButton, "Noisy room", VK_SPACE);
    p.wait();
    p.lab.press(Role::Button, "Export…", VK_RETURN);
    p.wait();
    p.lab.press(Role::ToggleButton, "Chat", VK_SPACE);
    p.wait();
    p.sent();
    p.lab.press(Role::Button, "Import…", VK_RETURN);
    p.wait();
    assert_eq!(p.sent(), Some(Profile::NoisyRoom.settings()));
    assert!(p.chip("Noisy room"));
    // Undone while the effect is on another microphone: that one's sound
    // stays as it is.
    let toaster = toasts::toaster().expect("the toast with Undo");
    let undo = *toaster.showing().last().unwrap();
    *p.mics.on.lock().unwrap() = Some(HEAD.to_owned());
    page::start();
    p.wait();
    let theirs = sound::of(HEAD);
    p.sent();
    toaster.choose(undo, 0);
    p.wait();
    assert_eq!(sound::of(DESK), sound::Kept::default());
    assert_eq!(sound::of(HEAD), theirs);
    assert_eq!(p.sent(), None);
    *p.mics.on.lock().unwrap() = Some(DESK.to_owned());
    page::start();
    p.wait();
    p.sent();
    std::fs::write(&file, b"else").unwrap();
    p.lab.press(Role::Button, "Import…", VK_RETURN);
    p.wait();
    assert!(p.says("isn't a microphone's settings"), "{:?}", p.names());
    assert_eq!(p.sent(), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Something like a voice in a room, a block of 10 ms at a time: four
/// syllables a second for two seconds, then half a second of the room.
struct Voice {
    n: usize,
    phase: f64,
    room: u32,
}

impl Voice {
    fn block(&mut self) -> Vec<f32> {
        use std::f64::consts::TAU;
        let near = |f: f64, at: f64, wide: f64| (-((f - at) / wide).powi(2)).exp();
        let mut out = Vec::with_capacity(480);
        for _ in 0..480 {
            let t = self.n as f64 / 48_000.0;
            self.n += 1;
            let hz = 130.0 + 12.0 * (TAU * 0.7 * t).sin();
            self.phase += hz / 48_000.0;
            let mut s = 0.0;
            for h in 1..40 {
                let f = hz * f64::from(h);
                let much = near(f, 550.0, 300.0)
                    + 0.6 * near(f, 1500.0, 400.0)
                    + 0.2 * near(f, 3200.0, 900.0);
                s += much * (TAU * self.phase * f64::from(h)).sin();
            }
            let open = if t % 2.5 < 2.0 {
                (std::f64::consts::PI * 4.0 * t).sin().powi(2)
            } else {
                0.0
            };
            self.room ^= self.room << 13;
            self.room ^= self.room >> 17;
            self.room ^= self.room << 5;
            let hiss = f64::from(self.room) / f64::from(u32::MAX) - 0.5;
            out.push((0.03 * s * open + 0.004 * hiss) as f32);
        }
        out
    }
}

/// The effect's part, played on a thread as Windows' audio engine does.
struct Engine {
    ends: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    fn begin(page: Arc<link::Page>) -> Engine {
        use std::sync::atomic::{AtomicBool, Ordering};
        use vanta_audio::keeper::Kind;
        use vanta_audio::seated::Seated;
        let ends = Arc::new(AtomicBool::new(false));
        let end = Arc::clone(&ends);
        let work = move || {
            let Some(seat) = page.sit(1, 48_000, 1) else {
                return;
            };
            let kind = Kind {
                rate: 48_000,
                channels: 1,
                block: 480,
            };
            let mut seated = Seated::new(kind, Some(seat));
            let mut voice = Voice {
                n: 0,
                phase: 0.0,
                room: 7,
            };
            let begun = std::time::Instant::now();
            for n in 1u32.. {
                if end.load(Ordering::Relaxed) {
                    return;
                }
                let state = seated.block(&page, seat, &mut voice.block());
                seat.took(0.009, 0.0);
                seat.beat(state);
                let due = begun + Duration::from_millis(10) * n;
                std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
            }
        };
        Engine {
            ends,
            thread: Some(std::thread::spawn(work)),
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.ends.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.thread.take().map(std::thread::JoinHandle::join);
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    use vanta::i18n::tr;
    let look = format!("{language}-{theme}");
    let open = |what: &str, on: bool, studio: bool| {
        let (what, on) = (format!("mic-{what}-{look}"), on.then_some(DESK));
        Page::with(&what, on, |s| {
            s.language = language.into();
            s.appearance = theme.into();
            s.microphone_told = true;
            s.microphone_studio = studio;
        })
    };
    let shot = |p: &Page, name: &str, at: f32| {
        p.lab.scroll().scroll_to((0.0, at), false);
        // At the end of a syllable the meters stand high.
        wait(&p.lab.ui, 2600);
        let image = common::capture(p.lab.s.window().hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    let off = open("off", false, false);
    shot(&off, "off", 0.0);
    drop(off);

    let p = open("simple", true, false);
    let engine = Engine::begin(p.mics.page.clone());
    shot(&p, "simple", 0.0);
    shot(&p, "simple-end", 10_000.0);
    p.lab.press(Role::Button, tr("Record"), VK_RETURN);
    p.wait();
    shot(&p, "try", 10_000.0);
    let more = vanta::i18n::trf("More settings: {}", &[&tr("Voice clarity")]);
    p.lab.press(Role::Button, &more, VK_RETURN);
    p.wait();
    p.lab.scroll().scroll_to((0.0, 0.0), false);
    settle(&p.lab.ui);
    let card = p
        .lab
        .rect(p.lab.get(Role::Slider, tr("Voice clarity")).node);
    shot(&p, "card", card.y - 160.0);
    p.lab.press(
        Role::Button,
        &vanta::i18n::trf("Fewer settings: {}", &[&tr("Voice clarity")]),
        VK_RETURN,
    );
    p.wait();
    drop(engine);
    let say = p.mics.missing.lock().unwrap().take().unwrap();
    say(Some(Missing::Effect));
    p.wait();
    shot(&p, "taken", 0.0);
    drop(p);

    let p = open("studio", true, true);
    let engine = Engine::begin(p.mics.page.clone());
    shot(&p, "studio", 0.0);
    p.lab.press(Role::Button, tr("Tone"), VK_RETURN);
    p.wait();
    shot(&p, "tone", 260.0);
    shot(&p, "tone-end", 10_000.0);
    drop(engine);
}

/// Writes pictures of the page in both languages and themes, for the design
/// review (`02` §12): `VANTA_SHOTS=<folder> cargo test -p vanta --test
/// microphone_page -- --ignored` (`VANTA_SHOTS_FEW`: two looks). The voice
/// is a made-up one.
#[test]
#[ignore = "writes pictures; run by hand"]
fn microphone_page_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let looks = [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ];
    for (language, theme) in looks.into_iter().take(if few { 2 } else { 4 }) {
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}
