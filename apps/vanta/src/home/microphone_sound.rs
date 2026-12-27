//! The sound of the microphone the page is about (`06` M5): what its
//! controls show and change. A change is heard at once, shown by every
//! other control of the same thing, and saved a moment later.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_ui::view::Builder;
use vanta_ui::Ui;
use windows::core::Result;

use super::microphone_page as page;
use crate::microphone::sound::{self, Kept};

/// How long after the last change it is written: a slider on its way
/// writes nothing.
const REST: Duration = Duration::from_millis(600);

/// Controls that show the sound: set again after each change.
pub(super) trait Shows {
    fn show(&self, kept: &Kept) -> Result<()>;
}

#[derive(Default)]
struct Sound {
    /// The microphone it is of.
    guid: Option<String>,
    shown: Vec<Weak<dyn Shows>>,
}

thread_local! {
    static SOUND: RefCell<Sound> = RefCell::default();
    /// Changes not written yet; a new count puts the writing off.
    static CHANGED: Cell<u64> = const { Cell::new(0) };
    static WAITS: Cell<bool> = const { Cell::new(false) };
    /// The slider that changed the sound last; none: something else did.
    static BY: Cell<Option<&'static str>> = const { Cell::new(None) };
}

pub(super) fn log(e: &dyn std::fmt::Display) {
    crate::log::error("microphone page", e);
}

/// The page is made for the microphone `guid`: none of the controls from
/// before are there any more.
pub(super) fn begin(guid: Option<&str>) {
    SOUND.with(|s| {
        *s.borrow_mut() = Sound {
            guid: guid.map(str::to_owned),
            shown: Vec::new(),
        }
    });
}

/// `controls` show the sound as long as the page has them.
pub(super) fn follow<T: Shows + 'static>(b: &mut Builder, controls: Rc<T>) -> Result<()> {
    controls.show(&kept())?;
    let shows: Rc<dyn Shows> = controls.clone();
    SOUND.with(|s| {
        let mut s = s.borrow_mut();
        s.shown.retain(|c| c.strong_count() > 0);
        s.shown.push(Rc::downgrade(&shows));
    });
    b.keep(controls);
    Ok(())
}

pub(super) fn kept() -> Kept {
    guid().map(|g| sound::of(&g)).unwrap_or_default()
}

/// The microphone the page is about.
pub(super) fn guid() -> Option<String> {
    SOUND.with(|s| s.borrow().guid.clone())
}

/// The user changes the sound.
pub(super) fn change(f: impl FnOnce(&mut Kept)) {
    if let Some(guid) = guid() {
        change_of(&guid, f);
    }
}

/// The same by the slider of the knob `name`.
pub(super) fn change_by(name: &'static str, f: impl FnOnce(&mut Kept)) {
    if let Some(guid) = guid() {
        BY.set(Some(name));
        alter(&guid, f);
    }
}

/// Whether the slider of the knob `name` changed the sound last: it is
/// still under the hand, or has the focus.
pub(super) fn is_by(name: &str) -> bool {
    BY.get() == Some(name)
}

/// The same for the microphone `guid`, the page there or not.
pub(super) fn change_of(guid: &str, f: impl FnOnce(&mut Kept)) {
    BY.set(None);
    alter(guid, f);
}

fn alter(guid: &str, f: impl FnOnce(&mut Kept)) {
    let mut kept = sound::of(guid);
    let before = kept;
    kept.change(f);
    if kept != before {
        set(guid, kept);
    }
}

/// All of it anew: a profile, a file.
pub(super) fn turn(f: impl FnOnce(Kept) -> Kept) {
    let Some(guid) = guid() else {
        return;
    };
    let kept = f(sound::of(&guid));
    put(&guid, kept);
}

/// All of it anew for the microphone `guid`, shown now or another.
pub(super) fn put(guid: &str, kept: Kept) {
    BY.set(None);
    set(guid, kept);
}

fn set(guid: &str, kept: Kept) {
    sound::set(guid, kept);
    page::send(guid, &kept.sound);
    let shown: Vec<_> = SOUND.with(|s| {
        let s = s.borrow();
        let same = |g: &str| g.eq_ignore_ascii_case(guid);
        let is_of = s.guid.as_deref().is_some_and(same);
        let shown = s.shown.iter().filter(|_| is_of);
        shown.filter_map(Weak::upgrade).collect()
    });
    for controls in shown {
        if let Err(e) = controls.show(&kept) {
            log(&e);
        }
    }
    save_soon();
}

fn save_soon() {
    WAITS.set(true);
    let count = CHANGED.get() + 1;
    CHANGED.set(count);
    let later = Ui::current().is_some_and(|ui| {
        ui.after(REST, move || {
            if CHANGED.get() == count {
                write();
            }
        })
        .is_ok()
    });
    if !later {
        write();
    }
}

/// Writes what waits: the page goes, or VANTA ends.
pub(super) fn write() {
    if WAITS.replace(false) {
        if let Err(e) = sound::save() {
            super::toasts::unsaved("microphone page", &e);
        }
    }
}
