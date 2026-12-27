//! The clean desktop (`07` P3.6; the Aesthetics page's Desktop section,
//! `04` S7): what the desktop shows over its background, as 0.1.0 offered
//! it. Its icons, shown or hidden as the desktop's own menu does it; a
//! double click on an empty spot that hides them and brings them back
//! ([`super::mouse`], while VANTA runs); the shortcut arrows
//! (0.1.0's: the machine's "29" icon made see-through, through the
//! elevated task; Explorer draws them again once it starts again); and the
//! names under the icons (the desktop folder view's own flag). The arrows
//! and the names go through the ledger (`01` §7), so Undo and Reset put
//! them back. One group, built in both places the plan puts it.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::ledger::migrate::shortcut_arrows;
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{self, Change, Edit, Ledger, System, Target, Value};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use crate::i18n::tr;

/// The ledger's source for the arrows (0.1.0's, so its change and VANTA's
/// are one).
pub const ARROWS: &str = "look:arrows";
/// The ledger's source for the names under the icons.
pub const NAMES: &str = "look:iconNames";

const ICONS: &str = "Icons on the desktop";
const ICONS_CAPTION: &str = "As the desktop's own menu shows or hides them.";
const DOUBLE: &str = "Double-click hides the icons";
const DOUBLE_CAPTION: &str =
    "Hides the icons, and brings them back, when an empty spot of the desktop is double-clicked while VANTA runs.";
const ARROWS_ROW: &str = "Shortcut arrows";
const ARROWS_CAPTION: &str =
    "The small arrow on every shortcut, for every account on this PC; it can be undone.";
const NAMES_ROW: &str = "Names under the icons";
const NAMES_CAPTION: &str = "The name under each icon on the desktop.";
/// The names' caption when Windows could not say whether they show.
const NAMES_UNKNOWN: &str = "Windows could not say whether the names show.";
/// How long Explorer may take to hide or show the icons once asked.
const ICONS_TAKE: Duration = Duration::from_millis(300);

/// What the desktop shows (tests give it in place of Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    pub icons: bool,
    pub arrows: bool,
    /// `None`: Windows could not be asked (Explorer is not running).
    pub names: Option<bool>,
}

/// A change made to the desktop (tests keep them in place of making them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gave {
    Icons(bool),
    Arrows(bool),
    Names(bool),
}

/// What a change of the arrows or the names came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The arrows changed: Explorer draws them once it starts again.
    Explorer,
    /// Windows' prompt was declined: the arrows are as they were.
    Declined,
    /// It did not happen, and why.
    Failed(String),
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    rebuild: Option<Rc<dyn Fn(bool)>>,
    given: Option<Now>,
    gave: Vec<Gave>,
    /// What the desktop shows, read once a window (and after a change).
    now: Option<Now>,
    /// Whether the names show, as Explorer said the last time; a thread is
    /// asking it again; and it is to be asked once more after that.
    names: Option<bool>,
    asking: bool,
    ask_again: bool,
    /// The names' rows as built, which their pages keep.
    rows: Vec<Weak<NamesRow>>,
    /// The change of the arrows or the names being made.
    busy: Option<Gave>,
    /// What the change said when Windows did not take it.
    outcome: Option<Outcome>,
    /// The arrows as Explorer draws them: read once, and again after
    /// Restart Explorer (Explorer draws a change once it starts again).
    drawn: Option<bool>,
}

/// The names' row and its switch: they follow Explorer's answer where they
/// are, the page not made again for it.
struct NamesRow {
    row: SettingRow,
    switch: Toggle,
}

impl NamesRow {
    fn follow(&self, names: Option<bool>) -> Result<()> {
        if let Some(on) = names {
            self.switch.set_on(on)?;
        }
        let caption = names_caption(names, false);
        self.row.set_text(tr(NAMES_ROW), Some(tr(caption)))?;
        self.row.set_enabled(names.is_some())
    }
}

/// What the names' row says: `names` as Explorer said, `asking` it now.
fn names_caption(names: Option<bool>, asking: bool) -> &'static str {
    if names.is_some() || asking {
        NAMES_CAPTION
    } else {
        NAMES_UNKNOWN
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Builds the window again from any thread (a double click on the
/// desktop); kept by the last window built, until the app lets the UI go
/// ([`let_go`]: it holds the UI thread's queue).
static POSTER: std::sync::Mutex<Option<vanta_ui::ui::Poster>> = std::sync::Mutex::new(None);

/// The window opens: Windows is read again, and what a change said is
/// forgotten.
pub fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.now = None;
        s.outcome = None;
    });
}

/// From now on the group reads `given` in place of Windows and changes
/// nothing (none: Windows again): tests and the gate's pictures.
pub fn use_windows(given: Option<Now>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.given = given;
        s.gave.clear();
        s.now = None;
        s.names = None;
        s.outcome = None;
    });
}

/// What the group changed so far (tests).
pub fn gave() -> Vec<Gave> {
    STATE.with(|s| s.borrow().gave.clone())
}

/// Whether a change of the arrows or the names is being made.
pub fn busy() -> bool {
    STATE.with(|s| s.borrow().busy.is_some())
}

/// The app lets its UI go: the poster goes with it, so a UI made later on
/// the same thread can make its own queue.
pub fn let_go() {
    POSTER.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// The icons were shown or hidden outside the page (the desktop's double
/// click): the window reads Windows again. From any thread.
pub fn icons_changed() {
    let poster = POSTER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(poster) = poster {
        poster.post(|| {
            let given = STATE.with(|s| s.borrow().given.is_some());
            let follow = move || {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    match s.now.as_mut() {
                        Some(now) if !given => {
                            now.icons = crate::aesthetics::desktop_icons_shown();
                        }
                        _ => s.now = None,
                    }
                });
                rebuild(false);
            };
            // Explorer was only just asked: what Windows keeps may still
            // be the old state.
            let later = Ui::current().filter(|_| !given);
            if !later.is_some_and(|ui| ui.after(ICONS_TAKE, follow).is_ok()) {
                follow();
            }
        });
    }
}

/// The settings window gives what builds the group's pages again: both, or
/// (true) only the one that is not shown.
pub fn on_rebuild(f: impl Fn(bool) + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

fn rebuild(other: bool) {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f(other);
    }
}

/// What the desktop shows now; the names as Explorer said last, asked anew
/// ([`ask_names`]).
fn read(ui: &Rc<Ui>) -> Now {
    if let Some(g) = STATE.with(|s| s.borrow().given) {
        return g;
    }
    ask_names(ui);
    Now {
        icons: crate::aesthetics::desktop_icons_shown(),
        arrows: Windows.read(&shortcut_arrows()) == Ok(Value::Missing),
        names: STATE.with(|s| s.borrow().names),
    }
}

/// Asks Explorer, on a thread, whether the names show: one that hangs (a
/// network drive that does not answer) must not take VANTA with it. The
/// rows follow what it says.
fn ask_names(ui: &Rc<Ui>) {
    let waits = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ask_again = s.asking;
        std::mem::replace(&mut s.asking, true)
    });
    if waits {
        return;
    }
    let started = ui.poster().map_err(|e| e.to_string()).and_then(|poster| {
        let ask = move || {
            let names = match Windows.read(&Target::IconNames) {
                Ok(Value::Flag { on }) => Some(on),
                _ => None,
            };
            poster.post(move || said_names(names));
        };
        let thread = std::thread::Builder::new().name("vanta-icon-names".into());
        thread.spawn(ask).map_err(|e| e.to_string())
    });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().asking = false);
        crate::log::error("desktop", &e);
    }
}

/// Explorer said whether the names show (none: it could not be asked).
fn said_names(names: Option<bool>) {
    let (again, rows) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.asking = false;
        s.names = names;
        s.rows.retain(|r| r.strong_count() > 0);
        // Tests' stand-in answers for itself, and a change being made is
        // read again once it is done.
        let mut rows = Vec::new();
        if s.given.is_none() && s.busy.is_none() {
            if let Some(now) = s.now.as_mut() {
                now.names = names;
            }
            rows.extend(s.rows.iter().filter_map(Weak::upgrade));
        }
        (std::mem::take(&mut s.ask_again), rows)
    });
    for row in rows {
        if let Err(e) = row.follow(names) {
            crate::log::error("desktop", &e);
        }
    }
    if let Some(ui) = Ui::current().filter(|_| again) {
        ask_names(&ui);
    }
}

/// Whether the double click is chosen.
fn double_chosen() -> bool {
    vanta_core::paths::data_dir()
        .is_some_and(|d| vanta_core::settings::load_settings(&d).tweak_desktop_double)
}

/// Saves the double click's choice; it follows at once, and the other page
/// that has the switch with it.
fn set_double(on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    s.tweak_desktop_double = on;
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("desktop", &e);
    }
    super::extras::follow();
    rebuild_later(true);
}

/// Shows or hides the desktop's icons, when they are not as `on` asks.
fn set_icons(on: bool) {
    let given = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(g) = s.given.as_mut() else {
            return false;
        };
        g.icons = on;
        s.gave.push(Gave::Icons(on));
        true
    });
    if !given && crate::aesthetics::desktop_icons_shown() != on {
        crate::aesthetics::toggle_desktop_icons();
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.now.as_mut() {
            // Explorer follows in its own time: read now, Windows would
            // still say the old state.
            Some(now) if !given => now.icons = on,
            _ => s.now = None,
        }
    });
    rebuild_later(true);
}

/// The ledger's step that makes `target` hold `value` under `source`, or
/// takes back what VANTA did when that gives what is asked.
fn edit(book: &Ledger, source: &str, target: Target, value: Value, back: bool) -> Edit {
    if back && book.has(source) {
        Edit::Undo {
            source: source.to_owned(),
        }
    } else {
        Edit::Apply {
            source: source.to_owned(),
            changes: vec![Change { target, value }],
        }
    }
}

/// Shows or hides the shortcut arrows (`arrows`) or the names under the
/// icons, on a thread: the arrows need Windows' prompt.
fn change(what: Gave) {
    let (ui, given) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.upgrade(), s.given.is_some())
    });
    if given {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.gave.push(what);
            if let Some(g) = s.given.as_mut() {
                match what {
                    Gave::Arrows(on) => g.arrows = on,
                    Gave::Names(on) => g.names = Some(on),
                    Gave::Icons(on) => g.icons = on,
                }
            }
            s.now = None;
        });
        rebuild_later(false);
        return;
    }
    let (Some(poster), Some(dir)) = (
        ui.and_then(|u| u.poster().ok()),
        vanta_core::paths::data_dir(),
    ) else {
        return;
    };
    STATE.with(|s| s.borrow_mut().busy = Some(what));
    let started = std::thread::Builder::new()
        .name("vanta-clean-desktop".into())
        .spawn(move || {
            let outcome = match std::env::current_exe() {
                Ok(exe) => make(&exe, &dir, what),
                Err(e) => Some(Outcome::Failed(e.to_string())),
            };
            poster.post(move || {
                if let Some(Outcome::Failed(why)) = &outcome {
                    crate::log::error("desktop", why);
                }
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.busy = None;
                    s.now = None;
                    if let (Gave::Names(on), None) = (what, &outcome) {
                        s.names = Some(on);
                    }
                    // Explorer's change is said from what it draws.
                    s.outcome = outcome.filter(|o| *o != Outcome::Explorer);
                });
                rebuild(false);
                super::changed::elsewhere();
            });
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = None);
        crate::log::error("desktop", &e);
    }
    // The banner says a change is being made, the switches wait.
    rebuild_later(false);
}

/// Shows or hides the arrows or the names through the ledger in `dir`,
/// `exe` running the elevated task (the arrows need Windows' prompt).
/// Blocks: call it off the UI thread. `None`: done, nothing more to say.
pub fn make(exe: &std::path::Path, dir: &std::path::Path, what: Gave) -> Option<Outcome> {
    let blank = match what {
        Gave::Arrows(false) => match crate::aesthetics::no_arrow() {
            Some(b) => Some(b),
            None => {
                return Some(Outcome::Failed(
                    "the see-through icon could not be written".into(),
                ))
            }
        },
        _ => None,
    };
    let _held = ledger::lock();
    let mut sys = crate::elevated::AppSystem::new(exe, dir);
    let book = match Ledger::open(dir, &sys) {
        Ok(b) => b,
        Err(e) => return Some(Outcome::Failed(e)),
    };
    let step = match what {
        Gave::Arrows(on) => edit(
            &book,
            ARROWS,
            shortcut_arrows(),
            blank.as_deref().map_or(Value::Missing, Value::sz),
            on,
        ),
        Gave::Names(on) => edit(&book, NAMES, Target::IconNames, Value::Flag { on }, on),
        Gave::Icons(_) => return None,
    };
    let mut book = book;
    let failed = book.edit(&mut sys, &[step]);
    match failed.first() {
        Some(f) if f.why == crate::elevated::DECLINED => Some(Outcome::Declined),
        Some(f) => Some(Outcome::Failed(f.why.clone())),
        None if matches!(what, Gave::Arrows(_)) => {
            crate::aesthetics::refresh_icons();
            Some(Outcome::Explorer)
        }
        None => None,
    }
}

/// The pages built again ([`on_rebuild`]) once the input the window is
/// handling is done.
fn rebuild_later(other: bool) {
    let ui = STATE.with(|s| s.borrow().ui.upgrade());
    if let Some(poster) = ui.and_then(|ui| ui.poster().ok()) {
        poster.post(move || rebuild(other));
    }
}

/// Restarts Explorer with its icon cache deleted (the arrows' banner), on a
/// thread: a plain restart keeps the arrow put back see-through. Windows
/// is read again once Explorer is back. Tests' stand-in for Windows has
/// none to restart.
fn restart_explorer() {
    let (ui, given) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.outcome = None;
        s.drawn = None;
        (s.ui.upgrade(), s.given.is_some())
    });
    let poster = ui.and_then(|u| u.poster().ok());
    match poster {
        Some(poster) if !given => {
            let started = std::thread::Builder::new()
                .name("vanta-explorer".into())
                .spawn(move || {
                    vanta_core::tweaks::restart_explorer_afresh();
                    poster.post(|| {
                        STATE.with(|s| s.borrow_mut().now = None);
                        rebuild(false);
                    });
                });
            if let Err(e) = started {
                crate::log::error("desktop", &e);
            }
        }
        _ => STATE.with(|s| s.borrow_mut().now = None),
    }
    rebuild_later(false);
}

/// A row of the group: its name, its row and its control (the pages index
/// them).
pub type Spot = (&'static str, NodeId, NodeId);

/// Builds the group into `column`: under a heading named `name` when
/// `heading` (the Desktop page), else under the section's own title (the
/// Aesthetics page). Returns its rows, for the page's search.
pub fn build(b: &mut Builder, column: NodeId, name: &str, heading: bool) -> Result<Vec<Spot>> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    if let Ok(poster) = cx.ui.poster() {
        *POSTER.lock().unwrap_or_else(|e| e.into_inner()) = Some(poster);
    }
    let now = match STATE.with(|s| s.borrow().now) {
        Some(n) => n,
        None => {
            let n = read(&cx.ui);
            STATE.with(|s| s.borrow_mut().now = Some(n));
            n
        }
    };
    let (busy, outcome, drawn, asking) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let drawn = *s.drawn.get_or_insert(now.arrows);
        (s.busy, s.outcome.clone(), drawn, s.asking)
    });

    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, holder);
    if heading {
        let label = Label::new(&cx, b.tree(), tr(name), Style::BODY_STRONG, TEXT_PRIMARY).heading();
        b.tree().append(holder, label.node());
        b.still(label);
    }
    // Only the arrows need Windows' prompt; the names change at once.
    let said = match (busy, outcome) {
        (Some(Gave::Arrows(_)), _) => Some((
            Tone::Info,
            "Changing the shortcut arrows. Windows may ask you to allow it.",
            None,
        )),
        (Some(_), _) => None,
        (None, Some(Outcome::Declined)) => Some((
            Tone::Warn,
            "Windows' permission prompt was declined, so the shortcut arrows were left as they were.",
            None,
        )),
        // Windows' own words are in the log: not mixed into the sentence.
        (None, Some(Outcome::Failed(_))) => {
            Some((Tone::Warn, "Windows did not take the change.", None))
        }
        (None, _) if drawn != now.arrows => Some((
            Tone::Info,
            "The shortcut arrows change once Explorer starts again, which closes its folder windows.",
            Some("Restart Explorer"),
        )),
        (None, _) => None,
    };
    if let Some((tone, text, action)) = said {
        let banner = Banner::new(&cx, b.tree(), tone, tr(text), action.map(tr))?;
        b.tree().append(holder, banner.node());
        if let Some(button) = banner.action() {
            button.on_invoke(restart_explorer);
        }
        b.live(banner);
    }

    let icons = Toggle::new(&cx, b.tree(), "")?.on(now.icons);
    icons.on_change(set_icons);
    let double = Toggle::new(&cx, b.tree(), "")?.on(double_chosen());
    double.on_change(set_double);
    let arrows = Toggle::new(&cx, b.tree(), "")?.on(now.arrows);
    arrows.on_change(|on| change(Gave::Arrows(on)));
    let names = Toggle::new(&cx, b.tree(), "")?.on(now.names.unwrap_or(true));
    names.on_change(|on| change(Gave::Names(on)));

    let mut rows = Vec::new();
    let mut spots = Vec::new();
    for (row_name, caption, toggle, enabled) in [
        (ICONS, ICONS_CAPTION, &icons, true),
        (DOUBLE, DOUBLE_CAPTION, &double, true),
        (ARROWS_ROW, ARROWS_CAPTION, &arrows, busy.is_none()),
        (
            NAMES_ROW,
            names_caption(now.names, asking),
            &names,
            busy.is_none() && now.names.is_some(),
        ),
    ] {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(row_name),
            Some(tr(caption)),
            Trailing::Toggle(toggle.clone()),
        )?;
        if !enabled {
            row.set_enabled(false)?;
        }
        spots.push((row_name, row.node(), toggle.node()));
        rows.push(row);
    }
    if let Some(row) = rows.last().cloned() {
        let shown = Rc::new(NamesRow {
            row,
            switch: names.clone(),
        });
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.rows.retain(|r| r.strong_count() > 0);
            s.rows.push(Rc::downgrade(&shown));
        });
        b.keep(shown);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(name), rows)?;
    b.tree().append(holder, group.node());
    b.live(group);
    b.keep(Rc::new((icons, double, arrows, names)));
    Ok(spots)
}
