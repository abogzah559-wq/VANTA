//! The Tweaks page (`07` P2): the Windows settings of the catalog
//! ([`vanta_core::tweaks`]) that this PC offers, each a row with its
//! switch, its one-sentence effect, and badges for its state as Windows
//! reads it (Applied, Not applied, Changed elsewhere), its risk (Safe,
//! Review, Advanced) and what it waits for (Explorer, signing in again, a
//! restart). Rows are grouped by kind (Games, Privacy, Interface, System,
//! Network) and carry their conflicts (`07` P0). After Interface's come
//! the handy extras ([`super::extras`]), which VANTA does itself.
//!
//! At the top a search field, filter chips (Applied, Recommended, the
//! five kinds, Advanced) and two buttons: "Recommended tweaks" lists the
//! curated safe set not yet applied in a dialog, each ticked, and applies
//! the ticked ones; "Undo all" takes back every tweak VANTA applied.
//!
//! The states are read, and changes made, on a thread of their own,
//! through the ledger (`01` §7, [`crate::elevated::set_tweaks`]): what
//! needs rights goes in one elevated task, one prompt a batch. Switches
//! turned while a batch is under way make the next batch. The window is
//! built again with what the thread read after each.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use vanta_core::conflicts::Feature;
use vanta_core::ledger::{self, Change, Entry, Ledger};
use vanta_core::tweaks::{self, catalog, Chip, Restart, Risk, Tweak};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Insets, Kind, NodeId, Props, Size, Stack, Tree};
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::{BUTTON_SMALL, DIALOG_MAX, LABEL_GAP, MARK, RING_SMALL};
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::{Checkbox, Toggle};
use vanta_ui::widgets::dialog::Dialog;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{Card, EmptyState, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::progress::{Spin, Spinner};
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::status::{Badge, Banner, FilterChips, Tone};
use vanta_ui::widgets::{Checked, Widget};
use vanta_ui::{Ui, WeakWindow, Window};
use windows::core::Result as WinResult;

use super::extras;
use super::options::{fold, Index};
use super::page::{columns, over_all, Frame};
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trn};

/// The page, as the window's index names it.
const PAGE: &str = "Tweaks";

/// Between the top and the first group, and between groups; a group's
/// name stands closer to its card (as the Apps page).
const GROUP_GAP: f32 = space::SCALE[6];

/// The chips, in order.
const CHIPS: [&str; 8] = [
    "Applied",
    "Recommended",
    "Games",
    "Privacy",
    "Interface",
    "System",
    "Network",
    "Advanced",
];

/// Where the chips that narrow the list are: Applied, Recommended, the
/// first kind's (the five in [`Chip::ALL`]'s order), Advanced.
const APPLIED: usize = 0;
const RECOMMENDED: usize = 1;
const KINDS: usize = 2;
const ADVANCED: usize = 7;

/// The dialog's list of ticks is never taller than this, DIP: the rest
/// scrolls (the window may be 600 DIP high).
const TICKS_MOST: f32 = 264.0;

/// The width the dialog's ticks are measured at, DIP: its list's (the
/// ticks' sentences make the dialog as wide as it goes).
const DIALOG_LIST: f32 = DIALOG_MAX - 2.0 * space::CARD_PADDING;

/// Between the dialog's ticks, DIP: more than between a tick's name and
/// its sentence, so that each sentence sits with its name.
const TICKS_GAP: f32 = space::SCALE[3];

/// The dialog's action that applies or undoes: the last, after Cancel.
const APPLY: usize = 1;

/// How tall the dialog's list is: every tick when they fit in `most`,
/// otherwise the whole ones that fit and `peek` of the next, cut through
/// its name, which says the list goes on.
fn list_height(heights: &[f32], gap: f32, most: f32, peek: f32) -> f32 {
    let all: f32 = heights.iter().sum::<f32>() + gap * heights.len().saturating_sub(1) as f32;
    if all <= most {
        return all;
    }
    let mut y = 0.0;
    for &h in heights {
        if y + h + gap + peek > most {
            break;
        }
        y += h + gap;
    }
    y + peek
}

/// A tweak's state as Windows reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Applied,
    NotApplied,
    /// VANTA applied it, and something else changed it back since.
    Elsewhere,
}

impl Standing {
    fn of(on: bool, recorded: bool) -> Standing {
        match (on, recorded) {
            (true, _) => Standing::Applied,
            (false, true) => Standing::Elsewhere,
            (false, false) => Standing::NotApplied,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Standing::Applied => "Applied",
            Standing::NotApplied => "Not applied",
            Standing::Elsewhere => "Changed elsewhere",
        }
    }

    fn tone(self) -> Tone {
        match self {
            Standing::Applied => Tone::Accent,
            Standing::NotApplied => Tone::Neutral,
            // What VANTA did was undone: worth a look.
            Standing::Elsewhere => Tone::Warn,
        }
    }
}

fn risk_tone(risk: Risk) -> Tone {
    match risk {
        Risk::Safe => Tone::Ok,
        Risk::Review => Tone::Warn,
        Risk::Advanced => Tone::Danger,
    }
}

/// What a tweak waits for before it shows, in a badge.
pub fn restart_words(restart: Restart) -> Option<&'static str> {
    match restart {
        Restart::None => None,
        Restart::Explorer => Some("Restarts Explorer"),
        Restart::SignOut => Some("After signing in again"),
        Restart::Reboot => Some("After a restart"),
    }
}

/// A tweak as the page shows it.
#[derive(Clone, Debug)]
struct Item {
    tweak: Tweak,
    standing: Standing,
    recommended: bool,
}

/// What the search field and the chips leave: the kinds' chips on (none:
/// every kind), Applied, Recommended and Advanced each narrowing, and the
/// words typed, each in its title or sentence (in either language).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Filter {
    chips: [bool; 8],
    query: String,
}

impl Filter {
    fn shows_kind(&self, chip: Chip) -> bool {
        let kinds = &self.chips[KINDS..KINDS + Chip::ALL.len()];
        !kinds.contains(&true) || kinds[chip as usize]
    }

    fn shows(&self, item: &Item) -> bool {
        if self.chips[APPLIED] && item.standing != Standing::Applied {
            return false;
        }
        if self.chips[RECOMMENDED] && !item.recommended {
            return false;
        }
        if self.chips[ADVANCED] && item.tweak.risk != Risk::Advanced {
            return false;
        }
        if !self.shows_kind(item.tweak.chip()) {
            return false;
        }
        self.finds(item.tweak.title, item.tweak.what)
    }

    /// Whether a handy extra shows, its switch `on` or not: they are
    /// Interface's, none in the recommended set and none risky.
    fn shows_extra(&self, on: bool, title: &str, what: &str) -> bool {
        !self.chips[RECOMMENDED]
            && !self.chips[ADVANCED]
            && (on || !self.chips[APPLIED])
            && self.shows_kind(Chip::Interface)
            && self.finds(title, what)
    }

    /// Whether each word typed is in a row's name or sentence.
    fn finds(&self, title: &str, what: &str) -> bool {
        // As the window's own search compares names: a word typed without
        // its hamza is found.
        let text = fold(&format!("{title} {what} {} {}", tr(title), tr(what)));
        fold(&self.query)
            .split_whitespace()
            .all(|word| text.contains(word))
    }
}

/// What the last batch left to say.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// Done; some of it shows only after this.
    Waits(Restart),
    /// Windows' prompt was declined: what needs rights did not change.
    Declined,
    /// The prompt was answered with another account: the user's own
    /// policies did not change.
    OtherUser,
    /// This many tweaks could not change (each was put back).
    Failed(usize),
}

impl Outcome {
    /// From what failed (`id: why`) of what was `asked`.
    fn of(failed: &[String], asked: &[(String, bool)]) -> Option<Outcome> {
        let why = |f: &String| f.split_once(": ").map_or("", |(_, w)| w).to_owned();
        if failed.iter().any(|f| why(f) == crate::elevated::DECLINED) {
            return Some(Outcome::Declined);
        }
        if failed.iter().any(|f| why(f) == crate::elevated::OTHER_USER) {
            return Some(Outcome::OtherUser);
        }
        if !failed.is_empty() {
            return Some(Outcome::Failed(failed.len()));
        }
        asked
            .iter()
            .filter_map(|(id, _)| catalog::find(id).map(|t| t.restart))
            .max()
            .filter(|r| *r != Restart::None)
            .map(Outcome::Waits)
    }

    /// The banner's tone, words and action.
    fn banner(&self) -> (Tone, String, Option<&'static str>) {
        match self {
            Outcome::Waits(Restart::Explorer) => (
                Tone::Info,
                tr("Some changes show after Explorer restarts.").to_owned(),
                Some("Restart Explorer"),
            ),
            Outcome::Waits(Restart::SignOut) => (
                Tone::Info,
                tr("Some changes take effect after you sign out and in again.").to_owned(),
                None,
            ),
            Outcome::Waits(_) => (
                Tone::Info,
                tr("Some changes take effect after a restart.").to_owned(),
                None,
            ),
            Outcome::Declined => (
                Tone::Warn,
                tr("Windows' permission prompt was declined, so the tweaks that need it were left as they were.").to_owned(),
                None,
            ),
            Outcome::OtherUser => (
                Tone::Warn,
                tr("The prompt was answered with another account, so your own policies were left as they were.").to_owned(),
                None,
            ),
            Outcome::Failed(n) => (
                Tone::Danger,
                trn(
                    "{} tweaks could not be changed. Windows was left as it was for them.",
                    *n as u64,
                    &[n],
                ),
                None,
            ),
        }
    }
}

/// Which dialog the page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asking {
    Recommended,
    UndoAll,
}

/// The tweaks as a thread read them: each offered one, whether Windows
/// has it, whether VANTA applied it; and every tweak VANTA applied
/// (retired ones too).
struct Read {
    states: Vec<(Tweak, bool, bool)>,
    recorded: Vec<String>,
}

#[derive(Default)]
struct State {
    /// The tweaks; none until read.
    found: Option<Rc<Vec<Item>>>,
    /// Every tweak VANTA applied, by id.
    recorded: Vec<String>,
    /// A thread is reading or changing.
    busy: bool,
    /// The batch under way, and the one after it.
    asking: Vec<(String, bool)>,
    queued: Vec<(String, bool)>,
    filter: Filter,
    outcome: Option<Outcome>,
    dialog: Option<Asking>,
    /// The recommended tweaks the dialog lists, each with its tick.
    ticks: Vec<(&'static str, bool)>,
    ui: Weak<Ui>,
    window: Option<WeakWindow>,
    rebuild: Option<Rc<dyn Fn()>>,
    /// The states given in place of Windows' ([`use_states`]).
    given: Option<HashMap<&'static str, (bool, bool)>>,
}

/// The dialog as built.
struct Shown {
    dialog: Dialog,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
}

/// A new settings window: the states are read afresh, the search and the
/// chips cleared, nothing to say and no dialog.
pub fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.busy {
            s.found = None;
        }
        s.filter = Filter::default();
        s.outcome = None;
        s.dialog = None;
    });
}

/// Windows was changed elsewhere (an undo in General): the states are read
/// afresh when the page is built next, the rest of it as it was.
pub fn read_again() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.busy {
            s.found = None;
        }
    });
}

/// From now on the page reads its states from `given` (each tweak's id:
/// whether it is on, whether VANTA applied it; a tweak left out is not
/// offered) and changes only them, never Windows (none: Windows again):
/// tests and the gate's pictures.
pub fn use_states(given: Option<HashMap<&'static str, (bool, bool)>>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.given = given;
        s.found = None;
        s.outcome = None;
        s.dialog = None;
    });
}

/// The settings window gives what builds it again with the list as it is.
pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

fn rebuild() {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f();
    }
}

/// The window built again once the input it is handling is done.
fn rebuild_later(ui: &Weak<Ui>) {
    if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
        poster.post(rebuild);
    }
}

/// The window was built: its dialog opens in it while one is asked for.
pub fn wire(window: &Window) {
    let asking = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.window = Some(window.downgrade());
        s.dialog
    });
    let shown = SHOWN.with(|s| s.borrow().upgrade());
    if let (Some(_), Some(shown)) = (asking, shown) {
        if !shown.dialog.is_open() {
            if let Err(e) = shown.dialog.open(window, false) {
                crate::log::error("tweaks", &e);
            }
        }
    }
}

/// Every tweak VANTA applied, by id, from the ledger in `dir`.
fn recorded_in(dir: &std::path::Path) -> Vec<String> {
    Ledger::sources_in(dir)
        .iter()
        .filter_map(|s| s.strip_prefix("tweak:"))
        .map(str::to_owned)
        .collect()
}

/// Whether what VANTA did last to `t` was to turn it off: one Windows had
/// on by itself. It being off is then nobody else's doing.
fn turned_off(t: &Tweak, entries: &[Entry]) -> bool {
    let source = ledger::tweak_source(t.id);
    let (on, off) = (
        ledger::tweak_changes(t, true),
        ledger::tweak_changes(t, false),
    );
    let among = |changes: &[Change], e: &Entry| {
        changes
            .iter()
            .any(|c| c.target == e.target && c.value == e.after)
    };
    entries
        .iter()
        .any(|e| e.source == source && among(&off, e) && !among(&on, e))
}

/// Each tweak this PC offers whose state Windows gives (one it cannot
/// read is not offered here), with that state and whether VANTA applied
/// it, by the ledger's `entries`.
fn read_windows(recorded: &[String], entries: &[Entry]) -> Vec<(Tweak, bool, bool)> {
    catalog::all()
        .into_iter()
        .filter(Tweak::shows)
        .filter_map(|t| {
            let on = tweaks::is_on(&t)?;
            let applied = recorded.iter().any(|r| r == t.id) && !turned_off(&t, entries);
            Some((t, on, applied))
        })
        .collect()
}

/// Of the switches turned off, those `is_on` all the same: what VANTA had
/// `recorded` was taken back, and Windows has the tweak on by itself.
fn still_on(
    changes: &[(String, bool)],
    recorded: &[String],
    failed: &[String],
    is_on: impl Fn(&str) -> bool,
) -> Vec<(String, bool)> {
    let failed = |id: &str| {
        failed
            .iter()
            .any(|f| f.split_once(": ").is_some_and(|(of, _)| of == id))
    };
    changes
        .iter()
        .filter(|(id, on)| !on && recorded.contains(id) && !failed(id) && is_on(id))
        .cloned()
        .collect()
}

/// Makes `changes`; what failed. A switch turned off is off afterwards,
/// also where what was there before VANTA is on (Game Mode, which Windows
/// has on); `undoing` everything, that stays as it was.
fn make(dir: &std::path::Path, changes: &[(String, bool)], undoing: bool) -> Vec<String> {
    let recorded = recorded_in(dir);
    let mut failed = crate::elevated::set_tweaks(dir, changes);
    if !undoing {
        let left = still_on(changes, &recorded, &failed, |id| {
            catalog::find(id).is_some_and(|t| tweaks::is_on(&t) == Some(true))
        });
        if !left.is_empty() {
            failed.extend(crate::elevated::set_tweaks(dir, &left));
        }
    }
    failed
}

/// [`read_windows`] from the states given, after `changes`.
fn read_given(given: &mut HashMap<&'static str, (bool, bool)>, changes: &[(String, bool)]) -> Read {
    for (id, on) in changes {
        if let Some(state) = given.get_mut(id.as_str()) {
            *state = (*on, *on);
        }
    }
    let states = catalog::all()
        .into_iter()
        .filter_map(|t| given.get(t.id).map(|&(on, applied)| (t, on, applied)))
        .collect();
    let recorded = given
        .iter()
        .filter(|(_, (_, applied))| *applied)
        .map(|(id, _)| (*id).to_owned())
        .collect();
    Read { states, recorded }
}

/// Makes `changes` (none: only reads; `undoing`: they take back all VANTA
/// did) on a thread, then reads every state and builds the window again.
/// While a batch is under way they wait for it, and go together in the
/// next.
fn start(ui: &Weak<Ui>, changes: Vec<(String, bool)>, undoing: bool) {
    let waiting = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if !s.busy {
            return false;
        }
        for (id, on) in changes.iter().cloned() {
            s.queued.retain(|(q, _)| *q != id);
            s.queued.push((id, on));
        }
        true
    });
    if waiting {
        return;
    }
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let given = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = true;
        s.asking = changes.clone();
        if !changes.is_empty() {
            s.outcome = None;
        }
        s.given.take()
    });
    if let Some(mut given) = given {
        // Tests: the given states change; Windows does not.
        let read = read_given(&mut given, &changes);
        STATE.with(|s| s.borrow_mut().given = Some(given));
        poster.post(move || deliver(read, Vec::new(), changes));
        return;
    }
    let Some(dir) = vanta_core::paths::data_dir() else {
        STATE.with(|s| s.borrow_mut().busy = false);
        return;
    };
    if !changes.is_empty() {
        // The busy banner, and the switches as asked.
        rebuild_later(ui);
    }
    let started = std::thread::Builder::new()
        .name("vanta-tweaks".into())
        .spawn(move || {
            let locked = ledger::lock();
            let failed = if changes.is_empty() {
                Vec::new()
            } else {
                make(&dir, &changes, undoing)
            };
            let recorded = recorded_in(&dir);
            // Opened only when there is one to read: opening makes it.
            let entries = if recorded.is_empty() {
                Vec::new()
            } else {
                Ledger::open(&dir, &ledger::windows::Windows)
                    .map(|l| l.entries().to_vec())
                    .unwrap_or_default()
            };
            let states = read_windows(&recorded, &entries);
            drop(locked);
            poster.post(move || deliver(Read { states, recorded }, failed, changes));
        });
    if let Err(e) = started {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.busy = false;
            s.asking.clear();
        });
        crate::log::error("tweaks", &e);
    }
}

/// A thread's findings reach the page; the changes that waited go next.
fn deliver(read: Read, failed: Vec<String>, asked: Vec<(String, bool)>) {
    for f in &failed {
        crate::log::error("tweak not changed", f);
    }
    let recommended: HashSet<&str> = catalog::recommended().iter().map(|t| t.id).collect();
    let items: Vec<Item> = read
        .states
        .into_iter()
        .map(|(tweak, on, applied)| Item {
            recommended: recommended.contains(tweak.id),
            standing: Standing::of(on, applied),
            tweak,
        })
        .collect();
    let (queued, ui) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        s.asking.clear();
        s.found = Some(Rc::new(items));
        s.recorded = read.recorded;
        if !asked.is_empty() {
            s.outcome = Outcome::of(&failed, &asked);
        }
        (std::mem::take(&mut s.queued), s.ui.clone())
    });
    if !asked.is_empty() {
        super::conflicts::changed();
        super::changed::elsewhere();
    }
    rebuild();
    if !queued.is_empty() {
        start(&ui, queued, false);
    }
}

/// The switch of `id` as asked for, while its change is under way or
/// waits.
fn wanted(s: &State, id: &str) -> Option<bool> {
    s.queued
        .iter()
        .chain(&s.asking)
        .find(|(q, _)| q == id)
        .map(|(_, on)| *on)
}

/// Opens the dialog `asking` (built with the window, then opened in it).
fn ask(ui: &Weak<Ui>, asking: Asking) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if asking == Asking::Recommended {
            let found = s.found.clone();
            s.ticks = found
                .iter()
                .flat_map(|f| f.iter())
                .filter(|i| i.recommended && i.standing != Standing::Applied)
                .map(|i| (i.tweak.id, true))
                .collect();
        }
        s.dialog = Some(asking);
    });
    rebuild_later(ui);
}

/// The dialog chose its first action.
fn chosen(ui: &Weak<Ui>, asking: Asking) {
    let changes: Vec<(String, bool)> = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.dialog = None;
        match asking {
            Asking::Recommended => s
                .ticks
                .iter()
                .filter(|(_, on)| *on)
                .map(|(id, _)| ((*id).to_owned(), true))
                .collect(),
            Asking::UndoAll => s.recorded.iter().map(|id| (id.clone(), false)).collect(),
        }
    });
    if changes.is_empty() {
        rebuild_later(ui);
    } else {
        start(ui, changes, asking == Asking::UndoAll);
        rebuild_later(ui);
    }
}

/// The ticked tweaks of the recommended set.
fn ticked() -> usize {
    STATE.with(|s| s.borrow().ticks.iter().filter(|(_, on)| *on).count())
}

fn apply_words(n: usize) -> String {
    if n == 0 {
        return tr("Nothing ticked").to_owned();
    }
    trn("Apply {} tweaks", n as u64, &[&n])
}

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::tweaks();
        match frames.get(page) {
            Some(frame) => build(b, frame, page, index),
            None => Ok(()),
        }
    })
}

/// A group as built: its name and card in `holder`, and what it holds.
struct Built {
    holder: NodeId,
    card: SettingGroup,
    members: Members,
}

enum Members {
    /// Tweaks, by index in the list.
    Tweaks(Vec<usize>),
    /// The handy extras ([`extras::words`]).
    Extras,
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> WinResult<()> {
    let cx = Rc::clone(b.cx());
    let ui = Rc::downgrade(&cx.ui);
    let (found, filter, busy, outcome, recorded) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ui = ui.clone();
        (
            s.found.clone(),
            s.filter.clone(),
            s.busy,
            s.outcome.clone(),
            s.recorded.len(),
        )
    });
    if found.is_none() && !busy {
        start(&ui, Vec::new(), false);
    }
    let column = b.tree().add(
        columns(GROUP_GAP),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    // The search and the buttons on one line, the chips under them, then
    // what the last change left to say.
    let head = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    over_all(b.tree(), head);
    b.tree().append(column, head);
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(head, line);
    let search = TextField::search(&cx, b.tree(), tr("Search tweaks"), tr("Search tweaks"))?;
    search.set_text(&filter.query)?;
    let props = b.tree().props(search.node());
    b.tree()
        .set_props(search.node(), Props { flex: 1.0, ..props });
    // The field has the room the buttons leave and uses what it can of it:
    // they are at the line's end, over the switches' column.
    let room = b.tree().add(Kind::Stack(Stack::row()), Props::flex(1.0));
    b.tree().append(line, room);
    b.tree().append(room, search.node());
    let left = found.as_deref().map_or(0, |f| {
        f.iter()
            .filter(|i| i.recommended && i.standing != Standing::Applied)
            .count()
    });
    let recommend = Button::new(&cx, b.tree(), tr("Recommended tweaks"), Variant::Primary)?
        .describe(tr(
            "Safe changes that suit most PCs, listed to tick before they are applied.",
        ));
    recommend.set_enabled(found.is_some() && !busy)?;
    b.tree().append(line, recommend.node());
    let undo = Button::new(&cx, b.tree(), tr("Undo all"), Variant::Secondary)?
        .describe(tr("Puts back every setting VANTA's tweaks changed."));
    undo.set_enabled(recorded > 0 && !busy)?;
    b.tree().append(line, undo.node());
    {
        let ui = ui.clone();
        recommend.on_invoke(move || ask(&ui, Asking::Recommended));
    }
    {
        let ui = ui.clone();
        undo.on_invoke(move || ask(&ui, Asking::UndoAll));
    }
    let labels: Vec<&str> = CHIPS.iter().map(|c| tr(c)).collect();
    let chips = FilterChips::new(&cx, b.tree(), tr("Show"), &labels, &filter.chips)?.wrap(b.tree());
    b.tree().append(head, chips.node());
    index.add(
        "Search tweaks",
        arabic("Search tweaks"),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: search.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(search.node()),
        },
    );
    let said = if busy && found.is_some() {
        Some((
            Tone::Info,
            tr("Changing Windows settings. Windows may ask you to allow it.").to_owned(),
            None,
        ))
    } else {
        outcome.as_ref().map(Outcome::banner)
    };
    if let Some((tone, text, action)) = said {
        let banner = Banner::new(&cx, b.tree(), tone, &text, action.map(tr))?;
        b.tree().append(head, banner.node());
        if let Some(button) = banner.action() {
            let ui = ui.clone();
            button.on_invoke(move || {
                if let Err(e) = std::thread::Builder::new()
                    .name("vanta-explorer".into())
                    .spawn(tweaks::restart_explorer)
                {
                    crate::log::error("tweaks", &e);
                }
                STATE.with(|s| s.borrow_mut().outcome = None);
                rebuild_later(&ui);
            });
        }
        b.live(banner);
    }
    b.live(recommend);
    b.live(undo);

    let Some(items) = found else {
        // A spinner at its end once the wait has lasted 400 ms (`02` §7).
        let spinner = Spinner::new(
            &cx,
            b.tree(),
            tr("Reading your Windows settings…"),
            Spin::Arcs,
            RING_SMALL,
        )?;
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading your Windows settings…"),
            None,
            Trailing::Control(spinner.node()),
        )?;
        spinner.start()?;
        let group = SettingGroup::new(&cx, b.tree(), tr(PAGE), vec![row])?;
        b.tree().append(column, group.node());
        b.live(group);
        b.live(spinner);
        b.live(search);
        b.live(chips);
        return Ok(());
    };

    let list = b.tree().add(
        columns(GROUP_GAP),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    over_all(b.tree(), list);
    b.tree().append(column, list);
    let mut built = Vec::new();
    for chip in Chip::ALL {
        let members: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].tweak.chip() == chip)
            .collect();
        if members.is_empty() {
            continue;
        }
        let holder = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[2])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(list, holder);
        let name = Label::new(
            &cx,
            b.tree(),
            tr(chip.title()),
            Style::BODY_STRONG,
            TEXT_PRIMARY,
        )
        .heading();
        b.tree().append(holder, name.node());
        b.still(name);
        let mut rows = Vec::new();
        for &i in &members {
            rows.push(tweak_row(b, &items[i], page, frame, index, &ui)?);
        }
        let card = SettingGroup::new(&cx, b.tree(), tr(chip.title()), rows)?;
        b.tree().append(holder, card.node());
        b.live(card.clone());
        built.push(Built {
            holder,
            card,
            members: Members::Tweaks(members),
        });
        if chip == Chip::Interface {
            let group = extras::build(b, frame, page, PAGE, index)?;
            b.tree().append(list, group.holder);
            built.push(Built {
                holder: group.holder,
                card: group.card,
                members: Members::Extras,
            });
        }
    }

    let empty = EmptyState::new(
        &cx,
        b.tree(),
        Icon::Search,
        tr("No tweak matches."),
        tr("Show every tweak"),
    )?;
    // In a card, as the pages' other empty states.
    let card = Card::new(&cx, b.tree(), 0.0)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree().append(card.content(), empty.node());
    let empty_node = card.node();
    b.tree().append(list, empty_node);
    b.still(card);
    b.live(empty.clone());
    let built = Rc::new(built);
    let apply = {
        let (cx, built, items) = (Rc::clone(&cx), Rc::clone(&built), Rc::clone(&items));
        Rc::new(move || {
            let filter = STATE.with(|s| s.borrow().filter.clone());
            let (built, items) = (Rc::clone(&built), Rc::clone(&items));
            cx.change_tree(move |tree| {
                if let Err(e) = show(tree, &built, &items, &filter, list, empty_node) {
                    crate::log::error("tweaks", &e);
                }
            });
        })
    };
    {
        let apply = Rc::clone(&apply);
        search.on_change(move |text| {
            STATE.with(|s| s.borrow_mut().filter.query = text);
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        chips.on_change(move |on| {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                for (i, v) in on.into_iter().enumerate().take(CHIPS.len()) {
                    s.filter.chips[i] = v;
                }
            });
            apply();
        });
    }
    {
        let apply = Rc::clone(&apply);
        let (search_box, chips_row) = (search.clone(), chips.clone());
        empty.action().on_invoke(move || {
            STATE.with(|s| s.borrow_mut().filter = Filter::default());
            let cleared = search_box.set_text("").and_then(|()| {
                chips_row
                    .chips()
                    .iter()
                    .try_for_each(|chip| chip.set_on(false))
            });
            if let Err(e) = cleared {
                crate::log::error("tweaks", &e);
            }
            apply();
        });
    }
    b.live(search);
    b.live(chips);
    dialog(b, &items, left, &ui)?;
    show(b.tree(), &built, &items, &filter, list, empty_node)
}

/// A tweak's row: its switch (as asked while its change waits), its
/// sentence, its badges, its conflicts; and its place in the index.
fn tweak_row(
    b: &mut Builder,
    item: &Item,
    page: usize,
    frame: &Frame,
    index: &mut Index<Spot>,
    ui: &Weak<Ui>,
) -> WinResult<SettingRow> {
    let cx = Rc::clone(b.cx());
    let t = &item.tweak;
    let on = STATE
        .with(|s| wanted(&s.borrow(), t.id))
        .unwrap_or(item.standing == Standing::Applied);
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(t.title),
        Some(tr(t.what)),
        Trailing::Toggle(toggle.clone()),
    )?
    .wrap(b.tree());
    let badges = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[1]).align(Align::Center)),
        Props::default(),
    );
    // Its risk, what it waits for (a note, outlined), then its state, next
    // to the switch the state explains: the states make one column.
    let mut words = vec![(t.risk.title(), risk_tone(t.risk), false)];
    if let Some(w) = restart_words(t.restart) {
        words.push((w, Tone::Neutral, true));
    }
    words.push((item.standing.words(), item.standing.tone(), false));
    for (w, tone, note) in words {
        let badge = Badge::new(&cx, b.tree(), tr(w), tone)?;
        let badge = if note { badge.outlined() } else { badge };
        b.tree().append(badges, badge.node());
        b.still(badge);
    }
    let row = row.beside(b.tree(), badges);
    let row = super::conflicts::row(b, row, Feature::Tweak(t.id), PAGE, t.title)?;
    let (ui, id) = (ui.clone(), t.id);
    toggle.on_change(move |on| start(&ui, vec![(id.to_owned(), on)], false));
    index.add(
        t.title,
        arabic(t.title),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: row.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(toggle.node()),
        },
    );
    Ok(row)
}

/// The dialog asked for, if any: the recommended tweaks not yet applied,
/// each with its tick (`left` of them), or Undo all asked to confirm.
fn dialog(b: &mut Builder, items: &[Item], left: usize, ui: &Weak<Ui>) -> WinResult<()> {
    let Some(asking) = STATE.with(|s| s.borrow().dialog) else {
        SHOWN.with(|s| *s.borrow_mut() = Weak::new());
        return Ok(());
    };
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let dialog = match asking {
        Asking::Recommended if left == 0 => Dialog::new(
            &cx,
            &layer,
            b.tree(),
            tr("Recommended tweaks"),
            tr("Every recommended tweak is applied already."),
            &[(tr("Close"), Variant::Secondary)],
        )?,
        Asking::Recommended => {
            let n = ticked();
            let d = Dialog::new(
                &cx,
                &layer,
                b.tree(),
                tr("Recommended tweaks"),
                tr("Safe changes that suit most PCs. Untick any you don't want; each one can be undone."),
                &[
                    (tr("Cancel"), Variant::Secondary),
                    (&apply_words(n), Variant::Primary),
                ],
            )?;
            d.action(APPLY).set_enabled(n > 0)?;
            let ticks = b.tree().add(
                Kind::Stack(Stack::column().gap(TICKS_GAP)),
                Props {
                    align: Some((Align::Stretch, Align::Start)),
                    ..Props::default()
                },
            );
            let listed = STATE.with(|s| s.borrow().ticks.clone());
            for (i, (id, on)) in listed.into_iter().enumerate() {
                let Some(item) = items.iter().find(|it| it.tweak.id == id) else {
                    continue;
                };
                let tick = Checkbox::new(&cx, b.tree(), tr(item.tweak.title))?
                    .describe(tr(item.tweak.what))
                    .checked(if on { Checked::On } else { Checked::Off });
                // Its effect under its name, in line with the name.
                let one = b.tree().add(
                    Kind::Stack(Stack::column()),
                    Props {
                        align: Some((Align::Stretch, Align::Start)),
                        ..Props::default()
                    },
                );
                b.tree().append(ticks, one);
                b.tree().append(one, tick.node());
                let under = b.tree().add(
                    Kind::Padding(Insets {
                        start: MARK + LABEL_GAP,
                        top: 0.0,
                        end: 0.0,
                        bottom: 0.0,
                    }),
                    Props {
                        align: Some((Align::Stretch, Align::Start)),
                        ..Props::default()
                    },
                );
                b.tree().append(one, under);
                let what = Label::new(&cx, b.tree(), tr(item.tweak.what), Style::CAPTION, TEXT_SECONDARY);
                b.tree().append(under, what.node());
                b.still(what);
                let apply = d.action(APPLY).clone();
                tick.on_change(move |c| {
                    STATE.with(|s| {
                        if let Some(t) = s.borrow_mut().ticks.get_mut(i) {
                            t.1 = c == Checked::On;
                        }
                    });
                    let n = ticked();
                    let _ = apply.set_label(&apply_words(n));
                    let _ = apply.set_enabled(n > 0);
                });
                b.live(tick);
            }
            let scroll = ScrollView::new(&cx, b.tree(), ticks, tr("Recommended tweaks"))?;
            // Whole ticks and half of the next, which says the list goes
            // on; all of them when they fit.
            let most = {
                let tree = b.tree();
                let ones = tree.children(ticks).to_vec();
                let heights: Vec<f32> = ones
                    .into_iter()
                    .map(|one| tree.desired(one, Size::new(DIALOG_LIST, f32::INFINITY)).h)
                    .collect();
                list_height(&heights, TICKS_GAP, TICKS_MOST, BUTTON_SMALL / 2.0)
            };
            let props = b.tree().props(scroll.node());
            b.tree().set_props(
                scroll.node(),
                Props {
                    max: Size::new(f32::INFINITY, most),
                    ..props
                },
            );
            b.live(scroll.clone());
            d.holding(b.tree(), scroll.node())
        }
        Asking::UndoAll => Dialog::new(
            &cx,
            &layer,
            b.tree(),
            tr("Undo every tweak?"),
            tr("Windows gets back each setting VANTA's tweaks changed, as it was before. You can apply them again whenever you like."),
            &[
                (tr("Cancel"), Variant::Secondary),
                (tr("Undo all"), Variant::Primary),
            ],
        )?,
    };
    b.floating(dialog.clone());
    let single = matches!(asking, Asking::Recommended) && left == 0;
    {
        let ui = ui.clone();
        dialog.on_pick(move |i| {
            if i == APPLY && !single {
                chosen(&ui, asking);
            }
        });
    }
    dialog.on_close(|| STATE.with(|s| s.borrow_mut().dialog = None));
    let shown = Rc::new(Shown { dialog });
    b.keep(Rc::clone(&shown) as Rc<dyn std::any::Any>);
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    Ok(())
}

/// Shows in each group the tweaks `filter` leaves, each group out of the
/// list while it shows none, and the empty state in it while none shows
/// anything.
fn show(
    tree: &mut Tree,
    built: &[Built],
    items: &[Item],
    filter: &Filter,
    list: NodeId,
    empty: NodeId,
) -> WinResult<()> {
    let mut at = 0;
    for g in built {
        let keep: Vec<bool> = match &g.members {
            Members::Tweaks(members) => members.iter().map(|&i| filter.shows(&items[i])).collect(),
            Members::Extras => extras::words()
                .into_iter()
                .zip(extras::states())
                .map(|((title, what), on)| filter.shows_extra(on, title, what))
                .collect(),
        };
        let attached = tree.parent(g.holder) == Some(list);
        if !keep.contains(&true) {
            if attached {
                tree.detach(g.holder);
            }
            continue;
        }
        if !attached {
            tree.insert(list, at, g.holder);
        }
        at += 1;
        g.card.show_only(tree, &keep)?;
    }
    let none = at == 0;
    let attached = tree.parent(empty) == Some(list);
    if none && !attached {
        tree.append(list, empty);
    } else if !none && attached {
        tree.detach(empty);
    }
    Ok(())
}

/// What the page lists now (tests): each tweak's id and state, in order;
/// `None` before they are read.
pub fn listed() -> Option<Vec<(&'static str, Standing)>> {
    STATE.with(|s| {
        s.borrow()
            .found
            .as_deref()
            .map(|f| f.iter().map(|i| (i.tweak.id, i.standing)).collect())
    })
}

/// Whether a thread is reading or changing (tests).
pub fn busy() -> bool {
    STATE.with(|s| s.borrow().busy)
}

/// Whether a dialog is asked for (tests).
pub fn asking() -> bool {
    STATE.with(|s| s.borrow().dialog.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, standing: Standing, recommended: bool) -> Item {
        Item {
            tweak: catalog::find(id).unwrap(),
            standing,
            recommended,
        }
    }

    #[test]
    fn a_state_says_what_windows_has_and_whether_vanta_did_it() {
        assert_eq!(Standing::of(true, false), Standing::Applied);
        assert_eq!(Standing::of(true, true), Standing::Applied);
        assert_eq!(Standing::of(false, true), Standing::Elsewhere);
        assert_eq!(Standing::of(false, false), Standing::NotApplied);
    }

    #[test]
    fn the_kinds_chips_choose_groups_and_the_others_narrow() {
        let dvr = item("game_dvr_off", Standing::Applied, true);
        let ads = item("advertising_id_off", Standing::NotApplied, true);
        let plan = item("power_ultimate", Standing::NotApplied, false);
        let open = Filter::default();
        assert!([&dvr, &ads, &plan].iter().all(|i| open.shows(i)));
        let mut games = Filter::default();
        games.chips[KINDS + Chip::Games as usize] = true;
        assert!(games.shows(&dvr) && games.shows(&plan) && !games.shows(&ads));
        let mut applied = Filter::default();
        applied.chips[APPLIED] = true;
        assert!(applied.shows(&dvr) && !applied.shows(&ads));
        let mut recommended = Filter::default();
        recommended.chips[RECOMMENDED] = true;
        assert!(recommended.shows(&ads) && !recommended.shows(&plan));
        let mut advanced = Filter::default();
        advanced.chips[ADVANCED] = true;
        assert!(advanced.shows(&plan) && !advanced.shows(&dvr));
    }

    #[test]
    fn each_word_searched_is_in_the_title_or_the_sentence() {
        let dvr = item("game_dvr_off", Standing::NotApplied, false);
        let search = |q: &str| Filter {
            query: q.to_owned(),
            ..Filter::default()
        };
        assert!(search("").shows(&dvr));
        assert!(search(dvr.tweak.title.split(' ').next().unwrap()).shows(&dvr));
        assert!(!search("zzz").shows(&dvr));
        // The letters Arabic writers swap count as one.
        assert!(search("اظهار").finds("إظهار الملفات المخفية", ""));
        assert!(search("مخفيه").finds("إظهار الملفات المخفية", ""));
    }

    /// The handy extras answer to the search and the chips as Interface's
    /// rows, and are neither recommended nor risky.
    #[test]
    fn the_extras_narrow_with_the_tweaks() {
        let (title, what) = extras::words()[0];
        let shows = |f: &Filter, on| f.shows_extra(on, title, what);
        assert!(shows(&Filter::default(), false));
        for (chip, off, on) in [
            (APPLIED, false, true),
            (RECOMMENDED, false, false),
            (ADVANCED, false, false),
            (KINDS + Chip::Interface as usize, true, true),
            (KINDS + Chip::Games as usize, false, false),
        ] {
            let mut f = Filter::default();
            f.chips[chip] = true;
            assert_eq!((shows(&f, false), shows(&f, true)), (off, on), "{chip}");
        }
        let search = |q: &str| Filter {
            query: q.to_owned(),
            ..Filter::default()
        };
        assert!(shows(&search("volume wheel"), false));
        assert!(!shows(&search("zzz"), false));
    }

    #[test]
    fn the_dialogs_list_shows_whole_ticks_and_half_of_the_next() {
        // All of them when they fit.
        assert_eq!(list_height(&[40.0, 40.0], 8.0, 264.0, 16.0), 88.0);
        assert_eq!(list_height(&[], 8.0, 264.0, 16.0), 0.0);
        // Three whole and 16 of the fourth: 3 × (56 + 8) + 16.
        assert_eq!(list_height(&[56.0; 11], 8.0, 264.0, 16.0), 208.0);
        // Ticks of two heights: two whole, 16 of the third.
        assert_eq!(
            list_height(&[100.0, 100.0, 60.0, 60.0], 8.0, 250.0, 16.0),
            232.0
        );
        // The first alone is taller than the room: a part of it.
        assert_eq!(list_height(&[300.0, 300.0], 8.0, 250.0, 16.0), 16.0);
    }

    #[test]
    fn a_batch_says_why_it_failed_or_what_it_waits_for() {
        let asked = |ids: &[&str]| -> Vec<(String, bool)> {
            ids.iter().map(|i| ((*i).to_owned(), true)).collect()
        };
        assert_eq!(Outcome::of(&[], &asked(&["game_dvr_off"])), None);
        assert_eq!(
            Outcome::of(&[], &asked(&["game_dvr_off", "long_paths_on"])),
            Some(Outcome::Waits(Restart::Reboot))
        );
        let declined = vec![format!("long_paths_on: {}", crate::elevated::DECLINED)];
        assert_eq!(
            Outcome::of(&declined, &asked(&["long_paths_on"])),
            Some(Outcome::Declined)
        );
        let other = vec![format!("click_to_do_off: {}", crate::elevated::OTHER_USER)];
        assert_eq!(
            Outcome::of(&other, &asked(&["click_to_do_off"])),
            Some(Outcome::OtherUser)
        );
        let failed = vec!["hags_on: reads back as 1".to_owned()];
        assert_eq!(
            Outcome::of(&failed, &asked(&["hags_on"])),
            Some(Outcome::Failed(1))
        );
    }

    /// Windows has Game Mode on by itself: turned off here it was
    /// "Changed elsewhere", and it could not be turned off a second time.
    #[test]
    fn a_tweak_windows_has_on_is_turned_off_and_says_so() {
        let t = catalog::find("game_mode_on").unwrap();
        let entry = |on: bool| Entry {
            source: ledger::tweak_source(t.id),
            target: ledger::tweak_target(&t, &t.ops[0]),
            before: ledger::Value::Missing,
            after: ledger::tweak_changes(&t, on)[0].value.clone(),
            at: 0,
        };
        assert!(turned_off(&t, &[entry(false)]));
        assert!(!turned_off(&t, &[entry(true)]));
        assert!(!turned_off(&t, &[]));
        // Another tweak's record says nothing of this one.
        let dvr = catalog::find("game_dvr_off").unwrap();
        assert!(!turned_off(&dvr, &[entry(false)]));

        let id = "game_mode_on".to_owned();
        let recorded = std::slice::from_ref(&id);
        let off = [(id.clone(), false)];
        // Taking VANTA's own change back left it on: it is turned off.
        assert_eq!(still_on(&off, recorded, &[], |_| true), off);
        assert!(still_on(&off, recorded, &[], |_| false).is_empty());
        // Nothing more is done to what failed, was not VANTA's, or was
        // turned on.
        let failed = [format!("{id}: refused")];
        assert!(still_on(&off, recorded, &failed, |_| true).is_empty());
        assert!(still_on(&off, &[], &[], |_| true).is_empty());
        let on = [(id.clone(), true)];
        assert!(still_on(&on, recorded, &[], |_| true).is_empty());
    }

    #[test]
    fn given_states_change_as_asked_and_say_what_vanta_applied() {
        let mut given =
            HashMap::from([("game_dvr_off", (false, false)), ("hags_on", (true, true))]);
        let read = read_given(&mut given, &[("game_dvr_off".to_owned(), true)]);
        assert_eq!(given["game_dvr_off"], (true, true));
        let mut recorded = read.recorded.clone();
        recorded.sort();
        assert_eq!(recorded, ["game_dvr_off", "hags_on"]);
        assert_eq!(read.states.len(), 2);
    }
}
