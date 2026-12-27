//! The Device health page (`07` P7). Over its cards, the score they make
//! with the weekly check and the report ([`super::health_score`]). Its
//! drives: each drive's model, how
//! it is attached, its size and its volumes' free space; its health as the
//! drive gives it (its rated life left, temperature, hours powered on,
//! bytes written, unsafe shutdowns, errors), VANTA's verdict and why;
//! "Repair now" on a solid-state drive (its file systems mended, TRIM on,
//! its free places told to it: what can truly be done for its life); and
//! "Optimise now", Windows' own optimiser (TRIM on a solid-state drive),
//! both through the elevated task. Then Cleanup ([`super::health_clean`]),
//! Memory ([`super::health_memory`]), Startup
//! ([`super::health_startup`]), Battery on a computer with one
//! ([`super::health_battery`]), Temperatures & fans
//! ([`super::health_heat`], read once a second while the page is seen),
//! System integrity ([`super::health_integrity`]), GPU & drivers
//! ([`super::health_drivers`]) and Network ([`super::health_network`],
//! its latency and loss only when asked).
//!
//! Read when the page is seen (`07` P7: "all reads are on demand when the
//! page opens"), each card on a thread of its own, one at a time
//! ([`read_card`]), and not otherwise ([`vanta_health::drives`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vanta_health::drives::{Bus, Drive, Health, Reason, Verdict, Volume};
use vanta_health::score::Card;
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::chart::BarMeter;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::status::{Badge, Tone};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::options::Index;
use super::overview::size;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trf};

const PAGE: &str = "Device health";

/// What a read found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub drives: Vec<Drive>,
    /// Windows' TRIM.
    pub trim: bool,
}

/// How optimising a drive went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Optimised {
    Done,
    Declined,
    Failed,
}

/// How taking care of a drive ("Repair now") went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cared {
    /// No fault in its volumes' file systems.
    Sound,
    /// A fault, mended.
    Mended,
    /// A fault that Windows mends when it starts next.
    AtTheNextStart,
    Declined,
    Failed,
}

/// What "Repair now" is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Care {
    /// TRIM is off in Windows: turned on.
    pub trim_off: bool,
    /// The volumes whose file system is looked over and mended (NTFS).
    pub mend: Vec<char>,
    /// The volumes optimised.
    pub optimise: Vec<char>,
}

/// What takes care of a drive (tests: a stand-in).
pub type Carer = Arc<dyn Fn(&Care) -> Cared + Send + Sync>;

/// What optimises the volumes given (tests: a stand-in).
pub type Optimiser = Arc<dyn Fn(&[char]) -> Optimised + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    rebuild: Option<Rc<dyn Fn()>>,
    seen: bool,
    found: Option<Found>,
    /// The drives being optimised.
    optimising: HashSet<u32>,
    /// How optimising each drive went, the last time.
    optimised: HashMap<u32, Optimised>,
    /// The drives being taken care of, and how it went the last time.
    caring: HashSet<u32>,
    cared: HashMap<u32, Cared>,
    /// Asked to be built again, and not yet.
    rebuilding: bool,
    /// When it was last built again.
    rebuilt: Option<Instant>,
    /// What brings a place of the page into view.
    reach: Option<Rc<dyn Fn(Spot)>>,
    /// Each card's section, as the last build made it; the page keeps
    /// them.
    sections: Weak<HashMap<Card, Spot>>,
    /// The reads that run now, by their threads' names.
    reading: HashMap<&'static str, Reading>,
    /// How many reads were started.
    reads: u64,
}

/// A read of a card that runs.
struct Reading {
    id: u64,
    /// What it reads changed since it began.
    old: bool,
}

/// The page is built again no oftener than this.
const REBUILD_EACH: Duration = Duration::from_millis(250);

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// What the tests give in place of the machine's drives and optimiser.
static FAKE: Mutex<Option<Found>> = Mutex::new(None);
static OPTIMISER: Mutex<Option<Optimiser>> = Mutex::new(None);
static CARER: Mutex<Option<Carer>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: `found` read in place of the drives (none: the machine's); the
/// page forgets what it read.
pub fn use_fake(found: Option<Found>) {
    *lock(&FAKE) = found;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.found = None;
        s.seen = false;
        s.optimising.clear();
        s.optimised.clear();
        s.caring.clear();
        s.cared.clear();
    });
    forget(READ);
}

/// Tests: `optimiser` in place of the elevated task's.
pub fn use_optimiser(optimiser: Option<Optimiser>) {
    *lock(&OPTIMISER) = optimiser;
}

/// The settings window gives what builds it again.
/// Tests: `carer` in place of the elevated task's.
pub fn use_carer(carer: Option<Carer>) {
    *lock(&CARER) = carer;
}

pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

/// The settings window gives what brings a place of the page into view.
pub fn on_reach(f: impl Fn(Spot) + 'static) {
    STATE.with(|s| s.borrow_mut().reach = Some(Rc::new(f)));
}

/// The page built again once what runs now is done: once, for all that
/// ask before then, and not again within [`REBUILD_EACH`] (its readers end
/// one after another when it comes into sight).
pub(super) fn rebuild_later() {
    let (ui, last) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.clone(), s.rebuilt)
    });
    let Some(ui) = ui.upgrade() else {
        return;
    };
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().rebuilding, true)) {
        return;
    }
    let wait = last.map_or(Duration::ZERO, |at| {
        REBUILD_EACH.saturating_sub(at.elapsed())
    });
    let rebuild = || {
        let hook = STATE.with(|s| {
            let mut s = s.borrow_mut();
            // Built meanwhile with all there is.
            if !std::mem::take(&mut s.rebuilding) {
                return None;
            }
            s.rebuilt = Some(Instant::now());
            s.rebuild.clone()
        });
        if let Some(f) = hook {
            f();
        }
    };
    if let Err(e) = ui.after(wait, rebuild) {
        STATE.with(|s| s.borrow_mut().rebuilding = false);
        crate::log::error("health", &e);
    }
}

/// Whether the page is seen (the window shown, not minimized, the page
/// chosen): each time it comes into sight, the drives are read again.
pub fn set_seen(seen: bool) {
    let was = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().seen, seen));
    if seen && !was {
        read();
        super::health_clean::read();
        super::health_memory::read();
        super::health_startup::read();
        super::health_battery::read();
        super::health_integrity::read();
        super::health_drivers::read();
        super::health_network::read();
    }
    if was && !seen {
        // What was done "just now" is not said at the next visit.
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.optimised.clear();
            s.cared.clear();
        });
        super::health_clean::left();
        super::health_memory::left();
    }
    // The temperatures are read once a second while the page is seen.
    super::health_heat::set_watching(seen);
}

/// Reads a card of the page: `work` on a thread of its own named `name`,
/// `show` with what it found on this one, and the page built again. One at
/// a time: a page that comes into sight again while a read runs waits for
/// that one, which may take half a minute on a slow disk. When the card
/// changed since it began ([`changed`]), `again` reads once more.
pub(super) fn read_card<T: Send + 'static>(
    ui: &Weak<Ui>,
    name: &'static str,
    again: fn(),
    work: impl FnOnce() -> T + Send + 'static,
    show: impl FnOnce(T) + Send + 'static,
) {
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.reading.contains_key(name) {
            return None;
        }
        s.reads += 1;
        let id = s.reads;
        s.reading.insert(name, Reading { id, old: false });
        Some(id)
    });
    let Some(id) = id else {
        return;
    };
    let started = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            // One that fails is over too: the next may read.
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            poster.post(move || {
                let old = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    match s.reading.get(name) {
                        Some(r) if r.id == id => s.reading.remove(name).map(|r| r.old),
                        // Forgotten meanwhile.
                        _ => None,
                    }
                });
                let (Some(old), Ok(found)) = (old, found) else {
                    return;
                };
                show(found);
                if old {
                    again();
                }
                rebuild_later();
            });
        });
    if let Err(e) = started {
        forget(name);
        crate::log::error("health", &e);
    }
}

/// What the read `name` reads has just changed: one that runs is not the
/// last.
pub(super) fn changed(name: &str) {
    STATE.with(|s| {
        if let Some(r) = s.borrow_mut().reading.get_mut(name) {
            r.old = true;
        }
    });
}

/// What the read `name`, if one runs, finds is not shown (tests: its
/// stand-in changed).
pub(super) fn forget(name: &str) {
    STATE.with(|s| s.borrow_mut().reading.remove(name));
}

/// The drives' read, by its thread's name.
const READ: &str = "vanta-health";

/// The drives read on a thread of their own; the page shows them.
fn read() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    if ui.strong_count() == 0 {
        // Not built yet: the next time it is seen.
        STATE.with(|s| s.borrow_mut().seen = false);
        return;
    }
    let fake = lock(&FAKE).clone();
    let work = move || {
        fake.unwrap_or_else(|| Found {
            drives: vanta_health::drives::read(),
            trim: vanta_health::drives::windows_trim(),
        })
    };
    read_card(&ui, READ, read, work, |found| {
        STATE.with(|s| s.borrow_mut().found = Some(found));
    });
}

/// The drives, once read (the score and the report).
pub(super) fn drives() -> Option<Vec<Drive>> {
    STATE.with(|s| s.borrow().found.as_ref().map(|f| f.drives.clone()))
}

/// Takes the reader to `card`'s section.
pub(super) fn go(card: Card) {
    let (hook, sections) = STATE.with(|s| {
        let s = s.borrow();
        (s.reach.clone(), s.sections.upgrade())
    });
    let spot = sections.and_then(|s| s.get(&card).cloned());
    if let (Some(f), Some(spot)) = (hook, spot) {
        f(spot);
    }
}

/// The volumes of drive `number` optimised, off the UI thread; the page
/// says how it went.
fn optimise(number: u32, letters: Vec<char>) {
    let optimiser = lock(&OPTIMISER).clone();
    at_work(
        number,
        |s| &mut s.optimising,
        move || match optimiser {
            Some(f) => f(&letters),
            None => elevated(&letters),
        },
        move |s, how| {
            s.optimised.insert(number, how);
        },
    );
}

/// Drive `number` taken care of, off the UI thread; the page says how it
/// went, and reads the drives again.
fn take_care(number: u32, care: Care) {
    let carer = lock(&CARER).clone();
    at_work(
        number,
        |s| &mut s.caring,
        move || match carer {
            Some(f) => f(&care),
            None => cared_for(&care),
        },
        move |s, how| {
            s.cared.insert(number, how);
        },
    );
}

/// `work` on drive `number` on a thread of its own: the drive is among
/// `busy` meanwhile, `done` keeps how it went, and the drives are read
/// again.
fn at_work<R: Send + 'static>(
    number: u32,
    busy: fn(&mut State) -> &mut HashSet<u32>,
    work: impl FnOnce() -> R + Send + 'static,
    done: impl FnOnce(&mut State, R) + Send + 'static,
) {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        busy(&mut s).insert(number);
        s.ui.clone()
    });
    rebuild_later();
    let over = move || STATE.with(|s| busy(&mut s.borrow_mut()).remove(&number));
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        over();
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-optimise".into())
        .spawn(move || {
            let how = work();
            poster.post(move || {
                over();
                STATE.with(|s| done(&mut s.borrow_mut(), how));
                changed(READ);
                read();
                rebuild_later();
            });
        });
    if let Err(e) = started {
        over();
        crate::log::error("health", &e);
    }
}

/// The elevated task takes care of a drive: one prompt.
fn cared_for(care: &Care) -> Cared {
    use crate::elevated::{Asked, Exit};
    let Some(dir) = vanta_core::paths::data_dir() else {
        return Cared::Failed;
    };
    match crate::elevated::care(&dir, care.trim_off, &care.mend, &care.optimise) {
        Asked::Ended(Exit::Done) => Cared::Sound,
        Asked::Ended(Exit::Mended) => Cared::Mended,
        Asked::Ended(Exit::MendedAtTheNextStart) => Cared::AtTheNextStart,
        Asked::Declined => Cared::Declined,
        other => {
            crate::log::error("health", &format!("a drive's repair: {other:?}"));
            Cared::Failed
        }
    }
}

/// The elevated task optimises `letters`: one prompt.
fn elevated(letters: &[char]) -> Optimised {
    use crate::elevated::{ask, Asked, Exit, Operation};
    let Some(dir) = vanta_core::paths::data_dir() else {
        return Optimised::Failed;
    };
    let operations = letters
        .iter()
        .map(|&volume| Operation::Optimise { volume })
        .collect();
    match ask(&dir, operations) {
        Asked::Ended(Exit::Done) => Optimised::Done,
        Asked::Declined => Optimised::Declined,
        _ => Optimised::Failed,
    }
}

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

/// A section: a column holding its heading and its groups.
fn section(b: &mut Builder, parent: NodeId, title: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(parent, column);
    let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, heading.node());
    b.still(heading);
    column
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ui = Rc::downgrade(&cx.ui);
        s.rebuilding = false;
    });
    let column = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[6])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let score = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, score);
    super::health_score::build(b, frame, page, index, score)?;
    let place = |row: NodeId| Spot {
        page,
        row,
        scroll: Some(frame.scroll().clone()),
        control: None,
    };
    let mut sections = HashMap::new();
    let drives = section(b, column, "Drives");
    sections.insert(Card::Drives, place(drives));
    let found = STATE.with(|s| s.borrow().found.clone());
    let lone = |b: &mut Builder, title: &str, caption: &str| -> Result<()> {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(title),
            Some(tr(caption)),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Drives"), vec![row])?;
        b.tree().append(drives, group.node());
        b.live(group);
        Ok(())
    };
    match found {
        None => lone(
            b,
            "Reading the drives…",
            "What each drive says of its health, read now.",
        )?,
        Some(f) if f.drives.is_empty() => lone(
            b,
            "No drive to show",
            "Windows lets VANTA see none of this computer's drives.",
        )?,
        Some(f) => {
            for drive in &f.drives {
                drive_group(b, frame, page, index, drives, drive, f.trim)?;
            }
        }
    }
    let cleanup = section(b, column, "Cleanup");
    super::health_clean::build(b, frame, page, index, cleanup)?;
    let memory = section(b, column, "Memory");
    sections.insert(Card::Memory, place(memory));
    super::health_memory::build(b, frame, page, index, memory)?;
    let startup = section(b, column, "Startup");
    sections.insert(Card::Startup, place(startup));
    super::health_startup::build(b, frame, page, index, startup)?;
    if super::health_battery::present() {
        let battery = section(b, column, "Battery");
        sections.insert(Card::Battery, place(battery));
        super::health_battery::build(b, battery)?;
    }
    let heat = section(b, column, "Temperatures & fans");
    sections.insert(Card::Heat, place(heat));
    super::health_heat::build(b, heat)?;
    let integrity = section(b, column, "System integrity");
    sections.insert(Card::Integrity, place(integrity));
    super::health_integrity::build(b, integrity)?;
    let drivers = section(b, column, "GPU & drivers");
    super::health_drivers::build(b, drivers)?;
    let network = section(b, column, "Network");
    super::health_network::build(b, network)?;
    let sections = Rc::new(sections);
    STATE.with(|s| s.borrow_mut().sections = Rc::downgrade(&sections));
    b.keep(sections);
    // Built after the page was seen: the temperatures' watch starts now.
    if STATE.with(|s| s.borrow().seen) {
        super::health_heat::set_watching(true);
    }
    Ok(())
}

/// "NVMe SSD · 477 GB · C: 15.5 GB free · D: 19.0 GB free".
fn summary(drive: &Drive) -> String {
    let mut parts = kind_and_size(drive);
    parts.extend(space_free(drive));
    parts.join(separator(crate::i18n::is_arabic()))
}

/// "NVMe SSD", "477 GB".
pub(super) fn kind_and_size(drive: &Drive) -> Vec<String> {
    let bus = match drive.bus {
        Bus::Nvme => "NVMe",
        Bus::Sata => "SATA",
        Bus::Usb => "USB",
        Bus::Other => "",
    };
    // The kind with its bus is one phrase, as each language orders it.
    let kind = match (drive.solid, bus.is_empty()) {
        (Some(true), true) => tr("SSD").to_owned(),
        (Some(false), true) => tr("Hard disk").to_owned(),
        (None, true) => tr("Drive").to_owned(),
        (Some(true), false) => trf("{} SSD", &[&bus]),
        (Some(false), false) => trf("{} hard disk", &[&bus]),
        (None, false) => trf("{} drive", &[&bus]),
    };
    vec![kind, size(drive.size)]
}

/// "C: 15.5 GB free", "D: 19.0 GB free".
pub(super) fn space_free(drive: &Drive) -> Vec<String> {
    drive
        .volumes
        .iter()
        .map(|v| trf("{}: {} free", &[&v.letter, &size(v.free)]))
        .collect()
}

/// What stands between a summary's parts. In Arabic a right-to-left
/// mark on each side keeps each part in its place, or "NVMe SSD" and the
/// size after it would run together left to right.
pub(super) fn separator(arabic: bool) -> &'static str {
    if arabic {
        "\u{200F} · \u{200F}"
    } else {
        " · "
    }
}

/// Why a drive is not judged Good, as a sentence.
pub(super) fn reason(r: Reason) -> String {
    match r {
        Reason::DriveWarns => tr("The drive itself warns that it is failing.").to_owned(),
        Reason::SpareLow => tr("Its spare space for worn places is nearly used up.").to_owned(),
        Reason::WornOut => tr("It has used all of its rated life.").to_owned(),
        Reason::NearlyWorn => tr("Little of its rated life is left.").to_owned(),
        Reason::MediaErrors(n) => trf("It could not read data back {} times.", &[&grouped(n)]),
        Reason::Reallocated(n) => trf(
            "{} worn places were replaced by spare ones.",
            &[&grouped(n)],
        ),
        Reason::Pending(n) => trf(
            "{} places could not be read and wait to be replaced.",
            &[&grouped(n)],
        ),
        Reason::TooHot => tr("It has been hotter than its maker allows.").to_owned(),
    }
}

/// The verdict's words and tone.
pub(super) fn verdict(v: Verdict) -> (&'static str, Tone) {
    match v {
        Verdict::Good => ("Good", Tone::Ok),
        Verdict::Watch => ("Watch", Tone::Warn),
        Verdict::ReplaceSoon => ("Replace soon", Tone::Danger),
    }
}

/// A value at a row's end.
fn value(b: &mut Builder, text: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), text, Style::BODY, TEXT_SECONDARY).unread();
    let node = label.node();
    b.still(label);
    node
}

/// One drive: its name and verdict, what it says of its health, and
/// Optimise now.
fn drive_group(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    parent: NodeId,
    drive: &Drive,
    trim: bool,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let mut rows = Vec::new();
    let head = match drive.health.as_ref().and_then(|h| h.verdict) {
        Some(v) => {
            let (words, tone) = verdict(v);
            let badge = Badge::new(&cx, b.tree(), tr(words), tone)?.unread();
            let node = badge.node();
            b.still(badge);
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                &drive.model,
                Some(summary(drive).as_str()),
                Trailing::Control(node),
            )?
            .fact(tr(words))
        }
        None => SettingRow::new(
            &cx,
            b.tree(),
            None,
            &drive.model,
            Some(summary(drive).as_str()),
            Trailing::Nothing,
        )?,
    };
    rows.push(head);
    match &drive.health {
        None => rows.push(SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Health"),
            Some(tr(
                "This drive tells Windows nothing VANTA can read about its health.",
            )),
            Trailing::Nothing,
        )?),
        Some(h) => health_rows(b, &mut rows, h)?,
    }
    // Under "Life left", or what stands for it.
    if drive.solid == Some(true) && !drive.volumes.is_empty() {
        let (row, button) = care_row(b, drive, trim)?;
        index.add(
            REPAIR,
            arabic(REPAIR),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(button),
            },
        );
        let told = drive
            .health
            .as_ref()
            .is_none_or(|h| h.life.is_some() || !h.reasons.is_empty());
        rows.insert(1 + usize::from(told), row);
    }
    if !drive.volumes.is_empty() {
        let (row, button) = optimise_row(b, drive, trim)?;
        index.add(
            "Optimise",
            arabic("Optimise"),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(button),
            },
        );
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), &drive.model, rows)?;
    b.tree().append(parent, group.node());
    b.live(group);
    Ok(())
}

/// What the drive says of its health, each as far as it says it.
fn health_rows(b: &mut Builder, rows: &mut Vec<SettingRow>, h: &Health) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let why: Vec<String> = h.reasons.iter().map(|r| reason(*r)).collect();
    let tone = h.verdict.map_or(Tone::Accent, |v| match v {
        Verdict::Good => Tone::Ok,
        Verdict::Watch => Tone::Warn,
        Verdict::ReplaceSoon => Tone::Danger,
    });
    if let Some(life) = h.life {
        let caption = if why.is_empty() {
            tr("As the drive counts what it can still write in its rated life.").to_owned()
        } else {
            why.join(" ")
        };
        let ends = b.tree().add(
            Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::default(),
        );
        let meter = BarMeter::new(&cx, b.tree(), tr("Life left"), f64::from(life) / 100.0)?;
        meter.set_tone(tone)?;
        let figure = trf("{}%", &[&life]);
        meter.set_text(&figure);
        b.tree().append(ends, meter.node());
        b.live(meter);
        let figure = value(b, &figure);
        b.tree().append(ends, figure);
        let shown = trf("{}%", &[&life]);
        rows.push(
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Life left"),
                Some(caption.as_str()),
                Trailing::Control(ends),
            )?
            .fact(&shown),
        );
    } else if !why.is_empty() {
        rows.push(SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Health"),
            Some(why.join(" ").as_str()),
            Trailing::Nothing,
        )?);
    }
    let mut fact =
        |b: &mut Builder, title: &str, caption: Option<&str>, text: String| -> Result<()> {
            let end = value(b, &text);
            rows.push(
                SettingRow::new(
                    &cx,
                    b.tree(),
                    None,
                    tr(title),
                    caption.map(tr),
                    Trailing::Control(end),
                )?
                .fact(&text),
            );
            Ok(())
        };
    if let Some(c) = h.celsius {
        fact(b, "Temperature now", None, trf("{}°C", &[&c]))?;
    }
    if let Some(n) = h.hours {
        fact(b, "Hours powered on", None, grouped(n))?;
    }
    if let Some(n) = h.hours_left() {
        fact(
            b,
            "Hours of life left",
            Some("At least, if it is written to as it was so far. Drives work past their rated life."),
            grouped(n),
        )?;
    }
    if let Some(n) = h.written {
        fact(b, "Written in all", None, size(n))?;
    }
    if let Some(n) = h.unsafe_shutdowns {
        fact(
            b,
            "Unsafe shutdowns",
            Some("Times the power went before Windows had shut the drive down."),
            grouped(n),
        )?;
    }
    if let Some(n) = h.media_errors {
        fact(
            b,
            "Read errors",
            Some("Data the drive could not read back as it was written."),
            grouped(n),
        )?;
    }
    if let Some(n) = h.reallocated {
        fact(
            b,
            "Places replaced",
            Some("Worn places of the disk, replaced by spare ones."),
            grouped(n),
        )?;
    }
    if let Some(n) = h.pending {
        fact(
            b,
            "Places waiting",
            Some("Places that could not be read, waiting to be replaced."),
            grouped(n),
        )?;
    }
    Ok(())
}

/// The row that takes care of a solid-state drive.
const REPAIR: &str = "Repair and care";

/// Repair now: the volumes' file systems looked over and mended by
/// Windows' own check, TRIM turned on when it is off, and the free places
/// told to the drive. It says plainly that worn life does not come back:
/// flash wears for good, and the drive's own counter tells the truth of
/// it.
fn care_row(b: &mut Builder, drive: &Drive, trim: bool) -> Result<(SettingRow, NodeId)> {
    let cx = Rc::clone(b.cx());
    let about = tr(
        "Mends faults in how its files are kept, turns TRIM on if it is off, and tells the drive which places are free, so it wears no faster than it must. Life already used does not come back: no program can give it back.",
    );
    let (busy, other, last) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.caring.contains(&drive.number),
            s.optimising.contains(&drive.number),
            s.cared.get(&drive.number).copied(),
        )
    });
    let last = if busy {
        Some("This can take a few minutes; the computer can be used meanwhile.")
    } else {
        last.map(|how| match how {
            // Nothing is told to a drive that does not take TRIM.
            Cared::Sound if drive.trim == Some(false) => "Done just now: no faults found.",
            Cared::Sound => "Done just now: no faults found, and its free places told to it.",
            Cared::Mended => "Done just now: a fault was found and mended.",
            Cared::AtTheNextStart => {
                "A fault was found that Windows mends when it starts next. Restart to finish."
            }
            Cared::Declined => "Nothing was done: the administrator prompt was declined.",
            Cared::Failed => "Windows could not finish it. Try again after a restart.",
        })
    };
    let caption = last.map_or_else(|| about.to_owned(), |l| format!("{} {about}", tr(l)));
    let label = if busy { "Repairing…" } else { "Repair now" };
    let button = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?.describe(&format!(
        "{caption} {}",
        tr("Windows asks for administrator rights.")
    ));
    button.set_enabled(!busy && !other)?;
    let number = drive.number;
    let care = Care {
        trim_off: !trim,
        mend: letters(drive, |v| v.ntfs),
        optimise: letters(drive, |_| true),
    };
    button.on_invoke(move || take_care(number, care.clone()));
    let node = button.node();
    b.live(button);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(REPAIR),
        Some(caption.as_str()),
        Trailing::Control(node),
    )?
    .wrap(b.tree());
    Ok((row, node))
}

/// The letters of the drive's volumes that are `wanted`.
fn letters(drive: &Drive, wanted: impl Fn(&Volume) -> bool) -> Vec<char> {
    let volumes = drive.volumes.iter().filter(|v| wanted(v));
    volumes.map(|v| v.letter).collect()
}

/// Optimise now: Windows' own optimiser on the drive's volumes, what it
/// does there (TRIM on a solid-state drive), and how the last one went.
fn optimise_row(b: &mut Builder, drive: &Drive, trim: bool) -> Result<(SettingRow, NodeId)> {
    let cx = Rc::clone(b.cx());
    let how = match drive.solid {
        Some(true) if !trim => tr("TRIM is off in Windows: the drive slows down as it fills."),
        Some(true) if drive.trim == Some(false) => tr("This drive does not take TRIM."),
        Some(true) => {
            tr("TRIM is on: Windows tells the drive which places are free, which keeps it fast.")
        }
        _ => tr("Windows puts the pieces of each file back together, which keeps it fast."),
    };
    let (busy, other, last) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.optimising.contains(&drive.number),
            s.caring.contains(&drive.number),
            s.optimised.get(&drive.number).copied(),
        )
    });
    let caption = match last {
        Some(Optimised::Done) => format!("{how} {}", tr("Optimised just now.")),
        Some(Optimised::Declined) => format!(
            "{how} {}",
            tr("Not optimised: the administrator prompt was declined.")
        ),
        Some(Optimised::Failed) => format!("{how} {}", tr("Windows could not optimise it.")),
        None => how.to_owned(),
    };
    let label = if busy {
        "Optimising…"
    } else {
        "Optimise now"
    };
    // The row's caption is read with its button.
    let button = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?.describe(&format!(
        "{caption} {}",
        tr("Runs Windows' own optimiser on this drive. Windows asks for administrator rights.")
    ));
    button.set_enabled(!busy && !other)?;
    let (number, letters) = (drive.number, letters(drive, |_| true));
    button.on_invoke(move || optimise(number, letters.clone()));
    let node = button.node();
    b.live(button);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Optimise"),
        Some(caption.as_str()),
        Trailing::Control(node),
    )?;
    Ok((row, node))
}

/// A count with its thousands apart: "21,000".
pub(super) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn arabic_parts_keep_their_places() {
        assert_eq!(super::separator(false), " · ");
        assert_eq!(super::separator(true), "\u{200F} · \u{200F}");
    }

    #[test]
    fn counts_have_their_thousands_apart() {
        assert_eq!(super::grouped(0), "0");
        assert_eq!(super::grouped(565), "565");
        assert_eq!(super::grouped(21_000), "21,000");
        assert_eq!(super::grouped(1_234_567), "1,234,567");
    }
}
