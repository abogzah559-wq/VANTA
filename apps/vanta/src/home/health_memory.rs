//! The Device health page's Memory card (`07` P7): how much is in use, the
//! standby list, what is committed, the page file, the programs holding
//! the most (as Task Manager's Memory column counts them), and "Free
//! memory": the person's programs give back what they hold and are not
//! using (`EmptyWorkingSet`, Windows' documented call); Windows' own keep
//! theirs, and nothing purges the standby list.
//!
//! Read when the page is seen, on a thread of its own, and again after
//! freeing ([`vanta_health::memory`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use vanta_health::memory::{Managed, PageFile, Trimmed, Usage};
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::chart::BarMeter;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health_clean::bytes;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf, trn};

const PAGE: &str = "Device health";

/// How many programs the card names.
pub const TOP: usize = 5;

/// A program holding memory, by the name it gives itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Top {
    pub name: String,
    pub processes: u32,
    pub bytes: u64,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub usage: Option<Usage>,
    pub page_files: Vec<PageFile>,
    pub managed: Managed,
    pub top: Vec<Top>,
}

/// What reads the memory (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Seen + Send + Sync>;
/// What frees it (tests: a stand-in).
pub type Freer = Arc<dyn Fn() -> Trimmed + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    seen: Option<Seen>,
    freeing: bool,
    last: Option<Trimmed>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static FREER: Mutex<Option<Freer>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: stand-ins for reading and freeing (none: the machine's); the
/// card forgets what it read.
pub fn use_fakes(reader: Option<Reader>, freer: Option<Freer>) {
    *lock(&READER) = reader;
    *lock(&FREER) = freer;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// The memory's use, once read; none inside when Windows did not say it.
pub(super) fn usage() -> Option<Option<Usage>> {
    STATE.with(|s| s.borrow().seen.as_ref().map(|seen| seen.usage))
}

/// The memory as it is now.
fn read_here() -> Seen {
    use vanta_health::memory as m;
    let top = m::consumers_now(TOP)
        .into_iter()
        .map(|c| Top {
            name: c
                .path
                .as_ref()
                .and_then(|p| crate::app_names::file_description(&p.to_string_lossy()))
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(c.name),
            processes: c.processes,
            bytes: c.bytes,
        })
        .collect();
    Seen {
        usage: m::usage(),
        page_files: m::page_files(),
        managed: m::managed(&m::paging_files()),
        top,
    }
}

/// The read, by its thread's name.
const READ: &str = "vanta-memory-read";

/// The memory read on a thread of its own; the card shows it.
pub fn read() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let reader = lock(&READER).clone();
    let work = move || reader.map_or_else(read_here, |f| f());
    super::health::read_card(&ui, READ, read, work, |seen| {
        STATE.with(|s| s.borrow_mut().seen = Some(seen));
    });
}

/// The page is left: what was freed "just now" is no longer so.
pub(super) fn left() {
    STATE.with(|s| s.borrow_mut().last = None);
}

/// The person's programs give back what they are not using, off the UI
/// thread; then the memory is read again.
fn free() {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.freeing = true;
        s.ui.clone()
    });
    super::health::rebuild_later();
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        STATE.with(|s| s.borrow_mut().freeing = false);
        return;
    };
    let freer = lock(&FREER).clone();
    let started = std::thread::Builder::new()
        .name("vanta-memory-free".into())
        .spawn(move || {
            let done = match freer {
                Some(f) => f(),
                None => vanta_health::memory::trim(),
            };
            poster.post(move || {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.freeing = false;
                    s.last = Some(done);
                });
                super::health::changed(READ);
                read();
                super::health::rebuild_later();
            });
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().freeing = false);
        crate::log::error("health", &e);
    }
}

/// A value at a row's end, not read by itself (its row is read with it).
fn value(b: &mut Builder, text: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), text, Style::BODY, TEXT_SECONDARY).unread();
    let node = label.node();
    b.still(label);
    node
}

/// A row stating one fact: its title, the value at its end, its caption.
fn fact(b: &mut Builder, title: &str, caption: Option<&str>, text: &str) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let end = value(b, text);
    Ok(
        SettingRow::new(&cx, b.tree(), None, title, caption, Trailing::Control(end))?
            .wrap(b.tree())
            .fact(text),
    )
}

/// A drive's name in a sentence: in Arabic a right-to-left mark after
/// "C:" keeps the sentence around it in its order.
pub(super) fn drive(letter: char, arabic: bool) -> String {
    if arabic {
        format!("{letter}:\u{200F}")
    } else {
        format!("{letter}:")
    }
}

/// The drives, said in a list: "C:", "C: and D:".
fn drives(letters: &[char]) -> String {
    let arabic = crate::i18n::is_arabic();
    let names: Vec<String> = letters.iter().map(|l| drive(*l, arabic)).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => {
            let separator = if crate::i18n::is_arabic() {
                "، "
            } else {
                ", "
            };
            trf("{} and {}", &[&rest.join(separator), last])
        }
    }
}

/// What the page file row says beyond its size.
fn page_caption(files: &[PageFile], managed: Managed) -> String {
    let mut parts = Vec::new();
    let letters: Vec<char> = files.iter().filter_map(PageFile::drive).collect();
    if !letters.is_empty() {
        parts.push(trf("On {}.", &[&drives(&letters)]));
    }
    if let [one] = files {
        parts.push(trf(
            "{}% of it in use now, {}% at most since Windows started.",
            &[&one.usage.round(), &one.peak.round()],
        ));
    }
    parts.push(
        tr(match managed {
            Managed::Windows => "Windows sets its size.",
            Managed::Set => "Its size is set by hand.",
            Managed::None => {
                "Without one, programs run out of memory sooner and Windows cannot keep what it was doing when it fails."
            }
        })
        .to_owned(),
    );
    parts.join(" ")
}

/// The Memory card under `parent`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    parent: NodeId,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let (seen, freeing, last) = STATE.with(|s| {
        let s = s.borrow();
        (s.seen.clone(), s.freeing, s.last)
    });
    let Some(seen) = seen else {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading the memory…"),
            Some(tr("What is in use and what holds it, read now.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Memory"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    };
    let mut rows = Vec::new();
    if let Some(u) = seen.usage {
        // In use, on a meter.
        let ends = b.tree().add(
            Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::default(),
        );
        let load = u.load();
        let meter = BarMeter::new(&cx, b.tree(), tr("In use"), f64::from(load) / 100.0)?;
        let figure = trf("{}%", &[&load]);
        meter.set_text(&figure);
        b.tree().append(ends, meter.node());
        b.live(meter);
        let shown = value(b, &figure);
        b.tree().append(ends, shown);
        let caption = trf(
            "{} of {} in use; {} available.",
            &[&bytes(u.in_use()), &bytes(u.total), &bytes(u.available)],
        );
        rows.push(
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("In use"),
                Some(caption.as_str()),
                Trailing::Control(ends),
            )?
            .fact(&figure),
        );
        if let Some(standby) = u.standby {
            rows.push(fact(
                b,
                tr("Standby"),
                Some(tr("Files Windows keeps in memory to open them faster. It counts as available: programs get it the moment they need it.")),
                &bytes(standby),
            )?);
        }
        rows.push(fact(
            b,
            tr("Committed"),
            Some(tr("What programs have asked for, in memory and the page file together. Past the limit they cannot get more.")),
            &trf("{} of {}", &[&bytes(u.committed), &bytes(u.commit_limit)]),
        )?);
        let room = if seen.managed == Managed::None {
            tr("None").to_owned()
        } else {
            bytes(u.page_files())
        };
        rows.push(fact(
            b,
            tr("Page file"),
            Some(page_caption(&seen.page_files, seen.managed).as_str()),
            &room,
        )?);
    }

    // Free memory.
    let mut caption = tr("Your programs give back the memory they hold and are not using, and take it again as they need it. Windows' own keep theirs.").to_owned();
    if let Some(done) = last {
        caption.push(' ');
        caption.push_str(&trf(
            "Programs gave back {} just now.",
            &[&bytes(done.freed)],
        ));
    }
    let label = if freeing { "Freeing…" } else { "Free memory" };
    let button = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?.describe(&caption);
    button.set_enabled(!freeing)?;
    button.on_invoke(free);
    let node = button.node();
    b.live(button);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Unused memory"),
        Some(caption.as_str()),
        Trailing::Control(node),
    )?
    .wrap(b.tree());
    index.add(
        "Free memory",
        arabic("Free memory"),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: row.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(node),
        },
    );
    rows.push(row);
    let group = SettingGroup::new(&cx, b.tree(), tr("Memory"), rows)?;
    b.tree().append(parent, group.node());
    b.live(group);

    // The programs holding the most.
    if !seen.top.is_empty() {
        let mut list = vec![SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Using the most memory"),
            Some(tr(
                "Each program with all its processes, as Task Manager's Memory column counts them.",
            )),
            Trailing::Nothing,
        )?];
        for t in &seen.top {
            let count = (t.processes > 1)
                .then(|| trn("{} processes", u64::from(t.processes), &[&t.processes]));
            list.push(fact(b, &t.name, count.as_deref(), &bytes(t.bytes))?);
        }
        let group = SettingGroup::new(&cx, b.tree(), tr("Using the most memory"), list)?;
        b.tree().append(parent, group.node());
        b.live(group);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_file_row_says_where_and_who_sizes_it() {
        crate::i18n::set_language("en");
        let f = |path: &str, usage: f64, peak: f64| PageFile {
            path: path.to_owned(),
            usage,
            peak,
        };
        assert_eq!(
            page_caption(&[f(r"C:\pagefile.sys", 9.2, 76.6)], Managed::Windows),
            "On C:. 9% of it in use now, 77% at most since Windows started. Windows sets its size."
        );
        assert_eq!(
            page_caption(
                &[
                    f(r"C:\pagefile.sys", 1.0, 2.0),
                    f(r"D:\pagefile.sys", 3.0, 4.0)
                ],
                Managed::Set
            ),
            "On C: and D:. Its size is set by hand."
        );
        assert!(page_caption(&[], Managed::None).starts_with("Without one"));
        // In Arabic "C:" does not pull the sentence's start to its end.
        assert_eq!(drive('C', true), "C:\u{200F}");
        assert_eq!(drive('C', false), "C:");
    }
}
