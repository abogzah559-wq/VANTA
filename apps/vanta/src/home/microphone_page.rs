//! The Microphone page (`06`): the microphone VANTA works on and the
//! switch (M1). On, VANTA's effect is in Windows' own audio engine
//! ([`crate::microphone`]): every app hears the microphone through it, with
//! nothing to choose there.
//!
//! While it is on, its sound is here too (M5): the meters
//! ([`super::microphone_meters`]), a profile, the five cards
//! ([`super::microphone_cards`]) or the studio
//! ([`super::microphone_studio`]), and trying it out
//! ([`super::microphone_try`]). What they show and change is one
//! microphone's ([`super::microphone_sound`]).
//!
//! The first time, a dialog says which of Windows' settings it changes.
//! Windows may take the effect away again (a driver's update, its "Audio
//! enhancements" turned off): while the effect is on that is watched for,
//! and the page offers to repair it.
//!
//! What Windows is asked for takes seconds and an administrator prompt: on
//! a thread of its own; the page is made again with what came of it.
//!
//! The watch runs from VANTA's start, page or not ([`start`]): the tray's
//! icon and menu say whether the microphone goes through VANTA ([`now`]).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use vanta_audio::link::Page;
use vanta_audio::settings::{Profile, Settings};
use vanta_audio::wav::Wav;
use vanta_core::files::Part;
use vanta_core::guard;
use vanta_shell::audio::{Device, Flow};
use vanta_ui::layout::{Align, Justify, Kind, NodeId, Props, Stack};
use vanta_ui::tokens::space;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::Variant;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::dialog::Dialog;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::{Banner, FilterChips, Tone};
use vanta_ui::widgets::Widget;
use vanta_ui::window::Window;
use vanta_ui::Ui;
use windows::core::Result;

use super::microphone_sound::{self as heard, Shows};
use super::options::Index;
use super::page::{columns, over_all, Frame};
use super::pages;
use super::parts;
use super::settings::{Content, Making, Spot};
use super::{
    microphone_cards, microphone_file, microphone_meters, microphone_studio, microphone_try,
};
use crate::elevated;
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{arabic, tr, trf};
use crate::microphone::desk::Desk;
use crate::microphone::ear;
use crate::microphone::places::{self, Missing};
use crate::microphone::sound::{self, Kept};
use crate::microphone::{hear, live};

/// The page, as the window's index names it.
pub const PAGE: &str = "Microphone";
/// The switch's row, and the microphone's.
pub const SWITCH: &str = "Process the microphone";
pub const WHICH: &str = "Microphone";

/// The dialog's action that turns it on.
const YES: usize = 1;

/// This VANTA, as it says which one's effect was last heard at work.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The profiles' names, in [`Profile::ALL`]'s order, and the user's own.
const PROFILES: [&str; 5] = ["Chat", "Streaming", "Quiet room", "Noisy room", "Custom"];

/// Told of the microphones, and whether Windows' default one is muted there.
type OnMics = Box<dyn Fn(Vec<Device>, bool) + Send + Sync>;
/// Told of what is missing.
type OnMissing = Box<dyn Fn(Option<Missing>) + Send>;

/// What is to be done on the app's thread.
type Job = Box<dyn FnOnce() + Send>;
/// Tells the app's thread, from any, that a [`Job`] came.
type Wake = Arc<dyn Fn() + Send + Sync>;

/// Following something, until it is dropped.
pub type Following = Box<dyn std::any::Any>;

/// The computer's microphones and the effect on them (tests: a stand-in).
pub trait Mics: Send + Sync {
    /// Says which microphones there are, now and whenever that changes.
    fn follow(&self, say: OnMics) -> Option<Following>;
    /// The one the effect is on.
    fn on(&self) -> Option<String>;
    /// Says what is missing of the effect on `guid`, now and whenever that
    /// changes.
    fn watch(&self, guid: &str, say: OnMissing) -> Option<Following>;
    /// Sends the effect on `guid` its settings, as long as it is kept.
    fn desk(&self, guid: &str, settings: &Settings) -> Option<Desk>;
    /// Listens to it as long as it is kept, and throws away what it hears.
    fn listen(&self, guid: &str) -> Option<Following>;
    /// `most` of it, after `skip`; `done` is told on another thread, as
    /// soon as it is let go of or there is enough.
    fn record(
        &self,
        guid: &str,
        skip: Duration,
        most: Duration,
        done: Box<dyn FnOnce(Option<Wav>) + Send>,
    ) -> Option<Following>;
    /// Plays a sound, and says when it is over, and whether it was heard.
    fn play(&self, sound: Arc<Wav>, done: Box<dyn FnOnce(bool) + Send>) -> Option<Following>;
    /// Lets the user hear it as long as it is kept; says when it ended by
    /// itself.
    fn monitor(&self, guid: &str, done: Box<dyn FnOnce() + Send>) -> Option<Following>;
    /// Mutes the default microphone for every app, or no longer; none:
    /// turns it over.
    fn mute(&self, to: Option<bool>);
    /// Turns Windows' own level of the microphone `guid` down a little.
    fn quieter(&self, guid: &str);
    /// Where to save a file offered as `name`; none when left.
    fn save_as(&self, name: &str, owner: Option<Owner>) -> Option<PathBuf>;
    /// Which file to read; none when left.
    fn choose(&self, owner: Option<Owner>) -> Option<PathBuf>;
    /// Whether the effect on `guid` handles its sound: listens to it for
    /// some seconds, and blocks as long. None: nothing could be heard.
    fn proves(&self, guid: &str) -> Option<bool>;
    /// Blocks, with an administrator prompt; so does [`Mics::turn_off`].
    fn turn_on(&self, guid: &str) -> std::result::Result<(), String>;
    fn turn_off(&self) -> std::result::Result<(), String>;
}

/// This computer.
struct Here;

fn ask<R>(owner: Option<Owner>, f: impl FnOnce(FileDialog) -> R) -> R {
    file_dialog::over(owner, |d| {
        let kind = file_dialog::kind(tr("Microphone settings"));
        let mut d = d.add_filter(kind, &[sound::EXTENSION]);
        if let Some(folder) = crate::report::start_folder() {
            d = d.set_directory(folder);
        }
        f(d)
    })
}

fn exe_and_dir() -> std::result::Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = vanta_core::paths::data_dir().ok_or("no data folder")?;
    Ok((exe, dir))
}

impl Mics for Here {
    fn follow(&self, say: OnMics) -> Option<Following> {
        let watch = vanta_shell::audio::watch(move |s| {
            say(s.input.devices.clone(), s.input.muted);
        });
        Some(Box::new(watch))
    }

    fn on(&self) -> Option<String> {
        crate::microphone::on(&vanta_core::paths::data_dir()?)
    }

    fn watch(&self, guid: &str, say: OnMissing) -> Option<Following> {
        let (exe, _) = exe_and_dir().ok()?;
        match crate::microphone::watch::Watch::new(exe, guid.to_owned(), say) {
            Ok(watch) => Some(Box::new((watch, Held::begin()))),
            Err(e) => {
                crate::log::error("microphone", &e);
                None
            }
        }
    }

    fn desk(&self, guid: &str, settings: &Settings) -> Option<Desk> {
        match Desk::new(guid.to_owned(), settings, || ()) {
            Ok(desk) => Some(desk),
            Err(e) => {
                crate::log::error("microphone", &e);
                None
            }
        }
    }

    fn listen(&self, guid: &str) -> Option<Following> {
        Some(Box::new(hear::listen(guid.to_owned())))
    }

    fn record(
        &self,
        guid: &str,
        skip: Duration,
        most: Duration,
        done: Box<dyn FnOnce(Option<Wav>) + Send>,
    ) -> Option<Following> {
        Some(Box::new(hear::record(guid.to_owned(), skip, most, done)))
    }

    fn play(&self, sound: Arc<Wav>, done: Box<dyn FnOnce(bool) + Send>) -> Option<Following> {
        Some(Box::new(hear::play(sound, done)))
    }

    fn monitor(&self, guid: &str, done: Box<dyn FnOnce() + Send>) -> Option<Following> {
        Some(Box::new(hear::monitor(guid.to_owned(), done)))
    }

    fn save_as(&self, name: &str, owner: Option<Owner>) -> Option<PathBuf> {
        ask(owner, |d| d.set_file_name(name).save_file())
    }

    fn choose(&self, owner: Option<Owner>) -> Option<PathBuf> {
        ask(owner, FileDialog::pick_file)
    }

    fn mute(&self, to: Option<bool>) {
        if let Err(e) = vanta_shell::audio::set_mute(Flow::Input, to) {
            crate::log::error("microphone", &e);
        }
    }

    fn quieter(&self, guid: &str) {
        let id = format!("{{0.0.1.00000000}}.{guid}");
        if let Err(e) = vanta_shell::audio::step_device(&id, -10) {
            crate::log::error("microphone", &e);
        }
    }

    fn proves(&self, guid: &str) -> Option<bool> {
        match live::prove(guid, crate::microphone::PROOF) {
            Ok(_) => Some(true),
            Err(live::Silence::NotLoaded) => Some(false),
            Err(_) => None,
        }
    }

    fn turn_on(&self, guid: &str) -> std::result::Result<(), String> {
        let (exe, dir) = exe_and_dir()?;
        crate::microphone::turn_on(&exe, &dir, guid)
    }

    fn turn_off(&self) -> std::result::Result<(), String> {
        let (exe, dir) = exe_and_dir()?;
        crate::microphone::turn_off(&exe, &dir)
    }
}

/// The guard watches while the effect is on, for the panic-restore hotkey
/// (`06` M7). Starting one takes a moment: on a thread.
struct Held(Option<std::thread::JoinHandle<()>>);

impl Held {
    fn begin() -> Held {
        let named = std::thread::Builder::new().name("vanta-microphone-guard".into());
        let begun = named.spawn(|| {
            if let Some(Err(e)) = crate::guarded::get().map(|g| g.hold(guard::Held::Microphone)) {
                crate::log::error("microphone", &e);
            }
        });
        Held(begun.ok())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // It may still be starting one.
        if let Some(begun) = self.0.take() {
            let _ = begun.join();
        }
        if let Some(Err(e)) = crate::guarded::get().map(|g| g.release(&guard::Held::Microphone)) {
            crate::log::error("microphone", &e);
        }
    }
}

static MICS: Mutex<Option<Arc<dyn Mics>>> = Mutex::new(None);
static CAME: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Tests: what stands in for the computer (none: this one).
pub fn use_fake(mics: Option<Arc<dyn Mics>>) {
    *MICS.lock().unwrap_or_else(PoisonError::into_inner) = mics;
    let old = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(old);
}

pub(super) fn mics() -> Arc<dyn Mics> {
    let fake = MICS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    fake.unwrap_or_else(|| Arc::new(Here))
}

#[derive(Default)]
struct State {
    /// The microphones Windows has; none until it said.
    mics: Option<Vec<Device>>,
    /// Windows' default one is muted there.
    muted: bool,
    /// The one chosen while the effect is off; none: Windows' default.
    chosen: Option<String>,
    /// The one the effect is on.
    on: Option<String>,
    missing: Option<Missing>,
    /// What comes is of a kind that VANTA only hands on, as the page says.
    unfit: Option<(u32, u32)>,
    /// Being turned on, or off.
    busy: Option<bool>,
    /// Why the last try changed nothing (English).
    failed: Option<&'static str>,
    /// The dialog is asked for.
    asks: bool,
    /// Whether the effect is on was asked.
    looked: bool,
    /// The microphones are followed while the page has been made.
    following: Option<Following>,
    watching: Option<Following>,
    /// The way to the effect, while it is on.
    desk: Option<Desk>,
    /// The page is seen: VANTA listens, so that the meters move.
    listening: Option<Following>,
    /// A file is being asked for, written or read.
    asks_file: bool,
    /// The sound is handed on untouched for now, whatever is set.
    untouched: bool,
    ui: Weak<Ui>,
    dialog: Weak<Shown>,
}

/// The dialog, while the page made with it lasts.
struct Shown {
    dialog: Dialog,
    toggle: Toggle,
}

/// What plays, while whoever asked for it keeps it, and how many asked.
type Plays = (u64, Weak<RefCell<Option<Following>>>);

thread_local! {
    static PLAYS: RefCell<Plays> = RefCell::default();
    static STATE: RefCell<State> = RefCell::default();
}

fn state<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The page is made again with what is so now.
fn rebuild() {
    if let Some(window) = super::App::running().and_then(|a| a.settings()) {
        window.again(PAGE);
    }
}

/// VANTA started: whether the effect is on, and whether Windows still uses
/// it, from now on.
pub fn start() {
    look();
}

/// The window and all of the UI are let go of: the microphones are followed
/// again with the next page.
pub fn let_go() {
    heard::write();
    let old = state(|s| {
        s.mics = None;
        s.following.take()
    });
    drop(old);
}

/// The panic-restore hotkey: the sound comes raw at once, and the page says
/// so, whether or not the effect is then taken off
/// ([`crate::microphone::give_back`]).
pub fn panicked() {
    if let Some(guid) = state(|s| s.on.clone()) {
        heard::change_of(&guid, |k| k.sound.on = false);
        heard::write();
    }
}

/// The blocks of sound that came too late in the effect, since the
/// programs that listen now began to (`06` M4); none: nobody listens, or
/// the effect is off.
pub fn missed() -> Option<u32> {
    let beats = desk(|d| d.page(Page::beats))??;
    let mut all = beats.iter().flatten().peekable();
    all.peek()?;
    Some(all.map(|b| b.missed).sum())
}

/// Whether the microphone goes through VANTA; none while that is off.
pub fn now() -> Option<bool> {
    let unfit = unfit().is_some();
    state(|s| s.on.as_ref().map(|_| s.missing.is_none() && !unfit))
}

/// The sound that comes, when it is of a kind that VANTA only hands on: its
/// samples a second, and its channels.
pub(super) fn unfit() -> Option<(u32, u32)> {
    desk(|d| d.page(|p| ear::unfit(&p.beats())))??
}

/// The page says so from the moment such a sound comes until another does.
pub(super) fn follow_format() {
    let unfit = unfit();
    if state(|s| std::mem::replace(&mut s.unfit, unfit)) == unfit {
        return;
    }
    // Not from inside the meters.
    if let Some(wake) = wake() {
        post(&wake, || {
            mark();
            rebuild();
        });
    }
}

/// The way to the effect, while it is on.
pub(super) fn desk<T>(f: impl FnOnce(&Desk) -> T) -> Option<T> {
    state(|s| s.desk.as_ref().map(f))
}

/// The effect gets other settings, when it is on the microphone `guid`.
pub(super) fn send(guid: &str, sound: &Settings) {
    state(|s| {
        let other = |on: &str| !on.eq_ignore_ascii_case(guid);
        if s.on.as_deref().is_none_or(other) {
            return;
        }
        let sound = Settings {
            on: sound.on && !s.untouched,
            ..*sound
        };
        if let Some(desk) = &s.desk {
            desk.send(&sound);
        }
    });
}

/// The effect hands the sound on as it comes for now, or no longer.
pub(super) fn hand_on(untouched: bool) {
    if state(|s| std::mem::replace(&mut s.untouched, untouched)) != untouched {
        if let Some(guid) = state(|s| s.on.clone()) {
            send(&guid, &sound::of(&guid).sound);
        }
    }
}

/// Whether the microphone the effect is on is muted in Windows, as far as
/// it is known: the default one's.
pub(super) fn muted() -> bool {
    state(|s| {
        let default = s.mics.iter().flatten().find(|d| d.is_default);
        let guid = default.and_then(|d| places::guid_of(&d.id));
        s.muted && s.on.is_some() && s.on.as_deref() == guid
    })
}

/// VANTA listens to the microphone itself, or no longer.
pub(super) fn listen(on: bool) {
    let guid = state(|s| s.on.clone()).filter(|_| on);
    let old = state(|s| match guid {
        Some(_) if s.listening.is_some() => None,
        _ => s.listening.take(),
    });
    drop(old);
    if let Some(guid) = guid.filter(|_| state(|s| s.listening.is_none())) {
        let listening = mics().listen(&guid);
        state(|s| s.listening = listening);
    }
}

/// Records the microphone; `done` is told on the app's thread.
pub(super) fn record(
    skip: Duration,
    most: Duration,
    done: impl FnOnce(Option<Wav>) + Send + 'static,
) -> Option<Following> {
    let (guid, wake) = (state(|s| s.on.clone())?, wake()?);
    let told = move |take| post(&wake, move || done(take));
    mics().record(&guid, skip, most, Box::new(told))
}

/// Plays what `make` makes, on a thread; `done` is told on the app's,
/// whether it was heard too.
pub(super) fn play(
    make: impl FnOnce() -> Arc<Wav> + Send + 'static,
    done: impl FnOnce(bool) + Send + 'static,
) -> Option<Following> {
    let wake = wake()?;
    let playing: Rc<RefCell<Option<Following>>> = Rc::default();
    let held = Rc::downgrade(&playing);
    let slot = PLAYS.with(|p| {
        let n = p.borrow().0 + 1;
        *p.borrow_mut() = (n, held);
        n
    });
    off_the_thread(make, move |sound| {
        let Some(playing) = PLAYS.with(|p| {
            let p = p.borrow();
            (p.0 == slot).then(|| p.1.upgrade()).flatten()
        }) else {
            return;
        };
        let told = move |heard| post(&wake, move || done(heard));
        *playing.borrow_mut() = mics().play(sound, Box::new(told));
    });
    Some(Box::new(playing))
}

/// The user hears the microphone as long as what this gives is kept;
/// `done` is told on the app's thread when it ended by itself.
pub(super) fn monitor(done: impl FnOnce() + Send + 'static) -> Option<Following> {
    let (guid, wake) = (state(|s| s.on.clone())?, wake()?);
    let told = move || post(&wake, done);
    mics().monitor(&guid, Box::new(told))
}

/// The one the effect is on, whichever Windows' default one is.
pub(super) fn quieter() {
    if let Some(guid) = on() {
        mics().quieter(&guid);
    }
}

/// The microphone the effect is on.
pub(super) fn on() -> Option<String> {
    state(|s| s.on.clone())
}

pub(super) fn mute(to: Option<bool>) {
    mics().mute(to);
}

/// Follows which Windows' default microphone is, and whether it is muted:
/// `say`, called on any thread, gives what is done then on the app's.
pub(super) fn follow_muted<J: FnOnce() + Send + 'static>(
    say: impl Fn(Option<String>, bool) -> J + Send + Sync + 'static,
) -> Option<Following> {
    let wake = wake()?;
    let told = move |mics: Vec<Device>, muted| post(&wake, say(default_of(&mics), muted));
    mics().follow(Box::new(told))
}

/// Windows' default one of these.
fn default_of(mics: &[Device]) -> Option<String> {
    let default = mics.iter().find(|d| d.is_default)?;
    places::guid_of(&default.id).map(str::to_owned)
}

/// Whether VANTA's effect is on a microphone.
pub(super) fn processed() -> bool {
    state(|s| s.on.is_some())
}

/// Processed, or as it comes: turned over, while the effect is on.
pub(super) fn turn_raw() {
    if let Some(guid) = state(|s| s.on.clone()) {
        heard::change_of(&guid, |k| k.sound.on = !k.sound.on);
    }
}

/// The name of the microphone the effect is on.
pub(super) fn name() -> Option<String> {
    state(|s| {
        let on = s.on.as_deref()?;
        let mut all = s.mics.iter().flatten();
        let it = all.find(|d| places::guid_of(&d.id) == Some(on))?;
        Some(it.name.clone())
    })
}

/// Asks for a file, then runs `job` on it, both on a thread and one at a
/// time; `then` is told what it gave (none: the question was left).
pub(super) fn with_file<T: Send + 'static>(
    ask: impl FnOnce(&dyn Mics) -> Option<PathBuf> + Send + 'static,
    job: impl FnOnce(PathBuf) -> T + Send + 'static,
    then: impl FnOnce(Option<T>) + Send + 'static,
) {
    if wake().is_none() || state(|s| std::mem::replace(&mut s.asks_file, true)) {
        return;
    }
    let mics = mics();
    let begun = off_the_thread(
        move || ask(&*mics).map(job),
        |done| {
            state(|s| s.asks_file = false);
            then(done);
        },
    );
    if !begun {
        state(|s| s.asks_file = false);
    }
}

/// What the tray's menu and card say of it (English).
pub fn sign() -> Option<&'static str> {
    now().map(|through| match through {
        true => "Microphone: through VANTA",
        false => "Microphone: raw",
    })
}

/// What came for the app's thread, on it.
pub fn arrived() {
    let came = std::mem::take(&mut *CAME.lock().unwrap_or_else(PoisonError::into_inner));
    for job in came {
        job();
    }
}

/// The tray icon's window wakes the app; without one (tests), its UI does.
pub(super) fn wake() -> Option<Wake> {
    if let Some(wake) = super::App::running().and_then(|a| a.alerter()) {
        return Some(Arc::from(wake));
    }
    let poster = state(|s| s.ui.upgrade())?.poster().ok()?;
    Some(Arc::new(move || {
        let _ = poster.post(arrived);
    }))
}

/// Has `job` done on the app's thread, which `wake` wakes.
fn post(wake: &Wake, job: impl FnOnce() + Send + 'static) {
    let mut came = CAME.lock().unwrap_or_else(PoisonError::into_inner);
    came.push(Box::new(job));
    drop(came);
    wake();
}

/// Runs `then` on the app's thread, with what `work` found on one of its
/// own; false when it cannot be begun.
fn off_the_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + Send + 'static,
) -> bool {
    let Some(wake) = wake() else {
        return false;
    };
    let run = move || {
        let found = work();
        post(&wake, move || then(found));
    };
    let named = std::thread::Builder::new().name("vanta-microphone".into());
    let begun = named.spawn(run);
    if let Err(e) = &begun {
        crate::log::error("microphone", e);
    }
    begun.is_ok()
}

/// Reads whether the effect is on, and follows what Windows does to it.
fn look() {
    state(|s| s.looked = true);
    let mics = mics();
    off_the_thread(move || mics.on(), found);
}

/// The tray's icon says it when the microphone is raw though it should not
/// be.
fn mark() {
    if let Some(app) = super::App::running() {
        app.set_raw_badge(now() == Some(false));
    }
}

fn found(on: Option<String>) {
    let same = state(|s| s.on == on && (on.is_none() || s.watching.is_some()));
    if same {
        return;
    }
    let old = state(|s| {
        s.missing = None;
        s.unfit = None;
        s.on = on.clone();
        (s.watching.take(), s.desk.take(), s.listening.take())
    });
    drop(old);
    if let Some(guid) = &on {
        let desk = mics().desk(guid, &sound::of(guid).sound);
        state(|s| s.desk = desk);
        super::microphone_mute::follow();
        after_an_update(guid);
    } else {
        super::microphone_mute::listen();
    }
    if let (Some(guid), Some(wake)) = (on, wake()) {
        let say = move |missing| {
            post(&wake, move || {
                if state(|s| std::mem::replace(&mut s.missing, missing)) != missing {
                    mark();
                    rebuild();
                }
            });
        };
        let watching = mics().watch(&guid, Box::new(say));
        state(|s| s.watching = watching);
    }
    microphone_meters::run_again();
    mark();
    rebuild();
}

/// The first time another VANTA finds the effect on: is it at work? When
/// Windows does not load the new one, the microphone gets back what it was
/// (`06` M7).
fn after_an_update(guid: &str) {
    if super::capture_page::saved().microphone_seen == VERSION {
        return;
    }
    let (mics, guid) = (mics(), guid.to_owned());
    let work = move || {
        let proves = mics.proves(&guid);
        let taken_off = (proves == Some(false)).then(|| mics.turn_off());
        (proves, taken_off, mics.on())
    };
    off_the_thread(work, |(proves, taken_off, on)| {
        // Not heard now: asked again the next time.
        if proves.is_none() {
            return;
        }
        seen();
        match taken_off {
            Some(Ok(())) => super::toasts::say(
                tr("The microphone is as it was before VANTA"),
                tr("Windows didn't load this version's effect. You can turn it on again."),
            ),
            Some(Err(why)) if why != elevated::DECLINED => crate::log::error("microphone", &why),
            _ => {}
        }
        super::changed::elsewhere();
        found(on);
    });
}

/// This version's effect was tried.
fn seen() {
    super::capture_page::save(|s| s.microphone_seen = VERSION.to_owned());
}

/// The microphones are followed from the first page made.
fn follow() {
    if state(|s| s.following.is_some()) {
        return;
    }
    let Some(wake) = wake() else {
        return;
    };
    let say = move |mics: Vec<Device>, muted: bool| {
        post(&wake, move || {
            let changed = state(|s| {
                s.muted = muted;
                let changed = s.mics.as_ref() != Some(&mics);
                s.mics = Some(mics);
                changed
            });
            if changed {
                rebuild();
            }
        });
    };
    let following = mics().follow(Box::new(say));
    state(|s| s.following = following);
}

/// The microphone the page is about: the one the effect is on, else the
/// one chosen, else Windows' default.
fn about(s: &State) -> Option<String> {
    let guid = |d: &Device| places::guid_of(&d.id).map(str::to_owned);
    let mics = s.mics.as_deref().unwrap_or_default();
    let there = |g: &String| mics.iter().any(|d| guid(d).as_ref() == Some(g));
    s.on.clone()
        .or_else(|| s.chosen.clone().filter(there))
        .or_else(|| mics.iter().find(|d| d.is_default).and_then(guid))
        .or_else(|| mics.first().and_then(guid))
}

/// The switch turned.
fn turned(on: bool) {
    if state(|s| s.busy.is_some()) {
        rebuild();
        return;
    }
    if !on {
        set(None);
    } else if super::capture_page::saved().microphone_told {
        if let Some(guid) = state(|s| about(s)) {
            set(Some(guid));
        }
    } else {
        state(|s| s.asks = true);
        rebuild();
    }
}

/// Turns the effect on for a microphone, or off.
fn set(on: Option<String>) {
    state(|s| {
        s.busy = Some(on.is_some());
        s.failed = None;
    });
    rebuild();
    let mics = mics();
    let work = move || {
        let made = match &on {
            Some(guid) => mics.turn_on(guid),
            None => mics.turn_off(),
        };
        (made, mics.on())
    };
    let begun = off_the_thread(work, |(made, on)| {
        if let (Ok(()), Some(guid)) = (&made, &on) {
            // It was just heard at work; and nobody turns it on to hear
            // the microphone raw.
            seen();
            heard::change_of(guid, |k| k.sound.on = true);
        }
        let failed = made.err().and_then(|why| said(&why));
        let old = state(|s| {
            s.busy = None;
            s.failed = failed;
            // Watched anew: its places were just written.
            s.watching.take()
        });
        drop(old);
        super::changed::elsewhere();
        found(on);
        rebuild();
    });
    if !begun {
        let failed = said("no thread for it");
        state(|s| {
            s.busy = None;
            s.failed = failed;
        });
        rebuild();
    }
}

/// What the page says of `why` it did not work; a no to the prompt is no
/// failure.
fn said(why: &str) -> Option<&'static str> {
    if why == elevated::DECLINED {
        return None;
    }
    crate::log::error("microphone", &why);
    Some(match why {
        elevated::AS_BEFORE => "Windows didn't load VANTA's effect on this microphone. Everything is as it was.",
        elevated::GONE => "Windows doesn't have this microphone now. Everything is as it was.",
        elevated::REFUSED => "Windows lets no desktop app use the microphone: allow it in Settings, Privacy, Microphone.",
        elevated::TAKEN => "Another app has the microphone for itself. Close it and try again.",
        _ => "It didn't work. Everything is as it was.",
    })
}

/// What the switch's row says.
fn caption(s: &State) -> &'static str {
    match (s.busy, &s.on, s.missing) {
        (Some(true), ..) => "Starting Windows' sound again, and listening for a moment…",
        (Some(false), ..) => "Starting Windows' sound again…",
        (None, Some(_), None) if s.unfit.is_some() => {
            "On, but VANTA can't work on this microphone's sound: apps hear it raw."
        }
        (None, Some(_), None) => {
            "Every app hears it through VANTA. There is nothing to choose in them."
        }
        (None, Some(_), Some(_)) => "On, but Windows leaves VANTA out: apps hear it raw.",
        (None, None, _) => {
            "Off: apps hear it as Windows gives it. Turning it on stops the sound for a moment."
        }
    }
}

/// What the banner says of an effect Windows took away.
fn taken(missing: Missing) -> &'static str {
    match missing {
        Missing::Off => {
            "Windows' audio enhancements were turned off for this microphone. Apps hear it raw."
        }
        Missing::Effect => {
            "Windows took VANTA off this microphone, as a driver's update does. Apps hear it raw."
        }
        Missing::Library => {
            "Windows no longer lets VANTA work on the microphone. Apps hear it raw."
        }
    }
}

/// The page's content, for [`SettingsWindow`](super::settings::SettingsWindow).
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let Some(page) = pages::index_of(PAGE) else {
            return Ok(());
        };
        match frames.get(page) {
            Some(frame) => build(b, frame, page, index),
            None => Ok(()),
        }
    })
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    if parts::say(b, frame.groups(), Part::Microphone)? {
        return Ok(());
    }
    let cx = Rc::clone(b.cx());
    state(|s| s.ui = Rc::downgrade(&cx.ui));
    if !state(|s| s.looked) {
        look();
    }
    follow();
    let column = b.tree().add(
        columns(space::SCALE[4]),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);

    let (on, busy, missing, unfit) = state(|s| (s.on.clone(), s.busy, s.missing, s.unfit));
    if let (Some(guid), Some(missing), None) = (&on, missing, busy) {
        let text = tr(taken(missing));
        let banner = Banner::new(&cx, b.tree(), Tone::Warn, text, Some(tr("Repair")))?;
        over_all(b.tree(), banner.node());
        b.tree().append(column, banner.node());
        if let Some(repair) = banner.action() {
            let guid = guid.clone();
            repair.on_invoke(move || set(Some(guid.clone())));
        }
        b.live(banner);
    } else if let (Some(_), Some((rate, channels)), None) = (&on, unfit, busy) {
        let text = trf(
            "This microphone's sound comes at {} Hz (channels: {}). VANTA works only on 44100, 48000 or 96000 Hz with 1 or 2 channels, so apps hear it raw. Choose such a format for it in Windows' sound settings.",
            &[&rate, &channels],
        );
        let action = Some(tr("Sound settings"));
        let banner = Banner::new(&cx, b.tree(), Tone::Warn, &text, action)?;
        over_all(b.tree(), banner.node());
        b.tree().append(column, banner.node());
        if let Some(settings) = banner.action() {
            settings.on_invoke(|| crate::report::open("ms-settings:sound"));
        }
        b.live(banner);
    }

    let (names, guids, chosen) = state(|s| {
        let mics = s.mics.as_deref().unwrap_or_default();
        let known = |d: &&Device| places::guid_of(&d.id).is_some();
        let names: Vec<String> = mics.iter().filter(known).map(|d| d.name.clone()).collect();
        let guids: Vec<String> = mics
            .iter()
            .filter_map(|d| places::guid_of(&d.id).map(str::to_owned))
            .collect();
        let chosen = about(s).and_then(|g| guids.iter().position(|x| *x == g));
        (names, guids, chosen)
    });
    let layer = b.layer().clone();
    let none = guids.is_empty();
    let which = Select::new(&cx, &layer, b.tree(), tr(WHICH), &names, chosen)?;
    which.set_enabled(!none && busy.is_none())?;
    if chosen.is_none() {
        which.set_placeholder(tr(if on.is_some() {
            "Not connected"
        } else {
            "No microphone"
        }))?;
    }
    which.on_change(move |i| {
        let Some(guid) = guids.get(i).cloned() else {
            return;
        };
        let moves = state(|s| {
            s.failed = None;
            s.chosen = Some(guid.clone());
            s.on.as_ref().is_some_and(|on| *on != guid)
        });
        // On, the effect moves over to it.
        if moves {
            set(Some(guid));
        }
    });
    let device = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(WHICH),
        Some(tr("The one VANTA works on.")),
        Trailing::Control(which.node()),
    )?;

    let shown_on = busy.unwrap_or(on.is_some());
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(shown_on);
    toggle.set_enabled(busy.is_none() && (on.is_some() || !none))?;
    toggle.on_change(turned);
    let node = toggle.node();
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(SWITCH),
        Some(tr(state(|s| caption(s)))),
        Trailing::Toggle(toggle.clone()),
    )?
    .noted(b.tree(), None)?;
    if let Some(why) = state(|s| s.failed) {
        let note = Note {
            level: Level::Danger,
            text: tr(why).to_owned(),
        };
        row.set_note(b.tree(), Some(note), false)?;
    }
    let mut found = vec![
        (WHICH, device.node(), which.node()),
        (SWITCH, row.node(), node),
    ];
    let guid = on.filter(|_| busy.is_none());
    let rows = vec![device, row];
    let mut rest = Vec::new();
    if guid.is_some() {
        let (alert, at) = alert(b)?;
        found.push(at);
        let (file, at) = microphone_file::row(b)?;
        found.push(at);
        rest.extend([alert, file]);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(PAGE), rows)?;
    // Beside each other on a large screen: the microphone and how it is
    // heard, and what is done to its sound. A part of it that opens moves
    // nothing over.
    let part = |b: &mut Builder| {
        let part = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[4])),
            Props::aligned(Align::Stretch, Align::Start),
        );
        b.tree().append(column, part);
        part
    };
    let top = part(b);
    b.tree().append(top, group.node());
    b.live(group);
    b.live(which);

    heard::begin(guid.as_deref());
    microphone_meters::begin();
    if guid.is_none() && busy.is_none() {
        microphone_cards::promise(b, column)?;
    }
    if guid.is_some() {
        build_heard(b, top)?;
        let sound = part(b);
        found.extend(build_sound(b, sound)?);
        let group = SettingGroup::new(&cx, b.tree(), tr("More"), rest)?;
        b.tree().append(column, group.node());
        b.live(group);
    }
    for (name, row, control) in found {
        index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }

    if state(|s| s.asks) {
        let shown = Rc::new(Shown {
            dialog: dialog(b)?,
            toggle,
        });
        state(|s| s.dialog = Rc::downgrade(&shown));
        b.keep(shown);
    }
    Ok(())
}

/// Something the search finds: its name (English), its row, and what takes
/// the focus there.
pub(super) type Found = (&'static str, NodeId, NodeId);

/// The row of the toast for a user who speaks while muted.
fn alert(b: &mut Builder) -> Result<(SettingRow, Found)> {
    let cx = Rc::clone(b.cx());
    let asked = super::capture_page::saved().microphone_muted_alert;
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(asked);
    // Muted is Windows' default one: the effect hears nobody on another.
    let hears = state(|s| {
        let default = s.mics.as_deref().map(default_of);
        default.is_none_or(|d| super::microphone_mute::hears(d.as_deref(), s.on.as_deref()))
    });
    toggle.set_enabled(hears)?;
    toggle.on_change(|on| {
        super::capture_page::save(|s| s.microphone_muted_alert = on);
        super::microphone_mute::listen();
    });
    let node = toggle.node();
    let name = "Muted warning";
    let says = tr(if hears {
        "Says so when you speak while muted and an app listens."
    } else {
        "Only for the microphone Windows uses by default. VANTA works on another one now."
    });
    let trailing = Trailing::Toggle(toggle);
    let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(says), trailing)?.wrap(b.tree());
    let found = (name, row.node(), node);
    Ok((row, found))
}

/// The profiles, as chips of which one is on.
struct Profiles(FilterChips);

/// The chip of a profile; the last: the user's own settings.
fn chip_of(profile: Option<Profile>) -> usize {
    let at = profile.and_then(|p| Profile::ALL.iter().position(|q| *q == p));
    at.unwrap_or(Profile::ALL.len())
}

impl Shows for Profiles {
    fn show(&self, kept: &Kept) -> Result<()> {
        let chosen = chip_of(kept.profile);
        for (i, chip) in self.0.chips().iter().enumerate() {
            chip.set_on(i == chosen)?;
        }
        Ok(())
    }
}

/// A chip was pressed: `on` are those that are on now.
fn chose(on: &[bool]) {
    let before = chip_of(heard::kept().profile);
    let new = (0..on.len()).find(|i| on[*i] && *i != before);
    heard::turn(|mut kept| {
        match new.map(|i| Profile::ALL.get(i)) {
            Some(Some(profile)) => kept.turn(*profile),
            Some(None) => kept.turn_back(),
            // The one that is on was pressed: it stays.
            None => {}
        }
        kept
    });
}

/// How it is heard, the profiles and the view of them: under the switch
/// while that is on.
fn build_heard(b: &mut Builder, column: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    microphone_meters::build(b, column)?;

    let line = b.tree().add(
        Kind::Stack(
            Stack::row()
                .gap(space::SCALE[4])
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrap(space::SCALE[3]),
        ),
        Props::default(),
    );
    b.tree().append(column, line);
    let chips = FilterChips::new(
        &cx,
        b.tree(),
        tr("Profile"),
        &PROFILES.map(tr),
        &[false; PROFILES.len()],
    )?
    .wrap(b.tree());
    chips.on_change(|on| chose(&on));
    b.tree().append(line, chips.node());
    b.live(chips.clone());
    heard::follow(b, Rc::new(Profiles(chips)))?;
    let studio = super::capture_page::saved().microphone_studio;
    let modes = [tr("Simple"), tr("Studio")];
    let mode = Segmented::new(&cx, b.tree(), tr("View"), &modes, usize::from(studio))?;
    mode.on_change(|i| {
        super::capture_page::save(|s| s.microphone_studio = i == 1);
        // Not from inside its own control.
        if let Some(wake) = wake() {
            post(&wake, rebuild);
        }
    });
    b.tree().append(line, mode.node());
    b.live(mode);
    Ok(())
}

/// What is done to the sound, and a try of it.
fn build_sound(b: &mut Builder, column: NodeId) -> Result<Vec<Found>> {
    let studio = super::capture_page::saved().microphone_studio;
    let mut found = if studio {
        microphone_studio::build(b, column)?
    } else {
        microphone_cards::build(b, column)?
    };
    found.extend(microphone_try::build(b, column)?);
    Ok(found)
}

/// What the first time says (`06` M1).
fn dialog(b: &mut Builder) -> Result<Dialog> {
    let (cx, layer) = (Rc::clone(b.cx()), b.layer().clone());
    let title = tr("Let VANTA work on the microphone?");
    let body = [
        tr("VANTA changes a setting in Windows' sound, so that it is allowed to process the microphone. It goes back as it was when you turn this off."),
        tr("Windows asks for permission, and the sound stops for a moment."),
    ]
    .join(" ");
    let actions = [
        (tr("Cancel"), Variant::Secondary),
        (tr("Turn on"), Variant::Primary),
    ];
    let dialog = Dialog::new(&cx, &layer, b.tree(), title, &body, &actions)?;
    dialog.on_pick(|i| {
        if i != YES {
            return;
        }
        // The page is made again: not from inside its own dialog.
        if let Some(wake) = wake() {
            post(&wake, || {
                super::capture_page::save(|s| s.microphone_told = true);
                if let Some(guid) = state(|s| about(s)) {
                    set(Some(guid));
                }
            });
        }
    });
    dialog.on_close(|| {
        state(|s| s.asks = false);
        // The switch goes back: the answer turns it.
        if let Some(shown) = state(|s| s.dialog.upgrade()) {
            if state(|s| s.busy.is_none() && s.on.is_none()) {
                if let Err(e) = shown.toggle.set_on(false) {
                    crate::log::error("microphone", &e);
                }
            }
        }
    });
    b.floating(dialog.clone());
    Ok(dialog)
}

/// The window is made: a question waiting is asked in it.
pub(super) fn wire(window: &Window) {
    let Some(shown) = state(|s| s.asks.then(|| s.dialog.upgrade()).flatten()) else {
        return;
    };
    // Closed, the dialog gives the keyboard back to the switch.
    window.focus(Some(shown.toggle.node()), None);
    if let Err(e) = shown.dialog.open(window, window.focus_shown()) {
        crate::log::error("microphone", &e);
    }
}
