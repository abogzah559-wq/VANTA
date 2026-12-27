//! "Start with Windows" (`07` P8): the user's sign-in task
//! ([`vanta_core::sign_in`]), read and changed on a thread, as the Task
//! Scheduler answers in its own time.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::{Toggle, WeakToggle};
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result as WinResult;

use crate::i18n::tr;

/// The row's name.
pub const NAME: &str = "Start with Windows";

/// Windows' side of it (tests: a stand-in).
pub trait Keeper: Send + Sync {
    fn starts(&self) -> Result<bool, String>;
    fn set(&self, on: bool) -> Result<(), String>;
}

struct Windows;

impl Keeper for Windows {
    fn starts(&self) -> Result<bool, String> {
        vanta_core::sign_in::starts()
    }

    fn set(&self, on: bool) -> Result<(), String> {
        vanta_core::sign_in::set(on)
    }
}

static KEEPER: Mutex<Option<Arc<dyn Keeper>>> = Mutex::new(None);

/// Tests: what stands in for Windows (none: Windows).
pub fn use_fake(keeper: Option<Arc<dyn Keeper>>) {
    *KEEPER.lock().unwrap_or_else(PoisonError::into_inner) = keeper;
    SHOWN.with(|s| *s.borrow_mut() = Shown::default());
}

fn keeper() -> Arc<dyn Keeper> {
    KEEPER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| Arc::new(Windows))
}

/// What went wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    /// Windows refused the last change.
    Refused,
    /// Windows did not say how it is.
    Unread,
}

#[derive(Default)]
struct Shown {
    /// As last read, or asked for since: the switch shows it at once when
    /// the page is built again.
    on: Option<bool>,
    /// As Windows had it last.
    read: Option<bool>,
    trouble: Option<Trouble>,
    row: Option<Row>,
}

/// The row, while its window lasts: held weakly, as the switch is.
struct Row {
    cx: std::rc::Weak<Context>,
    toggle: WeakToggle,
    row: std::rc::Weak<SettingRow>,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
}

impl Trouble {
    fn note(self) -> Note {
        match self {
            Trouble::Refused => Note {
                level: Level::Danger,
                text: tr("Windows did not allow the change. Try again.").to_owned(),
            },
            Trouble::Unread => Note {
                level: Level::Warn,
                text: tr("Windows didn't say how it is now. Open this page again.").to_owned(),
            },
        }
    }
}

/// Whether VANTA starts with Windows, as far as it is known: as it was
/// read `now`, else as Windows just took what was `asked`, else as it was
/// `before`; and what went wrong.
fn known(
    asked: Option<bool>,
    changed: &Option<Result<(), String>>,
    now: &Result<bool, String>,
    before: Option<bool>,
) -> (Option<bool>, Option<Trouble>) {
    match (now, changed) {
        (Ok(on), Some(Err(_))) => (Some(*on), Some(Trouble::Refused)),
        (Ok(on), _) => (Some(*on), None),
        (Err(_), Some(Ok(()))) => (asked, None),
        (Err(_), Some(Err(_))) => (before, Some(Trouble::Refused)),
        (Err(_), None) => (before, Some(Trouble::Unread)),
    }
}

/// The row: its nodes, and the switch's for the keyboard.
pub fn row(b: &mut Builder) -> WinResult<(SettingRow, NodeId)> {
    let cx = Rc::clone(b.cx());
    let (on, note) = SHOWN.with(|s| {
        let s = s.borrow();
        (s.on.unwrap_or(false), s.trouble.map(Trouble::note))
    });
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
    toggle.on_change(change);
    let weak = toggle.downgrade();
    let node = toggle.node();
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(NAME),
        Some(tr("VANTA waits next to the clock when you sign in.")),
        Trailing::Toggle(toggle),
    )?
    .noted(b.tree(), None)?;
    row.set_note(b.tree(), note, false)?;
    let kept = Rc::new(row.clone());
    SHOWN.with(|s| {
        s.borrow_mut().row = Some(Row {
            cx: Rc::downgrade(&cx),
            toggle: weak,
            row: Rc::downgrade(&kept),
        });
    });
    b.keep(kept);
    ask(None);
    Ok((row, node))
}

/// The switch turned.
fn change(on: bool) {
    SHOWN.with(|s| s.borrow_mut().on = Some(on));
    ask(Some(on));
}

/// Changes it, when asked to, then reads it, on a thread: one at a time,
/// and of several changes the last.
fn ask(set: Option<bool>) {
    static ONE: Mutex<()> = Mutex::new(());
    static LAST: AtomicU64 = AtomicU64::new(0);
    let poster = SHOWN.with(|s| {
        let s = s.borrow();
        s.row.as_ref()?.cx.upgrade()?.ui.poster().ok()
    });
    let Some(poster) = poster else {
        return;
    };
    let keeper = keeper();
    let turn = match set {
        Some(_) => LAST.fetch_add(1, Ordering::AcqRel) + 1,
        None => LAST.load(Ordering::Acquire),
    };
    let started = std::thread::Builder::new()
        .name("vanta-sign-in".into())
        .spawn(move || {
            let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
            // Turned again since: that one says how it is.
            if LAST.load(Ordering::Acquire) != turn {
                return;
            }
            let changed = set.map(|on| keeper.set(on));
            let now = keeper.starts();
            poster.post(move || deliver(set, changed, now));
        });
    if let Err(e) = started {
        crate::log::error("start with Windows", &e);
    }
}

fn deliver(asked: Option<bool>, changed: Option<Result<(), String>>, now: Result<bool, String>) {
    if let Some(Err(e)) = &changed {
        crate::log::error("start with Windows", e);
    }
    if let Err(e) = &now {
        crate::log::error("start with Windows", e);
    }
    let before = SHOWN.with(|s| s.borrow().read);
    let (known, mut trouble) = known(asked, &changed, &now, before);
    let on = known.unwrap_or(false);
    // What could not be read is not saved.
    let sure = now.is_ok() || matches!(changed, Some(Ok(())));
    if changed.is_some() && sure {
        if let Some(dir) = vanta_core::paths::data_dir() {
            let mut s = vanta_core::settings::load_settings(&dir);
            if s.autostart_enabled != on {
                s.autostart_enabled = on;
                if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
                    super::toasts::unsaved("start with Windows", &e);
                }
            }
        }
    }
    let shown = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        (s.on, s.read) = (known, known);
        // Read again only, a refusal is still what the last change got.
        if changed.is_none() && s.trouble == Some(Trouble::Refused) {
            trouble = s.trouble;
        }
        s.trouble = trouble;
        let r = s.row.as_ref()?;
        Some((
            r.cx.upgrade()?,
            r.toggle.upgrade()?,
            r.row.upgrade()?,
            trouble.map(Trouble::note),
        ))
    });
    let Some((cx, toggle, row, note)) = shown else {
        return;
    };
    if toggle.is_on() != on {
        if let Err(e) = toggle.set_on(on) {
            crate::log::error("start with Windows", &e);
        }
    }
    if row.note() != note {
        cx.change_tree(move |tree| {
            if let Err(e) = row.set_note(tree, note, false) {
                crate::log::error("start with Windows", &e);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A task the scheduler did not answer about was shown as off, and
    /// saved so.
    #[test]
    fn what_windows_does_not_say_is_not_taken_for_off() {
        let silent = || Err::<bool, String>("the scheduler is busy".into());
        let refused = || Some(Err::<(), String>("access denied".into()));
        let (on, off) = (Some(true), Some(false));
        assert_eq!(
            known(None, &None, &silent(), on),
            (on, Some(Trouble::Unread))
        );
        assert_eq!(
            known(None, &None, &silent(), None),
            (None, Some(Trouble::Unread))
        );
        // Windows took the change, whatever it says after it.
        assert_eq!(known(on, &Some(Ok(())), &silent(), off), (on, None));
        assert_eq!(
            known(on, &refused(), &silent(), off),
            (off, Some(Trouble::Refused))
        );
        // What it says counts.
        assert_eq!(
            known(on, &refused(), &Ok(false), None),
            (off, Some(Trouble::Refused))
        );
        assert_eq!(known(off, &Some(Ok(())), &Ok(true), None), (on, None));
    }
}
