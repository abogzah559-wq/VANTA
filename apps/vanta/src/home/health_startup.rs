//! The Device health page's Startup card (`07` P7): what starts with
//! Windows, as Task Manager's Startup apps and Settings' Startup pages
//! show it (the Run keys and the Startup folders), with the scheduled
//! tasks that run at sign-in or when Windows starts and the services of
//! programs set to start with Windows ([`vanta_health::startup`]). Each
//! with its icon, its maker, its impact at the last sign-in and a switch.
//!
//! A switch changes Windows' own setting through the ledger (`01` §7,
//! [`crate::elevated::switch`]): the on or off that Task Manager and
//! Settings write (`StartupApproved`), the task's own, the service's start
//! type (Manual when off: it starts when a program asks for it). Turning
//! it back takes back what VANTA changed. One for every user, a task or a
//! service asks for administrator rights.
//!
//! The impact: [`follow_sign_in`] measures, 90 seconds after sign-in, what
//! each program and what it started used, as Windows does, and keeps it in
//! [`FILE`]; the card shows the last measure.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use vanta_core::ledger::{Change, Hive, Target, Value};
use vanta_health::startup::{self, Entry, Impact, Place, Use};
use vanta_ui::layout::NodeId;
use vanta_ui::text::Style;
use vanta_ui::tokens::TEXT_SECONDARY;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health_clean::bytes;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf};

const PAGE: &str = "Device health";

/// The last sign-in's measure, in the app's data folder.
pub const FILE: &str = "startup-use.json";

/// The icons' size, in DIPs (the Apps page's).
const PICTURE: f32 = 32.0;

/// An entry as the card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub entry: Entry,
    /// Its name: the program's own (its file's description), else Windows'
    /// name for it.
    pub name: String,
    /// Who made it (the program's company).
    pub maker: Option<String>,
    pub icon: Option<Pixels>,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub shown: Vec<Shown>,
    /// What each entry used at the last sign-in, by its id.
    pub used: BTreeMap<String, Use>,
}

/// What reads the entries, given the icons' size in pixels and whether
/// the page is light (tests: a stand-in).
pub type Reader = Arc<dyn Fn(u32, bool) -> Found + Send + Sync>;
/// What turns an entry on or off; why it did not (tests: a stand-in).
pub type Switcher = Arc<dyn Fn(&Entry, bool) -> std::result::Result<(), String> + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    look: (u32, bool),
    found: Option<Found>,
    /// The entry being changed, and what it was asked to be.
    switching: Option<(String, bool)>,
    /// The last change that did not happen: the entry's name and why.
    failed: Option<(String, String)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static SWITCHER: Mutex<Option<Switcher>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: stand-ins for reading and switching (none: Windows'); the card
/// forgets what it read.
pub fn use_fakes(reader: Option<Reader>, switcher: Option<Switcher>) {
    *lock(&READER) = reader;
    *lock(&SWITCHER) = switcher;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// How many programs start with Windows, and those that slow the sign-in,
/// once read.
pub(super) fn starts() -> Option<super::health_score::Starts> {
    STATE.with(|s| {
        s.borrow().found.as_ref().map(|found| {
            let on = || found.shown.iter().filter(|s| s.entry.on);
            super::health_score::Starts {
                on: on().count(),
                all: found.shown.len(),
                slow: on()
                    .filter(|s| {
                        found
                            .used
                            .get(&s.entry.id())
                            .is_some_and(|u| startup::impact(*u) == Impact::High)
                    })
                    .map(|s| s.name.clone())
                    .collect(),
            }
        })
    })
}

/// The ledger's source for `e`'s switch.
pub fn source(e: &Entry) -> String {
    format!("startup:{}", e.id())
}

/// What an entry's source names: the Run value, the shortcut's file, the
/// task or the service, for "What VANTA changed".
pub fn named(source: &str) -> Option<String> {
    let (place, name) = source.strip_prefix("startup:")?.split_once(':')?;
    Some(match Place::from_key(place)? {
        Place::Task => name.rsplit('\\').next().unwrap_or(name).to_owned(),
        Place::UserFolder | Place::CommonFolder => std::path::Path::new(name)
            .file_stem()
            .map_or(name.to_owned(), |s| s.to_string_lossy().into_owned()),
        _ => name.to_owned(),
    })
}

/// The change that turns `e` on or off, at `now` (FILETIME).
pub fn change(e: &Entry, on: bool, now: u64) -> Change {
    match e.place.approved() {
        Some((machine, key)) => Change {
            target: Target::Registry {
                hive: if machine { Hive::Machine } else { Hive::User },
                key: key.to_owned(),
                name: e.name.clone(),
            },
            value: Value::Registry {
                kind: Value::REG_BINARY,
                bytes: startup::approved_value(on, now).to_vec(),
            },
        },
        None if e.place == Place::Task => Change {
            target: Target::Task {
                path: e.name.clone(),
            },
            value: Value::Flag { on },
        },
        None => Change {
            target: Target::Service {
                name: e.name.clone(),
            },
            value: Value::Start {
                code: if on { 2 } else { 3 },
                delayed: on && e.delayed,
            },
        },
    }
}

/// Whether `held`, in the place `e` is switched in, is on, as Windows
/// reads it.
pub fn is_on(e: &Entry, held: &Value) -> bool {
    match held {
        // Nothing said: a program Windows was never asked about starts.
        Value::Missing => e.place.approved().is_some(),
        Value::Registry { bytes, .. } => startup::approved_on(Some(bytes)),
        Value::Flag { on } => *on,
        Value::Start { code, .. } => *code == 2,
        _ => false,
    }
}

/// Whether changing `e` asks for administrator rights.
fn needs_rights(e: &Entry) -> bool {
    !matches!(e.place, Place::UserRun | Place::UserFolder)
}

/// The measure kept on disk.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    version: u32,
    /// The sign-in it measured (FILETIME).
    logon: u64,
    /// Processor milliseconds and bytes, by entry.
    used: BTreeMap<String, (u64, u64)>,
}

fn stored(dir: &std::path::Path) -> BTreeMap<String, Use> {
    std::fs::read(dir.join(FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Stored>(&b).ok())
        .map(|s| {
            s.used
                .into_iter()
                .map(|(id, (cpu_ms, io))| (id, Use { cpu_ms, io }))
                .collect()
        })
        .unwrap_or_default()
}

/// Services VANTA turned off: listed though they no longer start with
/// Windows, so they can be turned on again.
fn vanta_services(dir: &std::path::Path) -> Vec<String> {
    let prefix = format!("startup:{}:", Place::Service.key());
    vanta_core::ledger::Ledger::open(dir, &vanta_core::ledger::windows::Windows)
        .map(|l| {
            l.sources()
                .into_iter()
                .filter_map(|s| s.strip_prefix(&prefix).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Windows' entries as the card shows them.
fn read_here(px: u32, light: bool) -> Found {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return Found::default();
    };
    let _com = crate::desktop_icons::Com::new();
    let entries = startup::entries(&vanta_services(&dir));
    let shown = entries
        .into_iter()
        .map(|entry| {
            let program = entry
                .program
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
            let described = program
                .as_deref()
                .and_then(crate::app_names::file_description)
                .filter(|d| !d.trim().is_empty());
            let name = match entry.place {
                // Windows' own name for a service is the one it shows.
                Place::Service => entry.label.clone(),
                // Else its program's file, as Task Manager names it.
                Place::UserRun | Place::MachineRun | Place::MachineRun32 => {
                    described.or_else(|| {
                        entry
                            .program
                            .as_ref()
                            .and_then(|p| p.file_stem())
                            .map(|s| s.to_string_lossy().into_owned())
                    })
                }
                _ => described,
            }
            .or_else(|| named(&source(&entry)))
            .unwrap_or_else(|| entry.name.clone());
            let maker = program
                .as_deref()
                .and_then(|p| crate::app_names::maker_and_product(p).0)
                .filter(|m| !m.trim().is_empty());
            // Its program's icon, as Settings' Startup page shows it.
            let icon = program
                .as_deref()
                .and_then(|p| vanta_shell::icons::load_icon(p, px, light).ok())
                .or_else(|| vanta_shell::icons::generic_app_icon(px))
                .map(|i| Pixels {
                    width: i.width,
                    height: i.height,
                    bgra: i.bgra,
                });
            Shown {
                entry,
                name,
                maker,
                icon,
            }
        })
        .collect();
    Found {
        shown,
        used: stored(&dir),
    }
}

/// The read, by its thread's name.
const READ: &str = "vanta-startup-read";

/// The entries read on a thread of their own; the card shows them.
pub fn read() {
    let (ui, (px, light)) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.clone(), s.look)
    });
    let reader = lock(&READER).clone();
    let work = move || match reader {
        Some(f) => f(px, light),
        None => read_here(px, light),
    };
    super::health::read_card(&ui, READ, read, work, |found| {
        STATE.with(|s| s.borrow_mut().found = Some(found));
    });
}

/// Turns `shown` on or off off the UI thread; then reads again.
fn switch(shown: Shown, on: bool) {
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.switching = Some((shown.entry.id(), on));
        s.failed = None;
        s.ui.clone()
    });
    super::health::rebuild_later();
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        STATE.with(|s| s.borrow_mut().switching = None);
        return;
    };
    let switcher = lock(&SWITCHER).clone();
    let started = std::thread::Builder::new()
        .name("vanta-startup-switch".into())
        .spawn(move || {
            let done = match switcher {
                Some(f) => f(&shown.entry, on),
                None => switch_here(&shown.entry, on),
            };
            poster.post(move || {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    s.switching = None;
                    s.failed = done.err().map(|why| (shown.name.clone(), why));
                });
                super::health::changed(READ);
                read();
                super::health::rebuild_later();
                super::changed::elsewhere();
            });
        });
    if let Err(e) = started {
        // Not every switch greyed for good.
        STATE.with(|s| s.borrow_mut().switching = None);
        crate::log::error("health", &e);
    }
}

/// Windows' own switch, through the ledger.
fn switch_here(e: &Entry, on: bool) -> std::result::Result<(), String> {
    let dir = vanta_core::paths::data_dir().ok_or("no data folder")?;
    let _ledger = vanta_core::ledger::lock();
    let change = change(e, on, startup::now());
    crate::elevated::switch(&dir, &source(e), change, |held| is_on(e, held) == on)
}

/// The impact as Settings words it: none for one that is off.
fn impact_words(on: bool, used: Option<Use>) -> &'static str {
    if !on {
        return "No impact";
    }
    match used.map(startup::impact) {
        Some(Impact::High) => "High impact",
        Some(Impact::Medium) => "Medium impact",
        Some(Impact::Low) => "Low impact",
        None => "Not measured",
    }
}

/// What a row says under its name: its maker and impact, as Settings
/// says them, then what it used, as Task Manager's "CPU at startup" and
/// "Disk I/O at startup" count it.
fn caption(shown: &Shown, used: Option<Use>) -> String {
    let sep = super::health::separator(crate::i18n::is_arabic());
    let mut parts: Vec<String> = shown.maker.iter().cloned().collect();
    parts.push(tr(impact_words(shown.entry.on, used)).to_owned());
    if let Some(u) = used.filter(|_| shown.entry.on) {
        let seconds = format!("{:.1}", u.cpu_ms as f64 / 1000.0);
        parts.push(if u.io == 0 {
            trf("{} s of processor time at the last sign-in", &[&seconds])
        } else {
            trf(
                "{} s of processor time and {} read and written at the last sign-in",
                &[&seconds, &bytes(u.io)],
            )
        });
    }
    let mut words = parts.join(sep);
    if shown.entry.place == Place::Service && !shown.entry.on {
        if !words.is_empty() {
            words.push_str(sep);
        }
        words.push_str(tr("Starts when a program asks for it"));
    }
    words
}

/// The groups, in the card's order: their name and what they hold.
const GROUPS: [(&str, &str); 3] = [
    (
        "Apps",
        "Programs that start when you sign in. Apps from the Store have their own switches in Windows' Startup settings.",
    ),
    (
        "Tasks at sign-in",
        "Scheduled tasks of programs that run when you sign in or when Windows starts.",
    ),
    (
        "Services",
        "Services of programs that start with Windows. Turned off, one starts only when a program asks for it.",
    ),
];

fn group_of(place: Place) -> usize {
    match place {
        Place::Task => 1,
        Place::Service => 2,
        _ => 0,
    }
}

/// The Startup card under `parent`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    parent: NodeId,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let look = (
        (PICTURE * cx.scale).round() as u32,
        cx.theme == vanta_ui::tokens::Theme::Light,
    );
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ui = Rc::downgrade(&cx.ui);
        s.look = look;
    });
    let (found, switching, failed) = STATE.with(|s| {
        let s = s.borrow();
        (s.found.clone(), s.switching.clone(), s.failed.clone())
    });
    let Some(found) = found else {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading what starts with Windows…"),
            Some(tr("Apps, tasks and services, read now.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Startup"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    };

    // How many start with Windows, and how the impact is measured.
    let on = found.shown.iter().filter(|s| s.entry.on).count();
    let mut head_caption = if found.used.is_empty() {
        tr("The impact is measured at each sign-in while VANTA starts with Windows: what each program uses in the 90 seconds after it, as Windows counts it.").to_owned()
    } else {
        tr("The impact is what each program used in the 90 seconds after the last sign-in, as Windows counts it.").to_owned()
    };
    if found.shown.iter().any(|s| needs_rights(&s.entry)) {
        head_caption.push(' ');
        head_caption.push_str(tr(
            "Turning on or off one for every user, a task or a service asks for administrator rights.",
        ));
    }
    if let Some((name, why)) = &failed {
        head_caption.push(' ');
        head_caption.push_str(&if why == crate::elevated::DECLINED {
            trf(
                "The administrator prompt was declined: {} did not change.",
                &[name],
            )
        } else {
            trf("{} did not change: {}", &[name, why])
        });
    }
    let figure = trf("{} of {}", &[&on, &found.shown.len()]);
    let end = Label::new(&cx, b.tree(), &figure, Style::BODY, TEXT_SECONDARY).unread();
    let end_node = end.node();
    b.still(end);
    let head = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Start with Windows now"),
        Some(head_caption.as_str()),
        Trailing::Control(end_node),
    )?
    .wrap(b.tree())
    .fact(&figure);
    index.add(
        "Start with Windows now",
        arabic("Start with Windows now"),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: head.node(),
            scroll: Some(frame.scroll().clone()),
            control: None,
        },
    );
    let group = SettingGroup::new(&cx, b.tree(), tr("Startup"), vec![head])?;
    b.tree().append(parent, group.node());
    b.live(group);

    for (g, (title, about)) in GROUPS.iter().enumerate() {
        let mut members: Vec<&Shown> = found
            .shown
            .iter()
            .filter(|s| group_of(s.entry.place) == g)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by_key(|s| s.name.to_lowercase());
        let mut rows = vec![SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(title),
            Some(tr(about)),
            Trailing::Nothing,
        )?
        .wrap(b.tree())];
        for shown in members {
            rows.push(entry_row(b, shown, &found, switching.as_ref())?);
        }
        let group = SettingGroup::new(&cx, b.tree(), tr(title), rows)?;
        b.tree().append(parent, group.node());
        b.live(group);
    }
    Ok(())
}

/// One entry: its icon, name, maker, impact and use; its switch.
fn entry_row(
    b: &mut Builder,
    shown: &Shown,
    found: &Found,
    switching: Option<&(String, bool)>,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let id = shown.entry.id();
    let used = found.used.get(&id).copied();
    let asked = switching.filter(|(s, _)| *s == id).map(|(_, on)| *on);
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(asked.unwrap_or(shown.entry.on));
    toggle.set_enabled(switching.is_none())?;
    let words = caption(shown, used);
    let picture = Picture::new(&cx, b.tree(), PICTURE);
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        &shown.name,
        (!words.is_empty()).then_some(words.as_str()),
        Trailing::Toggle(toggle.clone()),
    )?
    .wrap(b.tree())
    .lead(b.tree(), &picture);
    picture.set_pixels(shown.icon.clone().map(Rc::new))?;
    if needs_rights(&shown.entry) {
        let mut said = words.clone();
        if !said.is_empty() {
            said.push_str(". ");
        }
        said.push_str(tr("Windows asks for administrator rights."));
        toggle.set_description(&said);
    }
    let s = shown.clone();
    toggle.on_change(move |on| switch(s.clone(), on));
    Ok(row)
}

/// Measures, 90 seconds after sign-in, what each entry used, and keeps
/// it ([`FILE`]): when VANTA starts within those 90 seconds (it starts
/// with Windows). One wait on a thread of its own, once per sign-in
/// (`docs/timers.md`).
pub fn follow_sign_in() {
    let (Some(logon), Some(dir)) = (startup::logon(), vanta_core::paths::data_dir()) else {
        return;
    };
    let until = logon + startup::WINDOW_SECS * startup::TICKS;
    let now = startup::now();
    if now >= until {
        return;
    }
    let wait = std::time::Duration::from_nanos((until - now) * 100);
    let started = std::thread::Builder::new()
        .name("vanta-startup-measure".into())
        .spawn(move || {
            std::thread::sleep(wait);
            let entries = startup::entries(&vanta_services(&dir));
            let used = startup::attribute(
                &entries,
                &startup::service_pids(),
                &startup::processes(),
                logon,
                until,
            );
            let stored = Stored {
                version: 1,
                logon,
                used: used
                    .into_iter()
                    .map(|(id, u)| (id, (u.cpu_ms, u.io)))
                    .collect(),
            };
            match serde_json::to_vec_pretty(&stored) {
                Ok(bytes) => {
                    if let Err(e) = vanta_core::settings::write_whole(dir.join(FILE), &bytes) {
                        crate::log::error("startup measure", &e);
                    }
                }
                Err(e) => crate::log::error("startup measure", &e),
            }
        });
    if let Err(e) = started {
        crate::log::error("startup measure", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(place: Place, name: &str) -> Entry {
        Entry {
            place,
            name: name.to_owned(),
            command: String::new(),
            program: Some(PathBuf::from(r"C:\App\app.exe")),
            label: None,
            on: true,
            delayed: true,
        }
    }

    #[test]
    fn what_a_place_holds_is_on_or_off_as_windows_reads_it() {
        for (place, on) in [
            (Place::UserRun, true),
            (Place::UserRun, false),
            (Place::Task, true),
            (Place::Task, false),
            (Place::Service, true),
            (Place::Service, false),
        ] {
            let e = entry(place, "Chat");
            assert_eq!(is_on(&e, &change(&e, on, 7).value), on, "{place:?} {on}");
        }
        assert!(is_on(&entry(Place::UserRun, "Chat"), &Value::Missing));
        assert!(!is_on(&entry(Place::Task, "Chat"), &Value::Missing));
    }

    #[test]
    fn each_place_is_switched_where_windows_keeps_it() {
        let off = change(&entry(Place::UserRun, "Chat"), false, 7);
        assert_eq!(
            off.target,
            Target::Registry {
                hive: Hive::User,
                key: startup::APPROVED_RUN.to_owned(),
                name: "Chat".to_owned()
            }
        );
        assert_eq!(
            off.value,
            Value::Registry {
                kind: 3,
                bytes: vec![3, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0]
            }
        );
        let common = change(&entry(Place::CommonFolder, "Tool.lnk"), true, 7);
        assert!(matches!(
            common.target,
            Target::Registry { hive: Hive::Machine, ref key, .. } if key == startup::APPROVED_FOLDER
        ));
        assert_eq!(
            change(&entry(Place::Task, r"\Vendor\Update"), false, 7),
            Change {
                target: Target::Task {
                    path: r"\Vendor\Update".to_owned()
                },
                value: Value::Flag { on: false }
            }
        );
        let svc = entry(Place::Service, "agent");
        assert_eq!(
            change(&svc, false, 7).value,
            Value::Start {
                code: 3,
                delayed: false
            }
        );
        assert_eq!(
            change(&svc, true, 7).value,
            Value::Start {
                code: 2,
                delayed: true
            }
        );
        assert!(!needs_rights(&entry(Place::UserFolder, "x")));
        assert!(needs_rights(&entry(Place::MachineRun32, "x")));
    }

    #[test]
    fn the_impact_is_worded_as_settings_words_it() {
        let used = |cpu_ms, io| Some(Use { cpu_ms, io });
        assert_eq!(impact_words(false, used(5_000, 0)), "No impact");
        assert_eq!(impact_words(true, None), "Not measured");
        assert_eq!(impact_words(true, used(2_000, 0)), "High impact");
        let mut agent = entry(Place::Service, "agent");
        agent.on = false;
        let shown = Shown {
            entry: agent,
            name: "Agent".to_owned(),
            maker: Some("Vendor".to_owned()),
            icon: None,
        };
        // Off: what it used before is not said; when it starts is.
        assert_eq!(
            caption(&shown, used(10, 10)),
            "Vendor · No impact · Starts when a program asks for it"
        );
    }

    #[test]
    fn a_source_names_what_it_switched() {
        let task = entry(Place::Task, r"\Vendor\Update at sign-in");
        assert_eq!(source(&task), r"startup:task:\Vendor\Update at sign-in");
        assert_eq!(named(&source(&task)).as_deref(), Some("Update at sign-in"));
        assert_eq!(
            named("startup:user-folder:Tool.lnk").as_deref(),
            Some("Tool")
        );
        assert_eq!(named("startup:user-run:Chat").as_deref(), Some("Chat"));
        assert_eq!(named("startup:nowhere:Chat"), None);
        assert_eq!(named("tweak:x"), None);
    }
}
