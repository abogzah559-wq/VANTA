//! General's "Optional components" (`07` P8): what VANTA does without
//! until it is asked for. The processor's temperature and power, through
//! the PawnIO driver ([`crate::driver`]), and the way to the experimental
//! Explorer styling, which has its own place in Aesthetics.
//!
//! The switch is on when the readings are wanted and the driver is there.
//! Turned on without it, the driver is installed first, with one
//! administrator prompt; a no to the prompt turns the switch back.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

use vanta_core::settings::Settings;
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::{Toggle, WeakToggle};
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

/// The processor's row.
pub const PROCESSOR: &str = "Processor temperature and power";
/// The group's name, and the page it is on: where a card without the
/// processor's temperature leads.
pub const PAGE: &str = "General";

/// How installing the driver went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    Done,
    /// The person said no to the prompt.
    Declined,
    Failed,
}

/// The driver on this computer (tests: a stand-in).
pub trait Driver: Send + Sync {
    fn there(&self) -> bool;
    /// Installs it; blocks, with an administrator prompt.
    fn install(&self) -> Installed;
}

struct PawnIo;

impl Driver for PawnIo {
    fn there(&self) -> bool {
        crate::driver::installed()
    }

    fn install(&self) -> Installed {
        use crate::elevated::{ask, Asked, Exit, Operation};
        let Some(dir) = vanta_core::paths::data_dir() else {
            return Installed::Failed;
        };
        match ask(&dir, vec![Operation::InstallDriver]) {
            Asked::Ended(Exit::Done) => Installed::Done,
            Asked::Declined => Installed::Declined,
            other => {
                crate::log::error("the processor's driver", &format!("{other:?}"));
                Installed::Failed
            }
        }
    }
}

static DRIVER: Mutex<Option<Arc<dyn Driver>>> = Mutex::new(None);

/// Tests: what stands in for the driver (none: PawnIO).
pub fn use_fake(driver: Option<Arc<dyn Driver>>) {
    *DRIVER.lock().unwrap_or_else(PoisonError::into_inner) = driver;
    STATE.with(|s| *s.borrow_mut() = State::default());
}

fn driver() -> Arc<dyn Driver> {
    DRIVER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Arc::new(PawnIo))
}

/// The row, while its window lasts (kept by the page).
struct Shown {
    cx: Rc<Context>,
    row: SettingRow,
    toggle: WeakToggle,
}

#[derive(Default)]
struct State {
    shown: Weak<Shown>,
    installing: bool,
    failed: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn stored() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

/// What the row says under its name.
fn caption(on: bool, there: bool, installing: bool) -> &'static str {
    if installing {
        "Installing PawnIO…"
    } else if !there {
        "Windows gives them to no program. Turning this on installs PawnIO, a small driver that reads them."
    } else if on {
        "Read by PawnIO, a small driver: Windows gives them to no program."
    } else {
        "Windows gives them to no program. PawnIO, a small driver on this PC, reads them."
    }
}

fn note() -> Option<Note> {
    STATE.with(|s| s.borrow().failed).then(|| Note {
        level: Level::Danger,
        text: tr("PawnIO was not installed. Try again.").to_owned(),
    })
}

/// The readings follow what is saved (VANTA starts, or it changed).
pub fn follow() {
    crate::sensors::use_driver(stored().cpu_driver);
}

/// Saves whether the readings are wanted; what reads follows.
fn want(on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    if s.cpu_driver != on {
        s.cpu_driver = on;
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            super::toasts::unsaved("the processor's driver", &e);
        }
    }
    follow();
    super::alert_watch::forget();
}

/// The switch turned.
fn change(on: bool) {
    if STATE.with(|s| s.borrow().installing) {
        // It says what is on its way.
        say(true);
        return;
    }
    STATE.with(|s| s.borrow_mut().failed = false);
    let driver = driver();
    if !on || driver.there() {
        want(on);
        say(on);
        return;
    }
    let Some(poster) = STATE
        .with(|s| s.borrow().shown.upgrade())
        .and_then(|s| s.cx.ui.poster().ok())
    else {
        return;
    };
    STATE.with(|s| s.borrow_mut().installing = true);
    say(true);
    let started = std::thread::Builder::new()
        .name("vanta-driver".into())
        .spawn(move || {
            let how = driver.install();
            poster.post(move || installed(how));
        });
    if let Err(e) = started {
        crate::log::error("the processor's driver", &e);
        installed(Installed::Failed);
    }
}

/// The driver's setup ended.
fn installed(how: Installed) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.installing = false;
        s.failed = how == Installed::Failed;
    });
    let on = how == Installed::Done;
    want(on);
    say(on);
}

/// The row says what is so now; `on` is what the switch shows.
fn say(on: bool) {
    let Some(s) = STATE.with(|s| s.borrow().shown.upgrade()) else {
        return;
    };
    let installing = STATE.with(|s| s.borrow().installing);
    let text = caption(on, driver().there(), installing);
    let mut done = s.row.set_text(tr(PROCESSOR), Some(tr(text)));
    if let Some(t) = s.toggle.upgrade().filter(|t| t.is_on() != on) {
        done = done.and_then(|()| t.set_on(on));
    }
    if let Err(e) = done {
        crate::log::error("the processor's driver", &e);
    }
    if s.row.note() != note() {
        let row = s.row.clone();
        s.cx.change_tree(move |tree| {
            if let Err(e) = row.set_note(tree, note(), false) {
                crate::log::error("the processor's driver", &e);
            }
        });
    }
}

/// Builds the group into the General page.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let name = "Optional components";
    let title = Label::new(&cx, b.tree(), tr(name), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);

    let installing = STATE.with(|s| s.borrow().installing);
    let there = driver().there();
    let on = installing || (stored().cpu_driver && there);
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
    toggle.on_change(change);
    let (weak, node) = (toggle.downgrade(), toggle.node());
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(PROCESSOR),
        Some(tr(caption(on, there, installing))),
        Trailing::Toggle(toggle),
    )?
    .noted(b.tree(), None)?;
    row.set_note(b.tree(), note(), false)?;
    let styling = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(STYLING),
        Some(tr("Looks for the Start menu, quick settings, File Explorer and the Settings app. It is in Aesthetics.")),
        Trailing::Chevron,
    )?;
    styling.on_invoke(|| super::conflicts::reach("Aesthetics", STYLING));
    index.add(
        PROCESSOR,
        arabic(PROCESSOR),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: row.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(node),
        },
    );
    let section = Rc::new(Shown {
        cx: Rc::clone(&cx),
        row: row.clone(),
        toggle: weak,
    });
    let group = SettingGroup::new(&cx, b.tree(), tr(name), vec![row, styling])?;
    b.tree().append(column, group.node());
    b.live(group);
    STATE.with(|s| s.borrow_mut().shown = Rc::downgrade(&section));
    b.keep(section);
    Ok(())
}

/// The experimental styling's row in Aesthetics, by its name there.
const STYLING: &str = "Experimental Explorer styling";
