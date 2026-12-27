//! The Device health page's Cleanup card (`07` P7): what Windows and the
//! programs left behind, each row with how much can go and a tick, as
//! Windows 11's Temporary files page lists them; "Clean" for the ticked
//! rows, and "Delete temporary files" and "Empty Recycle Bin" on their own
//! rows. A row whose files cannot be had back says so. What only an
//! administrator may delete goes through the elevated task, one prompt
//! for all of it. What was freed is what the rows held before less what
//! they hold after, as Windows counts its own cleaning.
//!
//! Measured when the page is seen, on a thread of its own, and again
//! after each cleaning ([`vanta_health::cleanup`] lists the places).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use vanta_core::settings::Settings;
use vanta_health::cleanup::{Places, Size, What};
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Checkbox;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Checked, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::options::Index;
use super::overview;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf};

const PAGE: &str = "Device health";

/// Storage Sense's choices for the downloads.
pub const DAYS: [u16; 4] = [1, 14, 30, 60];

/// A row as measured: how much can go (none: only an administrator may
/// see how much there is).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub what: What,
    pub size: Option<Size>,
}

/// What a cleaning did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleaned {
    /// The drives' free space after, less before.
    pub freed: u64,
    /// The administrator prompt was declined: the machine's part stayed.
    pub declined: bool,
}

/// What measures the rows, the downloads' days given (tests: a stand-in).
pub type Measurer = Arc<dyn Fn(u16) -> Vec<Row> + Send + Sync>;
/// What cleans the rows given (tests: a stand-in).
pub type Cleaner = Arc<dyn Fn(&[What], u16) -> Cleaned + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    rows: Option<Vec<Row>>,
    /// The downloads' days the rows were measured with.
    days: Option<u16>,
    measuring: bool,
    cleaning: bool,
    last: Option<Cleaned>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static MEASURER: Mutex<Option<Measurer>> = Mutex::new(None);
static CLEANER: Mutex<Option<Cleaner>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: stand-ins for measuring and cleaning (none: the machine's); the
/// card forgets what it measured.
pub fn use_fakes(measurer: Option<Measurer>, cleaner: Option<Cleaner>) {
    *lock(&MEASURER) = measurer;
    *lock(&CLEANER) = cleaner;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

fn data_dir() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir()
}

fn stored() -> vanta_core::settings::Settings {
    data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

fn save(change: impl FnOnce(&mut vanta_core::settings::Settings)) {
    let Some(dir) = data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("health", &e);
    }
}

/// The rows ticked: the person's, or Windows 11's at first.
pub fn ticked(s: &vanta_core::settings::Settings) -> Vec<What> {
    match &s.clean_ticked {
        Some(keys) => keys.iter().filter_map(|k| What::from_key(k)).collect(),
        None => What::all()
            .into_iter()
            .filter(|w| w.ticked_at_first())
            .collect(),
    }
}

fn days(s: &vanta_core::settings::Settings) -> u16 {
    if DAYS.contains(&s.clean_download_days) {
        s.clean_download_days
    } else {
        60
    }
}

/// `what` ticked or not, saved.
fn tick(what: What, on: bool) {
    save(|s| {
        let mut now = ticked(s);
        now.retain(|w| *w != what);
        if on {
            now.push(what);
        }
        // In the card's order.
        let order = What::all();
        now.sort_by_key(|w| order.iter().position(|o| o == w));
        s.clean_ticked = Some(now.iter().map(|w| w.key()).collect());
    });
    super::health::rebuild_later();
}

/// The read, by its thread's name.
const READ: &str = "vanta-clean-measure";

/// The rows measured on a thread of their own; the card shows them.
pub fn read() {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.measuring = s.ui.strong_count() > 0;
        s.ui.clone()
    });
    let measurer = lock(&MEASURER).clone();
    let d = days(&stored());
    let work = move || match measurer {
        Some(f) => f(d),
        None => measure(d),
    };
    super::health::read_card(&ui, READ, read, work, move |rows| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.rows = Some(rows);
            s.days = Some(d);
            s.measuring = false;
        });
    });
}

/// The page is left: what was cleaned "just now" is no longer so.
pub(super) fn left() {
    STATE.with(|s| s.borrow_mut().last = None);
}

/// `whats` cleaned off the UI thread; then measured again.
fn clean(whats: Vec<What>) {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.cleaning = true;
        s.ui.clone()
    });
    super::health::rebuild_later();
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        STATE.with(|s| s.borrow_mut().cleaning = false);
        return;
    };
    let cleaner = lock(&CLEANER).clone();
    let d = days(&stored());
    let started = std::thread::Builder::new()
        .name("vanta-clean".into())
        .spawn(move || {
            let done = match cleaner {
                Some(f) => f(&whats, d),
                None => clean_here(&whats, d),
            };
            poster.post(move || {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.cleaning = false;
                    s.last = Some(done);
                });
                super::health::changed(READ);
                read();
                super::health::rebuild_later();
            });
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().cleaning = false);
        crate::log::error("health", &e);
    }
}

/// The places as Windows names them for this account.
fn places() -> Option<Places> {
    let dir = data_dir()?;
    Places::here(replay_folders(&stored(), &dir))
}

/// Where a replay keeps its pieces on the drive: VANTA's own folder and,
/// when one is chosen, that one (what an ended run left in them goes).
fn replay_folders(s: &Settings, dir: &Path) -> Vec<PathBuf> {
    let mut folders = vec![dir.join("replay")];
    let chosen = s.capture_buffer_folder.trim();
    if !chosen.is_empty() {
        folders.push(PathBuf::from(chosen).join("VANTA replay"));
    }
    folders
}

/// Each row on this computer measured (a browser not installed, an old
/// Windows not kept: no row).
fn measure(days: u16) -> Vec<Row> {
    use vanta_health::cleanup as c;
    let Some(p) = places() else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut rows = Vec::new();
    for what in What::all() {
        match what {
            What::Browser(b) if !c::has_browser(b, &p) => continue,
            What::WindowsOld if !p.system_drive.join("Windows.old").is_dir() => continue,
            _ => {}
        }
        rows.push(Row {
            what,
            size: size_of(what, &p, days, now),
        });
    }
    rows
}

/// What a row holds that can go, or nothing when only an administrator
/// may look.
fn size_of(what: What, p: &Places, days: u16, now: SystemTime) -> Option<Size> {
    use vanta_health::cleanup as c;
    match what {
        What::RecycleBin => c::recycle_bin(),
        // None of them can go: they are still to be installed.
        What::UpdateCache if vanta_health::integrity::downloads_wait() => Some(Size::default()),
        What::DeliveryOptimisation => c::delivery_optimisation_size().map(|bytes| Size {
            bytes,
            files: 0,
            partly: false,
        }),
        _ => {
            let size = c::measure_all(what, p, days, now);
            // Nothing seen and some of it unseen: only an administrator
            // may look (Windows' own temporary files).
            (!(size.partly && size.files == 0)).then_some(size)
        }
    }
}

/// What `whats` hold that can be seen, together.
fn held(whats: &[What], p: &Places, days: u16) -> u64 {
    let now = SystemTime::now();
    whats
        .iter()
        .filter_map(|w| size_of(*w, p, days, now))
        .map(|s| s.bytes)
        .sum()
}

/// `whats` cleaned: the person's part here, the machine's through the
/// elevated task (one prompt for all of it).
///
/// What was freed is what the rows held before less what they hold after,
/// as Windows counts what its own cleaning frees. The drive's free space
/// says less: Windows keeps a reserve that temporary files use first, and
/// other programs write meanwhile.
fn clean_here(whats: &[What], days: u16) -> Cleaned {
    use crate::elevated::{ask, Asked, Machine, Operation};
    use vanta_health::cleanup as c;
    let Some(p) = places() else {
        return Cleaned {
            freed: 0,
            declined: false,
        };
    };
    let before = held(whats, &p, days);
    let mut declined = false;
    let now = SystemTime::now();
    for what in whats {
        match what {
            What::RecycleBin => {
                c::empty_recycle_bin();
            }
            _ => {
                c::clean_all(*what, &p, days, false, now);
            }
        }
    }
    let machine: Vec<Operation> = whats
        .iter()
        .filter_map(|w| Machine::of(*w))
        .map(|what| Operation::Clean { what })
        .collect();
    if let (false, Some(dir)) = (machine.is_empty(), data_dir()) {
        declined = matches!(ask(&dir, machine), Asked::Declined);
    }
    Cleaned {
        freed: before.saturating_sub(held(whats, &p, days)),
        declined,
    }
}

/// A size as Explorer writes it: KB below a megabyte, MB below a gigabyte.
pub fn bytes(n: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let v = n as f64;
    if v >= 1024.0 * MIB {
        overview::size(n)
    } else if v >= MIB {
        let mb = v / MIB;
        let shown = if mb >= 100.0 {
            format!("{mb:.0}")
        } else if mb >= 10.0 {
            format!("{mb:.1}")
        } else {
            format!("{mb:.2}")
        };
        trf("{} MB", &[&shown])
    } else {
        // Explorer rounds up: a file of a few bytes is "1 KB".
        trf("{} KB", &[&(v / KIB).ceil()])
    }
}

/// A row's name.
fn name(what: What) -> String {
    match what {
        What::Temp => tr("Temporary files").to_owned(),
        What::WindowsTemp => tr("Windows' temporary files").to_owned(),
        What::UpdateCache => tr("Windows Update files").to_owned(),
        What::DeliveryOptimisation => tr("Delivery Optimisation files").to_owned(),
        What::Thumbnails => tr("Thumbnails").to_owned(),
        What::CrashDumps => tr("Crash dumps and error reports").to_owned(),
        What::ShaderCaches => tr("Shader caches").to_owned(),
        What::Browser(b) => trf("{} cache", &[&b.name()]),
        What::Replay => tr("Replay leftovers").to_owned(),
        What::RecycleBin => tr("Recycle Bin").to_owned(),
        What::Downloads => tr("Old downloads").to_owned(),
        What::WindowsOld => tr("Previous Windows installation").to_owned(),
    }
}

/// Whether Windows notes when a file was opened (tests: it does).
fn opens_are_noted() -> bool {
    lock(&MEASURER).is_some() || vanta_health::cleanup::opens_are_noted()
}

/// What a row holds, in a sentence; then whether it is gone for good. Its
/// tick also says whether Windows asks for rights, and the size.
fn caption(what: What) -> String {
    let what_it_is = match what {
        What::Temp => "Files programs left in your temporary folder, untouched for a week.",
        What::WindowsTemp => {
            "Windows' own, untouched for a week. Only administrators can see how much there is."
        }
        What::UpdateCache => "Updates Windows downloaded and has installed.",
        What::DeliveryOptimisation => {
            "Copies of updates Windows keeps to share with other computers."
        }
        What::Thumbnails => "Explorer makes them again when a folder is opened.",
        What::CrashDumps => "What programs and Windows wrote when they failed.",
        What::ShaderCaches => {
            "The graphics card's compiled shaders: games make them again, slower the first time."
        }
        What::Browser(_) => {
            "Pages and pictures the browser keeps; it fetches them again. Close it first for all of it to go."
        }
        What::Replay => "Pieces of the instant replay that a closed run left on the drive.",
        What::RecycleBin => "What you deleted, on every drive.",
        What::Downloads if opens_are_noted() => {
            "Files in Downloads untouched for as many days as chosen below."
        }
        What::Downloads => {
            "Files in Downloads as old as chosen below, even ones you still open: Windows keeps no note of that here."
        }
        What::WindowsOld => {
            "What an upgrade kept to go back to the Windows before; without it there is no going back."
        }
    };
    let mut parts = vec![tr(what_it_is).to_owned()];
    if what == What::RecycleBin {
        parts.push(tr("Emptied for good: nothing in it can be brought back.").to_owned());
    } else if what.permanent() {
        parts.push(tr("Deleted for good: it does not go to the Recycle Bin.").to_owned());
    }
    parts.join(" ")
}

/// What the tick says: the caption, whether Windows asks for rights, and
/// the size the row shows.
fn tick_words(what: What, size: Option<Size>) -> String {
    let mut words = caption(what);
    if what.needs_rights() {
        words.push(' ');
        words.push_str(tr("Windows asks for administrator rights."));
    }
    if let Some(s) = size {
        words.push(' ');
        words.push_str(&bytes(s.bytes));
    }
    words
}

/// The days' words.
fn days_words(d: u16) -> String {
    tr(match d {
        1 => "1 day",
        14 => "14 days",
        30 => "30 days",
        _ => "60 days",
    })
    .to_owned()
}

/// The Cleanup card under `parent`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    parent: NodeId,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let (rows, cleaning, last, measured_for) = STATE.with(|s| {
        let s = s.borrow();
        (s.rows.clone(), s.cleaning, s.last, s.days)
    });
    let settings = stored();
    let chosen = ticked(&settings);
    // The days were changed since: Clean waits for the size that goes with
    // them, so that no more is deleted than the page says.
    let late = chosen.contains(&What::Downloads) && measured_for != Some(days(&settings));
    let Some(rows) = rows else {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Measuring what can go…"),
            Some(tr(
                "What Windows and your programs left behind, measured now.",
            )),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Cleanup"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    };
    let on: Vec<&Row> = rows.iter().filter(|r| chosen.contains(&r.what)).collect();
    let total: u64 = on.iter().filter_map(|r| r.size).map(|s| s.bytes).sum();

    // The ticked rows' total and Clean.
    let mut head_caption = trf("{} in the ticked rows.", &[&bytes(total)]);
    // What cannot be brought back, said where the click is.
    let gone: Vec<String> = on
        .iter()
        .filter(|r| r.what.permanent())
        .map(|r| name(r.what))
        .collect();
    if !gone.is_empty() {
        let separator = if crate::i18n::is_arabic() {
            "، "
        } else {
            ", "
        };
        head_caption.push(' ');
        head_caption.push_str(&trf(
            "Gone for good, with no way back: {}.",
            &[&gone.join(separator)],
        ));
    }
    // Said once, where the prompt starts, not on each row.
    if on.iter().any(|r| r.what.needs_rights()) {
        head_caption.push(' ');
        head_caption.push_str(tr(
            "Windows asks for administrator rights once, for what is its own.",
        ));
    }
    if late {
        head_caption.push(' ');
        head_caption.push_str(tr("Measuring what can go…"));
    }
    if let Some(done) = last {
        head_caption.push(' ');
        head_caption.push_str(&trf("Freed {} just now.", &[&bytes(done.freed)]));
        if done.declined {
            head_caption.push(' ');
            head_caption.push_str(tr(
                "The administrator prompt was declined: Windows' own files stayed.",
            ));
        }
    }
    let label = if cleaning { "Cleaning…" } else { "Clean" };
    let clean_button =
        Button::new(&cx, b.tree(), tr(label), Variant::Primary)?.describe(&head_caption);
    clean_button.set_enabled(!cleaning && !late && !on.is_empty())?;
    let whats: Vec<What> = on.iter().map(|r| r.what).collect();
    clean_button.on_invoke(move || {
        // A row unticked a moment ago stays, though the page is not built
        // again yet.
        let still = ticked(&stored());
        let whats: Vec<What> = whats
            .iter()
            .copied()
            .filter(|w| still.contains(w))
            .collect();
        if !whats.is_empty() {
            clean(whats);
        }
    });
    let node = clean_button.node();
    b.live(clean_button);
    let head = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Ticked to clean"),
        Some(head_caption.as_str()),
        Trailing::Control(node),
    )?
    // Read with the total it holds.
    .fact(&bytes(total));
    index.add(
        "Clean",
        arabic("Clean"),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: head.node(),
            scroll: Some(frame.scroll().clone()),
            control: Some(node),
        },
    );
    let group = SettingGroup::new(&cx, b.tree(), tr("Cleanup"), vec![head])?;
    b.tree().append(parent, group.node());
    b.live(group);

    // A row for each thing that can go.
    let mut list = Vec::new();
    for row in &rows {
        list.push(one_row(
            b,
            frame,
            page,
            index,
            row,
            chosen.contains(&row.what),
            cleaning,
        )?);
        if row.what == What::Downloads {
            list.push(days_row(b, &settings)?);
        }
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("What can go"), list)?;
    b.tree().append(parent, group.node());
    b.live(group);
    Ok(())
}

/// One row: its name, what it holds, its size, its own button (temporary
/// files, the Recycle Bin) and its tick.
fn one_row(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    row: &Row,
    on: bool,
    cleaning: bool,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let what = row.what;
    let title = name(what);
    let words = tick_words(what, row.size);
    let ends = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props::default(),
    );
    let own = match what {
        What::Temp => Some("Delete temporary files"),
        What::RecycleBin => Some("Empty Recycle Bin"),
        _ => None,
    };
    let mut own_node = None;
    if let Some(label) = own {
        let button = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?.describe(&words);
        let nothing = row.size.is_some_and(|s| s.files == 0 && s.bytes == 0);
        button.set_enabled(!cleaning && !nothing)?;
        button.on_invoke(move || clean(vec![what]));
        b.tree().append(ends, button.node());
        own_node = Some((label, button.node()));
        b.live(button);
    }
    // The size next to the tick, so the sizes stand in one column.
    if let Some(s) = row.size {
        let size = Label::new(&cx, b.tree(), bytes(s.bytes), Style::BODY, TEXT_SECONDARY).unread();
        b.tree().append(ends, size.node());
        b.still(size);
    }
    let tick = Checkbox::new(&cx, b.tree(), "")?
        .named(&title)
        .describe(&words)
        .checked(if on { Checked::On } else { Checked::Off });
    tick.on_change(move |c| self::tick(what, c == Checked::On));
    b.tree().append(ends, tick.node());
    let shown = Some(caption(what));
    let line = SettingRow::new(
        &cx,
        b.tree(),
        None,
        &title,
        shown.as_deref(),
        Trailing::Control(ends),
    )?
    .wrap(b.tree());
    let t = tick.clone();
    line.on_invoke(move || {
        let _ = t.toggle();
    });
    b.live(tick);
    if let Some((label, control)) = own_node {
        index.add(
            label,
            arabic(label),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: line.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    Ok(line)
}

/// The downloads' days, Storage Sense's choices.
fn days_row(b: &mut Builder, s: &vanta_core::settings::Settings) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let names: Vec<String> = DAYS.iter().map(|d| days_words(*d)).collect();
    let at = DAYS.iter().position(|d| *d == days(s));
    let select = Select::new(&cx, &layer, b.tree(), tr("Downloads go after"), &names, at)?;
    select.on_change(|i| {
        if let Some(d) = DAYS.get(i).copied() {
            save(|s| s.clean_download_days = d);
            // What goes changes with the days: a measuring that runs is
            // not the last.
            super::health::changed(READ);
            read();
            super::health::rebuild_later();
        }
    });
    let node = select.node();
    b.live(select);
    SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Downloads go after"),
        Some(tr("Untouched for this long.")),
        Trailing::Control(node),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_written_as_explorer_writes_them() {
        assert_eq!(bytes(0), "0 KB");
        assert_eq!(bytes(1), "1 KB");
        assert_eq!(bytes(1536), "2 KB");
        assert_eq!(bytes(5 * 1024 * 1024 + 300 * 1024), "5.29 MB");
        assert_eq!(bytes(250 * 1024 * 1024), "250 MB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn the_first_ticks_are_windows_and_then_the_persons() {
        let mut s = vanta_core::settings::Settings::default();
        let first = ticked(&s);
        assert!(first.contains(&What::Temp) && first.contains(&What::Thumbnails));
        assert!(!first.contains(&What::RecycleBin) && !first.contains(&What::Downloads));
        s.clean_ticked = Some(vec!["recycle-bin".into(), "nothing".into()]);
        assert_eq!(ticked(&s), [What::RecycleBin]);
        s.clean_download_days = 7;
        assert_eq!(days(&s), 60, "a day count not offered");
    }
}
