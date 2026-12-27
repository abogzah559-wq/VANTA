//! The Device health page's System integrity card (`07` P7): Windows'
//! edition, version and build; the updates Windows Update last found;
//! whether a restart waits and why; how long Windows has run since it last
//! started fully; the drive and hardware errors of the last 30 days; the
//! devices Device Manager marks with a problem, each with a plain sentence
//! for its code; and buttons that open Windows' own tools (Windows Update,
//! Device Manager, DISM, `sfc`, Windows Memory Diagnostic) rather than
//! doing their work.
//!
//! Read when the page is seen, on a thread of its own, and not otherwise
//! ([`vanta_health::integrity`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use vanta_health::integrity::{Boot, DriveError, Errors, Integrity, Problem, Restart, Updates};
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health::separator;
use crate::i18n::{tr, trf, trn};

/// Windows' own tools the card opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    WindowsUpdate,
    DeviceManager,
    /// `DISM /Online /Cleanup-Image /RestoreHealth`, elevated.
    RepairImage,
    /// `sfc /scannow`, elevated.
    CheckFiles,
    /// Windows Memory Diagnostic (`mdsched.exe`).
    MemoryTest,
}

/// The devices with a problem named one a row, at most.
const SHOWN: usize = 5;

/// What reads (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Integrity + Send + Sync>;
/// What opens a tool (tests: a stand-in that keeps what it was asked).
pub type Opener = Arc<dyn Fn(Tool) + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    seen: Option<Integrity>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static OPENER: Mutex<Option<Opener>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: what reads and what opens Windows' tools (none: the machine's);
/// the card forgets what it read.
pub fn use_fakes(reader: Option<Reader>, opener: Option<Opener>) {
    *lock(&READER) = reader;
    *lock(&OPENER) = opener;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// Windows' state, once read.
pub(super) fn seen() -> Option<Integrity> {
    STATE.with(|s| s.borrow().seen.clone())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The read, by its thread's name.
const READ: &str = "vanta-integrity-read";

/// Read on a thread of its own; the card shows it.
pub fn read() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let reader = lock(&READER).clone();
    let work = move || reader.map_or_else(|| vanta_health::integrity::read(now()), |f| f());
    super::health::read_card(&ui, READ, read, work, |seen| {
        STATE.with(|s| s.borrow_mut().seen = Some(seen));
    });
}

/// Opens one of Windows' tools, on a thread of its own: Windows answers
/// only once the administrator prompt is.
pub fn open(tool: Tool) {
    if let Some(f) = lock(&OPENER).clone() {
        f(tool);
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-tool-open".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            if let Err(e) = open_here(tool) {
                crate::log::error("health", &e);
                super::toasts::say(tr("It could not be opened"), &e.message());
            }
        });
    if let Err(e) = started {
        crate::log::error("health", &e);
    }
}

/// [`open`] on this thread; a declined prompt is no failure.
///
/// `allow(unsafe_code)`: Windows' shell opens them; there is no safe
/// wrapper.
#[allow(unsafe_code)]
fn open_here(tool: Tool) -> Result<()> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let cmd = || {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        HSTRING::from(format!(r"{root}\System32\cmd.exe"))
    };
    let (verb, file, args) = match tool {
        Tool::WindowsUpdate => (w!("open"), HSTRING::from("ms-settings:windowsupdate"), None),
        Tool::DeviceManager => (w!("open"), HSTRING::from("devmgmt.msc"), None),
        // A console that stays open, as administrator: Windows asks.
        Tool::RepairImage => (
            w!("runas"),
            cmd(),
            Some(HSTRING::from(
                "/k DISM /Online /Cleanup-Image /RestoreHealth",
            )),
        ),
        Tool::CheckFiles => (w!("runas"), cmd(), Some(HSTRING::from("/k sfc /scannow"))),
        Tool::MemoryTest => (w!("open"), HSTRING::from("mdsched.exe"), None),
    };
    let args = args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // The thread ends right after.
        fMask: SEE_MASK_NOASYNC,
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: args,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: NUL-terminated strings that live through the call; no
    // window of ours is its owner.
    match unsafe { ShellExecuteExW(&mut info) } {
        Err(e) if e.code() != ERROR_CANCELLED.to_hresult() => Err(e),
        _ => Ok(()),
    }
}

/// "Windows 11 Home", as Settings > System > About names the edition.
pub fn edition(windows_11: bool, id: &str) -> String {
    let windows = if windows_11 {
        "Windows 11"
    } else {
        "Windows 10"
    };
    let name = match id {
        i if i.starts_with("CoreSingleLanguage") => "Home Single Language",
        i if i.starts_with("Core") => "Home",
        i if i.starts_with("ProfessionalWorkstation") => "Pro for Workstations",
        i if i.starts_with("ProfessionalEducation") => "Pro Education",
        i if i.starts_with("Professional") => "Pro",
        i if i.starts_with("Enterprise") => "Enterprise",
        i if i.starts_with("Education") => "Education",
        "" => return windows.to_owned(),
        other => other,
    };
    format!("{windows} {name}")
}

/// How a time is said: "Today, 14:32" on the page, its whole date in the
/// report, which is read on another day.
pub type When = fn(i64) -> String;

/// What the updates row says: its value and caption.
pub fn updates(u: &Updates, when: When) -> (String, String) {
    let value = if u.waiting.is_empty() {
        tr("Up to date").to_owned()
    } else {
        trf("{} waiting", &[&u.waiting.len()])
    };
    let caption = match u.checked {
        Some(at) => trf("Windows Update last checked: {}.", &[&when(at)]),
        None => tr("Windows Update has not checked yet.").to_owned(),
    };
    (value, caption)
}

/// Why a restart waits, a sentence each.
pub fn restart(why: &[Restart]) -> (String, String) {
    if why.is_empty() {
        return (
            tr("Not needed").to_owned(),
            tr("Nothing waits for a restart.").to_owned(),
        );
    }
    let said: Vec<String> = why
        .iter()
        .map(|r| match r {
            Restart::WindowsUpdate => {
                tr("Windows Update installed updates that a restart completes.").to_owned()
            }
            Restart::Servicing => tr("Windows' servicing waits for a restart.").to_owned(),
            Restart::Files(n) => trf(
                "Files to replace or delete at the next restart: {}.",
                &[&super::health::grouped(u64::from(*n))],
            ),
        })
        .collect();
    // Files alone are programs' tidying: Windows does not ask for a
    // restart for them.
    if why.iter().all(|r| matches!(r, Restart::Files(_))) {
        return (
            tr("Not needed").to_owned(),
            format!("{} {}", tr("Windows does not ask for one."), said.join(" ")),
        );
    }
    (tr("Needed").to_owned(), said.join(" "))
}

/// "2 days 8 h", "5 h 12 min": how long, as Task Manager's up time.
pub fn span(seconds: i64) -> String {
    let minutes = seconds.max(0) / 60;
    let (days, hours, mins) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        format!(
            "{} {}",
            trn("{} days", days as u64, &[&days]),
            trf("{} h", &[&hours])
        )
    } else {
        trf("{} h {} min", &[&hours, &format!("{mins:02}")])
    }
}

/// What the up time row says under its title.
pub fn up_caption(i: &Integrity) -> String {
    let Some(since) = i.up_since else {
        return String::new();
    };
    let mut s = trf(
        "Since Windows last started fully: {}.",
        &[&super::alerts::when(since)],
    );
    if let Some(start) = i.last_start.filter(|st| st.at > since + 300) {
        let how = match start.how {
            Boot::Fast => trf(
                "Last turned on with fast startup: {}; only a restart starts Windows afresh.",
                &[&super::alerts::when(start.at)],
            ),
            Boot::Hibernation => trf(
                "Last woken from hibernation: {}.",
                &[&super::alerts::when(start.at)],
            ),
            Boot::Full => String::new(),
        };
        if !how.is_empty() {
            s = format!("{s} {how}");
        }
    }
    s
}

/// The drive errors in words: "2 reads or writes tried again, 1 bad
/// block".
pub fn drive_errors(e: &Errors, when: When) -> (String, String) {
    let count = e.drive_count();
    let from = e.log_from.map(|f| {
        trf(
            "Windows' log goes back to {} only.",
            &[&super::health_battery::day_month(day(f), this_year())],
        )
    });
    if count == 0 {
        let none = tr("None logged by the drives' drivers or the file system.").to_owned();
        return (
            tr("None").to_owned(),
            from.map_or(none.clone(), |f| format!("{none} {f}")),
        );
    }
    let kinds: Vec<String> = e
        .drives
        .iter()
        .map(|(kind, n)| (kind, super::health::grouped(u64::from(*n))))
        .map(|(kind, n)| match kind {
            DriveError::BadBlock => trf("Bad blocks: {}", &[&n]),
            DriveError::Failing => trf("Warnings that the drive will fail: {}", &[&n]),
            DriveError::Controller => trf("Controller errors: {}", &[&n]),
            DriveError::Paging => trf("Failed paging reads or writes: {}", &[&n]),
            DriveError::Retried => trf("Reads or writes tried again: {}", &[&n]),
            DriveError::Reset => trf("Times the drive stopped answering and was reset: {}", &[&n]),
            DriveError::FileSystem => trf("Times the file system found damage: {}", &[&n]),
            DriveError::Other => trf("Other errors: {}", &[&n]),
        })
        .collect();
    let mut caption = format!("{}.", kinds.join(separator(crate::i18n::is_arabic())));
    if let Some(last) = e.last_drive {
        caption = format!("{caption} {}", trf("Last: {}.", &[&when(last)]));
    }
    if let Some(f) = from {
        caption = format!("{caption} {f}");
    }
    (super::health::grouped(u64::from(count)), caption)
}

/// The hardware errors (WHEA) in words.
pub fn hardware_errors(e: &Errors, when: When) -> (String, String) {
    let count = e.corrected + e.uncorrected;
    if count == 0 {
        return (
            tr("None").to_owned(),
            tr("None reported by the processor, the memory or the buses.").to_owned(),
        );
    }
    let kinds: Vec<String> = [
        ("Corrected by the hardware: {}", e.corrected),
        ("Not corrected: {}", e.uncorrected),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(said, n)| trf(said, &[&super::health::grouped(u64::from(n))]))
    .collect();
    let mut caption = format!("{}.", kinds.join(separator(crate::i18n::is_arabic())));
    if let Some(last) = e.last_hardware {
        caption = format!("{caption} {}", trf("Last: {}.", &[&when(last)]));
    }
    (super::health::grouped(u64::from(count)), caption)
}

/// Device Manager's code in a plain sentence (Microsoft's list of Device
/// Manager error codes).
pub fn problem(code: u32) -> String {
    let said = match code {
        1 => "It is not set up: updating its driver usually sets it up.",
        3 => "Its driver may be damaged, or Windows is short of memory.",
        10 => "It cannot start.",
        12 => "It cannot find enough free resources to work.",
        14 => "It works after the computer restarts.",
        18 => "Its driver needs installing again.",
        19 => "Its settings in the registry are damaged.",
        21 => "Windows is removing it.",
        22 => "It is turned off in Device Manager.",
        24 => "It is not there, or not all its drivers are installed.",
        28 => "Its driver is not installed.",
        29 => "The computer's firmware turned it off.",
        31 => "Windows cannot load its driver.",
        32 => "Its driver's service is turned off.",
        37 => "Its driver reported a failure as it started.",
        39 => "Its driver is damaged or missing.",
        40 => "Its driver's service is missing from the registry.",
        41 => "Its driver loaded but cannot find it.",
        43 => "Windows stopped it because it reported problems.",
        44 => "A program or service shut it down.",
        47 => "It was prepared for safe removal: plug it in again.",
        48 => "Its driver is blocked because it is known to cause problems.",
        52 => "Windows cannot verify its driver's signature.",
        54 => "It failed and is being reset.",
        _ => "",
    };
    if said.is_empty() {
        trf("Code {}.", &[&code])
    } else {
        format!("{} {}", trf("Code {}:", &[&code]), tr(said))
    }
}

fn this_year() -> i32 {
    chrono::Datelike::year(&chrono::Local::now())
}

/// `s` (an update's title, a device's name: Windows' own words, in its
/// language) shown in its own direction on a right-to-left page: a mark of
/// the direction of its first letter before and after it, so "2026-12
/// Cumulative Update…" keeps its date at its start.
pub fn own_direction(s: &str, rtl_page: bool) -> String {
    if !rtl_page {
        return s.to_owned();
    }
    let rtl = s
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FEFC}'));
    let mark = if rtl { '\u{200F}' } else { '\u{200E}' };
    format!("{mark}{s}{mark}")
}

/// A day of the local calendar.
fn day(at: i64) -> vanta_health::battery::Day {
    use chrono::Datelike;
    let t = chrono::DateTime::from_timestamp(at, 0)
        .map(|t| t.with_timezone(&chrono::Local).date_naive())
        .unwrap_or_default();
    vanta_health::battery::Day {
        year: u16::try_from(t.year()).unwrap_or(0),
        month: u8::try_from(t.month()).unwrap_or(1),
        day: u8::try_from(t.day()).unwrap_or(1),
    }
}

/// A row stating one fact, its value at its end and, when given, a
/// button after it that opens `tool`.
fn fact(
    b: &mut Builder,
    title: &str,
    caption: &str,
    value: &str,
    button: Option<(&'static str, &str, Tool)>,
) -> Result<SettingRow> {
    let button = button.map(|(label, what, tool)| {
        let run: Box<dyn Fn()> = Box::new(move || open(tool));
        (label, what, run)
    });
    fact_with(b, title, caption, value, button)
}

/// A row's button: its label (English, translated here), what it does
/// (said after the row's caption to a screen reader) and what it runs.
pub(super) type Act<'a> = (&'a str, &'a str, Box<dyn Fn()>);

/// A row stating one fact, its value at its end and, when given, a
/// button after it.
pub(super) fn fact_with(
    b: &mut Builder,
    title: &str,
    caption: &str,
    value: &str,
    button: Option<Act<'_>>,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    if value.is_empty() && button.is_none() {
        return SettingRow::new(&cx, b.tree(), None, title, Some(caption), Trailing::Nothing);
    }
    let ends = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props::default(),
    );
    if !value.is_empty() {
        let label = Label::new(&cx, b.tree(), value, Style::BODY, TEXT_SECONDARY).unread();
        b.tree().append(ends, label.node());
        b.still(label);
    }
    if let Some((label, what, run)) = button {
        let button = Button::new(&cx, b.tree(), tr(label), Variant::Secondary)?
            .describe(&format!("{caption} {what}"));
        button.on_invoke(run);
        b.tree().append(ends, button.node());
        b.live(button);
    }
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        title,
        Some(caption),
        Trailing::Control(ends),
    )?
    .wrap(b.tree());
    Ok(if value.is_empty() {
        row
    } else {
        row.fact(value)
    })
}

/// A group of `rows` under its heading `title`, at the end of `parent`.
pub(super) fn group(
    b: &mut Builder,
    parent: NodeId,
    title: &str,
    rows: Vec<SettingRow>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let group = SettingGroup::new(&cx, b.tree(), title, rows)?;
    let holder = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    let heading = Label::new(&cx, b.tree(), title, Style::BODY_STRONG, TEXT_PRIMARY).heading();
    b.tree().append(holder, heading.node());
    b.still(heading);
    b.tree().append(holder, group.node());
    b.tree().append(parent, holder);
    b.live(group);
    Ok(())
}

/// The System integrity card under `parent`.
pub fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let Some(i) = STATE.with(|s| s.borrow().seen.clone()) else {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading Windows' state…"),
            Some(tr("Its updates, its log and Device Manager, read now.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("System integrity"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    };

    // Windows.
    let mut rows = Vec::new();
    if let Some(build) = &i.build {
        let caption = trf(
            "Version {} · OS build {}.{}",
            &[&build.version, &build.build, &build.revision],
        );
        let name = edition(build.windows_11(), &build.edition);
        rows.push(SettingRow::new(
            &cx,
            b.tree(),
            None,
            &name,
            Some(caption.as_str()),
            Trailing::Nothing,
        )?);
    }
    let update_button = Some((
        "Windows Update",
        tr("Opens Windows Update in Settings."),
        Tool::WindowsUpdate,
    ));
    if let Some(u) = &i.updates {
        let (value, caption) = updates(u, super::alerts::when);
        rows.push(fact(b, tr("Updates"), &caption, &value, update_button)?);
        // Each its own row: a title is in its own language.
        let each = u
            .waiting
            .iter()
            .map(|t| (t, tr("Waiting to install.")))
            .chain(
                u.optional
                    .iter()
                    .map(|t| (t, tr("Optional: Settings lists it under Optional updates."))),
            );
        for (title, caption) in each {
            let title = own_direction(title, crate::i18n::is_arabic());
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                &title,
                Some(caption),
                Trailing::Nothing,
            )?);
        }
    } else {
        rows.push(fact(
            b,
            tr("Updates"),
            tr("Windows Update did not answer."),
            tr("Unknown"),
            update_button,
        )?);
    }
    let (value, caption) = restart(&i.restart);
    rows.push(fact(b, tr("Restart"), &caption, &value, None)?);
    if let Some(since) = i.up_since {
        rows.push(fact(
            b,
            tr("Up time"),
            &up_caption(&i),
            &span(now() - since),
            None,
        )?);
    }
    group(b, parent, tr("Windows"), rows)?;

    // The last 30 days' errors.
    if let Some(e) = &i.errors {
        let (value, caption) = drive_errors(e, super::alerts::when);
        let drives = fact(b, tr("Drive errors"), &caption, &value, None)?;
        let (value, caption) = hardware_errors(e, super::alerts::when);
        let hardware = fact(b, tr("Hardware errors"), &caption, &value, None)?;
        group(
            b,
            parent,
            tr("Errors in the last 30 days"),
            vec![drives, hardware],
        )?;
    }

    // Devices.
    let mut rows = Vec::new();
    let devices = i.devices.as_deref().unwrap_or_default();
    let (value, caption) = match &i.devices {
        None => (
            tr("Unknown").to_owned(),
            tr("Device Manager's list could not be read.").to_owned(),
        ),
        Some(d) if d.is_empty() => (
            tr("None").to_owned(),
            tr("Every device Device Manager lists works.").to_owned(),
        ),
        Some(d) if d.len() > SHOWN => (
            d.len().to_string(),
            trf(
                "As Device Manager marks them; the first {} here, all of them there.",
                &[&SHOWN],
            ),
        ),
        Some(d) => (
            d.len().to_string(),
            tr("As Device Manager marks them; each device's properties there say more.").to_owned(),
        ),
    };
    rows.push(fact(
        b,
        tr("Devices with a problem"),
        &caption,
        &value,
        Some((
            "Device Manager",
            tr("Opens Device Manager."),
            Tool::DeviceManager,
        )),
    )?);
    for Problem { name, code } in devices.iter().take(SHOWN) {
        let caption = problem(*code);
        let name = if name.is_empty() {
            tr("Unknown device").to_owned()
        } else {
            own_direction(name, crate::i18n::is_arabic())
        };
        rows.push(SettingRow::new(
            &cx,
            b.tree(),
            None,
            &name,
            Some(caption.as_str()),
            Trailing::Nothing,
        )?);
    }
    group(b, parent, tr("Devices"), rows)?;

    // Windows' own repair tools.
    let rights = tr("Windows asks for administrator rights.");
    let repair = fact(
        b,
        tr("Repair Windows' image"),
        &format!(
            "{} {rights}",
            tr("DISM mends the copies Windows repairs files from; run it first.")
        ),
        "",
        Some((
            "Run",
            tr("Opens DISM /RestoreHealth in a console."),
            Tool::RepairImage,
        )),
    )?;
    let check = fact(
        b,
        tr("Check system files"),
        &format!(
            "{} {rights}",
            tr("sfc checks Windows' own files and puts back damaged ones.")
        ),
        "",
        Some((
            "Run",
            tr("Opens sfc /scannow in a console."),
            Tool::CheckFiles,
        )),
    )?;
    let memory = fact(
        b,
        tr("Test the memory"),
        tr("Windows Memory Diagnostic tests the memory as the computer restarts; it asks when."),
        "",
        Some((
            "Open",
            tr("Opens Windows Memory Diagnostic."),
            Tool::MemoryTest,
        )),
    )?;
    group(
        b,
        parent,
        tr("Windows' repair tools"),
        vec![repair, check, memory],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edition_as_settings_names_it() {
        assert_eq!(edition(true, "Core"), "Windows 11 Home");
        assert_eq!(
            edition(true, "CoreSingleLanguage"),
            "Windows 11 Home Single Language"
        );
        assert_eq!(edition(false, "Professional"), "Windows 10 Pro");
        assert_eq!(edition(true, "EnterpriseS"), "Windows 11 Enterprise");
        assert_eq!(edition(true, "ServerStandard"), "Windows 11 ServerStandard");
        assert_eq!(edition(true, ""), "Windows 11");
    }

    #[test]
    fn restarts_and_spans_in_words() {
        crate::i18n::set_language("en");
        assert_eq!(restart(&[]).0, "Not needed");
        let (value, caption) = restart(&[Restart::Files(1_100)]);
        assert_eq!(value, "Not needed");
        assert_eq!(
            caption,
            "Windows does not ask for one. Files to replace or delete at the next restart: 1,100."
        );
        assert_eq!(
            restart(&[Restart::WindowsUpdate, Restart::Files(1)]).0,
            "Needed"
        );
        assert_eq!(span(2 * 86_400 + 8 * 3600 + 31 * 60), "2 days 8 h");
        assert_eq!(span(86_400 + 3600), "1 day 1 h");
        assert_eq!(span(5 * 3600 + 7 * 60), "5 h 07 min");
    }

    #[test]
    fn errors_in_words() {
        crate::i18n::set_language("en");
        let mut e = Errors::default();
        assert_eq!(drive_errors(&e, crate::home::alerts::when).0, "None");
        assert_eq!(hardware_errors(&e, crate::home::alerts::when).0, "None");
        e.drives.insert(DriveError::Retried, 2);
        e.drives.insert(DriveError::BadBlock, 1);
        let (count, caption) = drive_errors(&e, crate::home::alerts::when);
        assert_eq!(count, "3");
        assert_eq!(caption, "Bad blocks: 1 · Reads or writes tried again: 2.");
        e.corrected = 3;
        assert_eq!(
            hardware_errors(&e, crate::home::alerts::when).1,
            "Corrected by the hardware: 3."
        );
        e.uncorrected = 12_000;
        assert_eq!(
            hardware_errors(&e, crate::home::alerts::when),
            (
                "12,003".to_owned(),
                "Corrected by the hardware: 3 · Not corrected: 12,000.".to_owned()
            )
        );
        e.drives.insert(DriveError::Retried, 4_000);
        assert_eq!(drive_errors(&e, crate::home::alerts::when).0, "4,001");
    }

    #[test]
    fn windows_own_words_keep_their_direction() {
        assert_eq!(
            own_direction("2026-12 Update (KB1)", false),
            "2026-12 Update (KB1)"
        );
        assert_eq!(
            own_direction("2026-12 Update (KB1)", true),
            "\u{200E}2026-12 Update (KB1)\u{200E}"
        );
        assert_eq!(
            own_direction("2026-12 تحديث تراكمي", true),
            "\u{200F}2026-12 تحديث تراكمي\u{200F}"
        );
    }

    #[test]
    fn device_manager_codes_in_plain_words() {
        crate::i18n::set_language("en");
        assert_eq!(
            problem(43),
            "Code 43: Windows stopped it because it reported problems."
        );
        assert_eq!(problem(28), "Code 28: Its driver is not installed.");
        assert_eq!(problem(99), "Code 99.");
    }

    #[test]
    fn updates_in_words() {
        crate::i18n::set_language("en");
        let u = Updates {
            waiting: vec![],
            optional: vec!["INTEL - System".into(), "Maker - Firmware".into()],
            checked: None,
        };
        let (value, caption) = updates(&u, crate::home::alerts::when);
        assert_eq!(value, "Up to date");
        assert_eq!(caption, "Windows Update has not checked yet.");
    }
}
