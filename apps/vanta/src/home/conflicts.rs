//! The conflicts table (`vanta_core::conflicts`, `07` P0) on the settings
//! window's rows: a row showing an option the table knows says, under its
//! line, each rule it is in, with the `warn` note "Conflicts with “…”"
//! and the rule's sentence, and a "Fix" button that reaches the other
//! option's row as the command palette does (when the window has one).
//! A switch a rule would block is greyed out while it is off, its note
//! saying why (`02` §8).
//!
//! What VANTA does now is read when a page with such rows is made, again
//! whenever one of the options the table knows is changed ([`changed`]) or
//! such a page is turned to ([`turned`]), and every five seconds while one
//! shows, which also reads the programs running (0.1.0's; only the table's
//! are looked for). Nothing is read while the window is closed, or shows a
//! page without such a row.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::sync::Mutex;
use std::time::Duration;

use vanta_core::conflicts::{self, Edge, Feature, Found, Now, Part, Party, Rule, RULES};
use vanta_ui::view::Builder;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::SettingRow;
use vanta_ui::widgets::{Context, Widget};
use windows::Win32::Foundation::RECT;

use crate::i18n::{tr, trf};
use crate::lock_ext::LockSafe;

/// How often the rows are checked again while their page shows.
const AGAIN: Duration = Duration::from_secs(5);

/// A row the table keeps up to date: the option it shows, and where the
/// window's index has it.
struct Watched {
    feature: Feature,
    row: SettingRow,
    page: &'static str,
    name: &'static str,
    /// Greyed out here (a rule would block it): given back here only.
    greyed: Cell<bool>,
    /// Its note has Fix.
    fixes: Cell<bool>,
}

/// One making of the settings window: its pages' watched rows (its view
/// keeps them).
struct Rows {
    /// The view's.
    cx: Rc<Context>,
    rows: RefCell<Vec<Watched>>,
    /// The pages made so far, by title: the row of an option whose page is
    /// not among them is still to come.
    made: RefCell<BTreeSet<&'static str>>,
    /// The table's programs that run, once a row asked.
    running: RefCell<Option<Vec<String>>>,
    /// The window's: reaches an option's row (its page, its English name),
    /// and which page shows.
    window: RefCell<Option<Window>>,
}

/// What the table asks of the settings window ([`wire`]).
#[derive(Clone)]
struct Window {
    reach: Rc<dyn Fn(&'static str, &'static str)>,
    make: Rc<dyn Fn(&'static str)>,
    shows: Rc<dyn Fn() -> Option<&'static str>>,
}

impl Rows {
    fn running(&self) -> Vec<String> {
        self.running
            .borrow_mut()
            .get_or_insert_with(running)
            .clone()
    }

    /// Where `feature`'s row is: its page and English name.
    fn at(&self, feature: Feature) -> Option<(&'static str, &'static str)> {
        self.rows
            .borrow()
            .iter()
            .find(|w| w.feature == feature)
            .map(|w| (w.page, w.name))
    }
}

/// The page that shows `feature`'s row; none while no page does.
fn page_of(feature: Feature) -> Option<&'static str> {
    match feature {
        Feature::Bar
        | Feature::BarPosition
        | Feature::FreeClock
        | Feature::WidgetsPanel
        | Feature::ExplorerStyling => Some("Aesthetics"),
        Feature::Shortcut(_) => Some("Shortcuts"),
        Feature::Tweak(_) | Feature::TaskbarForFull | Feature::SeeThrough => Some("Tweaks"),
        Feature::OverlayPlace => Some("Overlay"),
    }
}

thread_local! {
    /// The rows of the pages made last (their view keeps them).
    static SHOWN: RefCell<Weak<Rows>> = RefCell::default();
    static CHECKS: Cell<u64> = const { Cell::new(0) };
}

/// How many times this thread checked rows (for tests).
pub fn checks() -> u64 {
    CHECKS.get()
}

/// Starts the watched rows of the settings window's pages, before any is
/// made: those made before are let go with their view. They are checked
/// again every few seconds while their page shows.
pub fn begin(b: &mut Builder) {
    let rows = Rc::new(Rows {
        cx: Rc::clone(b.cx()),
        rows: RefCell::default(),
        made: RefCell::default(),
        running: RefCell::default(),
        window: RefCell::default(),
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&rows));
    later(Rc::downgrade(&rows));
    b.keep(rows);
}

/// The page titled `page` goes, or is about to be made (again): its rows
/// are watched no more.
pub fn leave(page: &str) {
    if let Some(rows) = shown() {
        rows.rows.borrow_mut().retain(|w| w.page != page);
        rows.made.borrow_mut().remove(page);
    }
}

/// The page titled `page` is made: its rows show their notes before the
/// window first shows them (none comes in after, moving the rows under
/// it).
pub fn made(b: &mut Builder, page: &'static str) {
    let Some(rows) = shown().filter(|r| Rc::ptr_eq(&r.cx, &b.cx().view())) else {
        return;
    };
    rows.made.borrow_mut().insert(page);
    if rows.rows.borrow().iter().any(|w| w.page == page) {
        put(b.tree(), plan(&rows));
    }
}

/// Gives `row` room for its conflicts' note and keeps it up to date:
/// `feature` is the option it shows, `name` its English name in the
/// window's index on `page`. Before the row is shown.
pub fn row(
    b: &mut Builder,
    row: SettingRow,
    feature: Feature,
    page: &'static str,
    name: &'static str,
) -> windows::core::Result<SettingRow> {
    let named = trf("{}, {}", &[&tr("Fix"), &tr(name)]);
    let row = row.noted(b.tree(), Some((tr("Fix"), &named)))?;
    row.on_fix(move || fix(feature));
    // Pages made outside the settings window watch nothing.
    let Some(rows) = shown().filter(|r| Rc::ptr_eq(&r.cx, &b.cx().view())) else {
        return Ok(row);
    };
    rows.rows.borrow_mut().push(Watched {
        feature,
        row: row.clone(),
        page,
        name,
        greyed: Cell::new(false),
        fixes: Cell::new(false),
    });
    Ok(row)
}

/// Checks the rows again now: one of the options the table knows was
/// changed.
pub fn changed() {
    if let Some(rows) = shown() {
        check(&rows);
    }
}

/// Checks the rows again, the programs read first: the window shows
/// again.
pub fn opened() {
    if let Some(rows) = shown().filter(|r| seen(r)) {
        refresh(&rows);
    }
}

/// Another page shows: its rows are checked, the programs as they were read
/// last.
pub fn turned() {
    if let Some(rows) = shown().filter(|r| seen(r)) {
        check(&rows);
    }
}

/// The settings window's part, once it is built: `reach` shows an
/// option's row (its page and English name, as its index has them),
/// `make` makes a page, by its title, that is not made yet, `shows` says
/// which page shows (none: the window does not). All hold the window
/// weakly.
pub fn wire(
    reach: impl Fn(&'static str, &'static str) + 'static,
    make: impl Fn(&'static str) + 'static,
    shows: impl Fn() -> Option<&'static str> + 'static,
) {
    if let Some(rows) = shown() {
        *rows.window.borrow_mut() = Some(Window {
            reach: Rc::new(reach),
            make: Rc::new(make),
            shows: Rc::new(shows),
        });
    }
}

/// Whether the page that shows has one of `rows`.
fn seen(rows: &Rows) -> bool {
    let window = rows.window.borrow().clone();
    let page = window.and_then(|w| (w.shows)());
    page.is_some_and(|page| rows.rows.borrow().iter().any(|w| w.page == page))
}

fn shown() -> Option<Rc<Rows>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// Checks `rows` every [`AGAIN`], the programs read first, while a page of
/// theirs shows, until they are let go.
fn later(rows: Weak<Rows>) {
    let Some(ui) = vanta_ui::Ui::current() else {
        return;
    };
    let job = move || {
        let Some(me) = rows.upgrade() else {
            return;
        };
        if seen(&me) {
            refresh(&me);
        }
        later(Rc::downgrade(&me));
    };
    if let Err(e) = ui.after(AGAIN, job) {
        crate::log::error("conflicts", &e);
    }
}

/// Checks `rows` again, the programs read first (with no row, nothing
/// asks for them).
fn refresh(rows: &Rows) {
    *rows.running.borrow_mut() = None;
    check(rows);
}

/// The table's programs that run now (lower-case process names).
fn running() -> Vec<String> {
    let wanted = conflicts::programs();
    let mut reader = vanta_core::process_list::ProcessReader::default();
    reader
        .read()
        .map(|list| {
            let mut out: Vec<String> = Vec::new();
            for p in list {
                let name = p.name.to_ascii_lowercase();
                if wanted.contains(&name.as_str()) && !out.contains(&name) {
                    out.push(name);
                }
            }
            out
        })
        .unwrap_or_default()
}

/// What VANTA does now, as the table reads it.
pub fn now(running: Vec<String>) -> Now {
    let saved = vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default();
    let layout = super::bar_layout::Layout::from_settings(&saved);
    let screens = super::bar::monitors();
    let mut lefts: Vec<i32> = screens.iter().map(|(_, r)| r.left).collect();
    lefts.sort_unstable();
    // The main one is the first.
    let main_from_left = screens
        .first()
        .and_then(|(_, main)| lefts.iter().position(|&l| l == main.left))
        .map_or(0, |i| u8::try_from(i + 1).unwrap_or(0));
    let explorer = crate::shell_mods::explorer_offered().is_ok()
        && crate::shell_mods::explorer_only(&crate::shell_mods::load()).experimental;
    let tweaks = vanta_core::paths::data_dir()
        .map(|d| vanta_core::ledger::Ledger::sources_in(&d))
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s.strip_prefix("tweak:"))
        .filter_map(vanta_core::tweaks::catalog::find)
        .map(|t| t.id)
        .collect();
    let bar = super::bar::on();
    let free_clock = saved.clock.free && super::clock_free::supported();
    Now {
        bar,
        bar_edge: Some(if layout.top { Edge::Top } else { Edge::Bottom }),
        overlay: saved.overlay_enabled && !saved.overlay.in_games_only,
        overlay_place: saved.overlay.placed(),
        overlay_screen: saved.overlay.monitor,
        main_from_left,
        free_clock,
        // Only the clock there asks for it.
        tray: (free_clock && !bar).then(tray).flatten(),
        panel: crate::widgets::current().on,
        panel_side: Some(if crate::i18n::is_arabic() {
            Edge::Left
        } else {
            Edge::Right
        }),
        explorer_styling: explorer,
        taskbar_for_full: saved.tweak_hide_filled,
        see_through: saved.tweak_wheel_opacity,
        shortcuts: vanta_core::shortcut::ALL_ACTIONS
            .into_iter()
            .filter_map(|a| saved.shortcuts.get(a).map(|c| (a, c)))
            .collect(),
        tweaks,
        running,
    }
}

/// Windows' main taskbar and its notification area, as they were read
/// last, and whether a thread reads them now.
static TASKBAR: Mutex<(Option<(RECT, RECT)>, bool)> = Mutex::new((None, false));

/// Where Windows' notification area is, as it was read last. Windows'
/// taskbar is asked on a thread, and the rows are checked again when it
/// says something else: an Explorer that hangs would hold VANTA with it.
fn tray() -> Option<(Edge, Part)> {
    let (read, ask) = {
        let mut t = TASKBAR.lock_safe();
        (t.0, !std::mem::replace(&mut t.1, true))
    };
    if ask {
        ask_taskbar();
    }
    read.and_then(|(bar, tray)| tray_at(bar, tray))
}

fn ask_taskbar() {
    let poster = vanta_ui::Ui::current().and_then(|ui| ui.poster().ok());
    let ask = move || {
        let now = super::clock_free::main_area().and_then(|(bar, tray, _)| Some((bar, tray?)));
        let other = {
            let mut t = TASKBAR.lock_safe();
            t.1 = false;
            std::mem::replace(&mut t.0, now) != now
        };
        if let (true, Some(poster)) = (other, poster) {
            poster.post(changed);
        }
    };
    let thread = std::thread::Builder::new().name("vanta-conflicts-taskbar".into());
    if let Err(e) = thread.spawn(ask) {
        TASKBAR.lock_safe().1 = false;
        crate::log::error("conflicts", &e);
    }
}

/// Where Windows' notification area is on its taskbar: the taskbar's
/// edge (by its shape and side of its screen) and the third of it the
/// area's middle is in.
fn tray_at(bar: RECT, tray: RECT) -> Option<(Edge, Part)> {
    let screen = super::bar::monitors()
        .into_iter()
        .map(|(_, r)| r)
        .find(|r| {
            bar.left >= r.left && bar.right <= r.right && bar.top >= r.top && bar.bottom <= r.bottom
        })?;
    let wide = bar.right - bar.left >= bar.bottom - bar.top;
    let (edge, from, length, at) = if wide {
        let edge = if bar.top + bar.bottom > screen.top + screen.bottom {
            Edge::Bottom
        } else {
            Edge::Top
        };
        (
            edge,
            bar.left,
            bar.right - bar.left,
            (tray.left + tray.right) / 2,
        )
    } else {
        let edge = if bar.left + bar.right > screen.left + screen.right {
            Edge::Right
        } else {
            Edge::Left
        };
        (
            edge,
            bar.top,
            bar.bottom - bar.top,
            (tray.top + tray.bottom) / 2,
        )
    };
    if length <= 0 {
        return None;
    }
    let third = (at - from) * 3 / length;
    let part = match third {
        i32::MIN..=0 => Part::Start,
        1 => Part::Middle,
        _ => Part::End,
    };
    Some((edge, part))
}

/// A party's name in the UI's language: a program keeps its own.
fn name_of(p: Party) -> String {
    match p {
        Party::Program { name, .. } => name.to_owned(),
        _ => tr(p.name()).to_owned(),
    }
}

/// The note for `other` and the rule `f`.
fn note_of(other: Party, f: &Found) -> Note {
    Note {
        level: Level::Warn,
        text: trf("Conflicts with “{}”. {}", &[&name_of(other), &tr(f.says)]),
    }
}

/// The rule a row of `feature` shows, of those `found` now (`rules`
/// asked about `now`): its first, or the one that would block it were it
/// turned on; the other party, and whether the row is greyed out.
fn other_of(
    feature: Feature,
    now: &Now,
    found: &[Found],
    rules: &[Rule],
) -> Option<(Party, Found, bool)> {
    if let Some(&(other, f)) = conflicts::about(feature, found).first() {
        return Some((other, f, false));
    }
    conflicts::blocked_if_on_in(rules, now, feature).map(|(other, f)| (other, f, true))
}

/// What a row of `feature` shows: its note, whether its Fix shows (the
/// other option has a row here, `has_row`), and whether it is greyed out.
fn said(
    feature: Feature,
    now: &Now,
    found: &[Found],
    rules: &[Rule],
    has_row: &dyn Fn(Party) -> bool,
) -> (Option<Note>, bool, bool) {
    match other_of(feature, now, found, rules) {
        Some((other, f, grey)) => (Some(note_of(other, &f)), has_row(other), grey),
        None => (None, false, false),
    }
}

/// Puts each row's note as the table says now.
fn check(rows: &Rows) {
    if rows.rows.borrow().is_empty() {
        return;
    }
    CHECKS.set(CHECKS.get() + 1);
    let changes = plan(rows);
    // Nothing to change: the page is not laid out again for it.
    if changes.is_empty() {
        return;
    }
    rows.cx.change_tree(move |tree| put(tree, changes));
}

/// A row's note and Fix as the table says them.
struct Change {
    row: SettingRow,
    note: Option<Note>,
    fix: bool,
}

/// Each row's note and Fix that the table says otherwise now; a row a rule
/// would block is greyed out here (and given back).
fn plan(rows: &Rows) -> Vec<Change> {
    let now = now(rows.running());
    let found = conflicts::found_in(RULES, &now);
    // The row of a page not made yet counts: Fix makes the page.
    let has_row = |p: Party| match p {
        Party::Feature(f) => {
            rows.at(f).is_some()
                || page_of(f).is_some_and(|page| !rows.made.borrow().contains(page))
        }
        _ => false,
    };
    let watched = rows.rows.borrow();
    let mut changes = Vec::new();
    for w in watched.iter() {
        let (note, fix, grey) = said(w.feature, &now, &found, RULES, &has_row);
        if grey != w.greyed.get() {
            w.greyed.set(grey);
            if let Err(e) = w.row.set_enabled(!grey) {
                crate::log::error("conflicts", &e);
            }
        }
        if w.fixes.replace(fix) != fix || w.row.note() != note {
            changes.push(Change {
                row: w.row.clone(),
                note,
                fix,
            });
        }
    }
    changes
}

/// Puts the rows' notes as [`plan`] says.
fn put(tree: &mut vanta_ui::layout::Tree, changes: Vec<Change>) {
    for c in changes {
        // Its page may have gone since it was asked for.
        if !tree.contains(c.row.node()) {
            continue;
        }
        if let Err(e) = c.row.set_note(tree, c.note, c.fix) {
            crate::log::error("conflicts", &e);
        }
    }
}

/// Reaches the row of the option `feature`'s first rule names, as the
/// command palette does.
fn fix(feature: Feature) {
    let Some(rows) = shown() else {
        return;
    };
    let now = now(rows.running());
    let found = conflicts::found_in(RULES, &now);
    let Some((Party::Feature(other), _, _)) = other_of(feature, &now, &found, RULES) else {
        return;
    };
    if rows.at(other).is_none() {
        let window = rows.window.borrow().clone();
        if let (Some(w), Some(page)) = (window, page_of(other)) {
            (w.make)(page);
        }
    }
    if let Some((page, name)) = rows.at(other) {
        reach(page, name);
    }
}

/// Shows the row of the option named `name` on `page`, as the settings
/// window's index has them (what Fix does): its page, the row in view,
/// focused, flashed.
pub fn reach(page: &'static str, name: &'static str) {
    let window = shown().and_then(|r| r.window.borrow().clone());
    if let Some(w) = window {
        (w.reach)(page, name);
    }
}

/// The rows watched in the window that shows, with the note each shows
/// (tests).
pub fn notes() -> Vec<(Feature, Option<String>)> {
    shown()
        .map(|r| {
            r.rows
                .borrow()
                .iter()
                .map(|w| (w.feature, w.row.note().map(|n| n.text)))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::conflicts::{Effect, Who};

    const PANEL: Party = Party::Feature(Feature::WidgetsPanel);
    const CLOCK: Party = Party::Feature(Feature::FreeClock);

    fn on(_: &conflicts::Seen, _: Party, _: Party) -> bool {
        true
    }

    /// Both on and held by the rule.
    fn both(seen: &conflicts::Seen, _: Party, _: Party) -> bool {
        seen.now.panel && seen.now.free_clock
    }

    #[test]
    fn a_row_leads_to_the_other_only_when_the_window_has_its_row() {
        let rules = [Rule {
            a: Who::One(PANEL),
            b: Who::One(CLOCK),
            effect: Effect::Warns,
            says: "Both stand on the same part of the screen's edge and cover each other. Move one of them.",
            holds: on,
        }];
        let now = Now::default();
        let found = conflicts::found_in(&rules, &now);
        let both_rows = |p: Party| p == PANEL || p == CLOCK;
        let (note, fix, grey) = said(Feature::WidgetsPanel, &now, &found, &rules, &both_rows);
        assert_eq!(
            note.map(|n| (n.level, n.text)),
            Some((
                Level::Warn,
                "Conflicts with “Without the VANTA bar”. Both stand on the same part of the \
                 screen's edge and cover each other. Move one of them."
                    .to_owned()
            ))
        );
        assert!(fix && !grey);
        // The other's row: the same rule, naming this one.
        let (note, ..) = said(Feature::FreeClock, &now, &found, &rules, &both_rows);
        assert!(note
            .unwrap()
            .text
            .starts_with("Conflicts with “Widgets panel”."));
        // Its row not in this window: the note stays, without Fix.
        let (note, fix, _) = said(Feature::WidgetsPanel, &now, &found, &rules, &|p| p == PANEL);
        assert!(note.is_some() && !fix);
        // A row the rules don't name says nothing.
        assert_eq!(
            said(Feature::ExplorerStyling, &now, &found, &rules, &both_rows),
            (None, false, false)
        );
    }

    #[test]
    fn a_switch_a_rule_would_block_is_greyed_with_the_reason() {
        let rules = [Rule {
            a: Who::One(PANEL),
            b: Who::One(CLOCK),
            effect: Effect::Blocked,
            says: "Both are set to the same keys, and only one can have them. Give one other keys.",
            holds: both,
        }];
        let rows = |_: Party| true;
        // The clock on, the panel off: the panel's switch is greyed.
        let now = Now {
            free_clock: true,
            ..Now::default()
        };
        let found = conflicts::found_in(&rules, &now);
        let (note, fix, grey) = said(Feature::WidgetsPanel, &now, &found, &rules, &rows);
        assert!(grey && fix);
        assert!(note
            .unwrap()
            .text
            .starts_with("Conflicts with “Without the VANTA bar”."));
        // The clock's own row is not greyed: it is on.
        assert!(!said(Feature::FreeClock, &now, &found, &rules, &rows).2);
        // Both on (as saved before the rule): both say so, neither greyed.
        let now = Now {
            free_clock: true,
            panel: true,
            ..Now::default()
        };
        let found = conflicts::found_in(&rules, &now);
        for f in [Feature::WidgetsPanel, Feature::FreeClock] {
            let (note, _, grey) = said(f, &now, &found, &rules, &rows);
            assert!(note.is_some() && !grey, "{f:?}");
        }
    }

    #[test]
    fn a_program_is_named_as_it_names_itself() {
        let p = Party::Program {
            exe: "translucenttb.exe",
            name: "TranslucentTB",
        };
        assert_eq!(name_of(p), "TranslucentTB");
        assert_eq!(name_of(PANEL), "Widgets panel");
    }
}
