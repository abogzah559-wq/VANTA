//! Windows' do not disturb while a recording runs (`05` C6), for those who
//! ask for it.
//!
//! It is turned on only where it was off, and off again when the recording
//! ends. A file in VANTA's folder says so meanwhile: after a crash the next
//! start gives it back.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use vanta_core::settings::Settings;
use vanta_ui::Ui;

use crate::recorder::State;
use crate::recorder_host;

/// The file that is there while VANTA has it on.
const NOTE: &str = "do not disturb.txt";

thread_local! {
    /// VANTA turned it on.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// Windows did not say whether it is on.
    static SILENT: Cell<bool> = const { Cell::new(false) };
    static FAKE: RefCell<Option<Rc<Cell<bool>>>> = const { RefCell::new(None) };
}

/// Tests: this is Windows' do not disturb.
pub fn use_fake(quiet: Option<Rc<Cell<bool>>>) {
    FAKE.with(|f| *f.borrow_mut() = quiet);
}

fn is_on() -> Option<bool> {
    let fake = FAKE.with(|f| f.borrow().clone());
    fake.map_or_else(vanta_shell::quiet::is_on, |f| Some(f.get()))
}

/// Asks Windows, on a thread, whether it tells of it at all: what cannot be
/// read is never turned on. The page is shown again with another answer.
pub(super) fn ask(ui: &Rc<Ui>) {
    if FAKE.with(|f| f.borrow().is_some()) {
        SILENT.set(false);
        return;
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    let asks = move || {
        let silent = vanta_shell::quiet::is_on().is_none();
        poster.post(move || heard(silent));
    };
    let named = std::thread::Builder::new().name("do-not-disturb".into());
    if let Err(e) = named.spawn(asks) {
        crate::log::error("do not disturb", &e);
    }
}

/// What came of [`ask`] (a test says it itself).
pub fn heard(silent: bool) {
    if SILENT.replace(silent) != silent {
        super::capture_page::shown_again();
    }
}

/// VANTA cannot turn it on: Windows did not answer.
pub(super) fn is_silent() -> bool {
    SILENT.get()
}

fn set(on: bool) {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        fake.set(on);
    } else if let Err(e) = vanta_shell::quiet::set(on) {
        crate::log::error("do not disturb", &e);
    }
}

fn note() -> Option<PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join(NOTE))
}

/// Gives back what a VANTA that crashed left on. Before the first
/// recording.
pub fn start() {
    if note().is_some_and(|n| n.is_file()) {
        ON.set(true);
        let_go();
    }
}

/// Follows the recorder and the settings: on while a recording runs.
pub fn follow(records: bool, s: &Settings) {
    if !(records && s.capture_quiet) {
        let_go();
        return;
    }
    // One that is on already is the user's own.
    if ON.get() || is_on() != Some(false) {
        return;
    }
    let Some(note) = note() else {
        return;
    };
    // Without the note it might never be given back.
    if let Err(e) = std::fs::write(&note, "On while VANTA records.") {
        crate::log::error("do not disturb", &e);
        return;
    }
    ON.set(true);
    set(true);
}

/// [`follow`], after the setting changed.
pub fn again() {
    follow(records(), &super::capture_page::saved());
}

/// A recording runs, or is paused.
pub fn records() -> bool {
    let state = recorder_host::status().state;
    matches!(state, State::Recording | State::Held)
}

/// Off again, if it was VANTA that turned it on.
pub fn let_go() {
    if !ON.replace(false) {
        return;
    }
    set(false);
    if let Some(Err(e)) = note().map(std::fs::remove_file) {
        crate::log::error("do not disturb", &e);
    }
}
