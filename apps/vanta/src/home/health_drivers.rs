//! The Device health page's GPU & drivers card (`07` P7): each graphics
//! card's driver, its version and its date; the dates of the sound,
//! network and chipset drivers, as Device Manager shows them; and Check,
//! which opens the maker's driver page (NVIDIA, AMD, Intel, as 0.1.0's)
//! or, for any other, Windows Update's optional updates, where Windows
//! offers drivers. VANTA downloads none.
//!
//! Read when the page is seen, on a thread of its own, and not otherwise
//! ([`vanta_health::drivers`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

use vanta_health::battery::Day;
use vanta_health::drivers::{self, Chipset, Driver, Kind, INTEL_PLACEHOLDER};
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health_integrity::{fact_with, group, own_direction};
use crate::i18n::{tr, trf, trn};

/// Windows Update's optional updates, where Windows offers drivers.
pub const OPTIONAL_UPDATES: &str = "ms-settings:windowsupdate-optionalupdates";

/// What reads (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Vec<Driver> + Send + Sync>;
/// What opens a page (tests: a stand-in that keeps what it was asked).
pub type Opener = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    seen: Option<Vec<Driver>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static OPENER: Mutex<Option<Opener>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: what reads the drivers and what opens a page (none: the
/// machine's); the card forgets what it read.
pub fn use_fakes(reader: Option<Reader>, opener: Option<Opener>) {
    *lock(&READER) = reader;
    *lock(&OPENER) = opener;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// The drivers, once read.
pub(super) fn seen() -> Option<Vec<Driver>> {
    STATE.with(|s| s.borrow().seen.clone())
}

/// The read, by its thread's name.
const READ: &str = "vanta-drivers-read";

/// Read on a thread of its own; the card shows it.
pub fn read() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let reader = lock(&READER).clone();
    let work = move || reader.map_or_else(drivers::read, |f| f());
    super::health::read_card(&ui, READ, read, work, |seen| {
        STATE.with(|s| s.borrow_mut().seen = Some(seen));
    });
}

/// Where Check goes for a maker: its driver page (0.1.0's), else
/// Windows Update's optional updates.
pub fn page(vendor: &str) -> &'static str {
    match vendor {
        "NVIDIA" => "https://www.nvidia.com/Download/index.aspx",
        "AMD" => "https://www.amd.com/en/support",
        "Intel" => "https://www.intel.com/content/www/us/en/download-center/home.html",
        _ => OPTIONAL_UPDATES,
    }
}

/// Opens `link`: a maker's page in the browser, or Windows Update.
pub fn open(link: &str) {
    if let Some(f) = lock(&OPENER).clone() {
        f(link);
        return;
    }
    crate::report::open(link);
}

/// A driver's date as a day ("24 October 2019").
fn date(day: Option<Day>) -> String {
    match day {
        Some(day) => super::health_battery::day_month(day, 0),
        None => tr("Not dated").to_owned(),
    }
}

/// What a driver's row says after its name: its value and caption. A
/// graphics card's driver is known by its version (NVIDIA's by its own
/// number, as its site gives it), its date said after; the others' by
/// their dates.
pub fn words(d: &Driver) -> (String, String) {
    // "VMware, Inc." ends its sentence once.
    let maker = drivers::vendor(&d.provider);
    let maker = maker.trim_end_matches('.');
    if d.windows_own() {
        return (
            tr("With Windows").to_owned(),
            trf("Comes with Windows: version {}.", &[&d.version]),
        );
    }
    let (value, mut caption) = if d.kind == Kind::Graphics {
        let dated = match d.date {
            Some(day) => trf("Dated {}", &[&date(Some(day))]),
            None => tr("Not dated").to_owned(),
        };
        match drivers::nvidia_number(&d.version).filter(|_| maker == "NVIDIA") {
            Some(n) => (
                n,
                trf(
                    "{}; Device Manager calls it version {}.",
                    &[&dated, &d.version],
                ),
            ),
            None => (d.version.clone(), trf("{}, from {}.", &[&dated, &maker])),
        }
    } else {
        (
            date(d.date),
            trf("Version {} from {}.", &[&d.version, &maker]),
        )
    };
    if d.date == Some(INTEL_PLACEHOLDER) {
        caption.push(' ');
        caption.push_str(placeholder());
    }
    (value, caption)
}

fn placeholder() -> &'static str {
    tr("Intel dates these files 18 July 1968 on purpose, so that Windows prefers any newer driver.")
}

/// What a maker's chipset row says: its value and caption.
pub fn chipset_words(c: &Chipset) -> (String, String) {
    let mut caption = trn(
        "Drivers on {} devices; the newest is version {}.",
        c.devices as u64,
        &[&c.devices, &c.newest.version],
    );
    if c.newest.date == Some(INTEL_PLACEHOLDER) {
        caption.push(' ');
        caption.push_str(placeholder());
    }
    (date(c.newest.date), caption)
}

/// The Check button: its label, what it opens, and the link.
fn check(vendor: &str) -> (&'static str, String, &'static str) {
    let link = page(vendor);
    let what = if link == OPTIONAL_UPDATES {
        tr("Opens Windows Update's optional updates, where Windows offers drivers.").to_owned()
    } else {
        trf("Opens {}'s driver page.", &[&vendor])
    };
    ("Check", what, link)
}

fn row(
    b: &mut Builder,
    title: &str,
    value: &str,
    caption: &str,
    vendor: &str,
) -> Result<SettingRow> {
    let (label, what, link) = check(vendor);
    let run: Box<dyn Fn()> = Box::new(move || open(link));
    let title = own_direction(title, crate::i18n::is_arabic());
    fact_with(b, &title, caption, value, Some((label, &what, run)))
}

/// The GPU & drivers card under `parent`.
pub fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let lone = |b: &mut Builder, title: &str, caption: &str| -> Result<()> {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(title),
            Some(tr(caption)),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("GPU & drivers"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        Ok(())
    };
    let Some(all) = STATE.with(|s| s.borrow().seen.clone()) else {
        return lone(
            b,
            "Reading the drivers…",
            "Device Manager's drivers, read now.",
        );
    };
    if all.is_empty() {
        return lone(
            b,
            "No driver to show",
            "Windows lets VANTA read none of this computer's drivers.",
        );
    }
    for (kind, title) in [
        (Kind::Graphics, "Graphics card"),
        (Kind::Sound, "Sound"),
        (Kind::Network, "Network adapter"),
    ] {
        let mut rows = Vec::new();
        for d in all.iter().filter(|d| d.kind == kind) {
            let (value, caption) = words(d);
            let name = if d.device.is_empty() {
                tr("Unknown device").to_owned()
            } else {
                d.device.clone()
            };
            let maker = drivers::vendor(&d.provider);
            rows.push(row(b, &name, &value, &caption, &maker)?);
        }
        if !rows.is_empty() {
            group(b, parent, tr(title), rows)?;
        }
    }
    let makers = drivers::chipsets(&all);
    let mut rows = Vec::new();
    for c in &makers {
        let (value, caption) = chipset_words(c);
        let title = trf("{} chipset", &[&c.vendor]);
        rows.push(row(b, &title, &value, &caption, &c.vendor)?);
    }
    let windows_own = all
        .iter()
        .filter(|d| d.kind == Kind::Chipset && d.windows_own())
        .count();
    if makers.is_empty() && windows_own > 0 {
        let caption = trn(
            "Windows' own drivers on {} devices.",
            windows_own as u64,
            &[&windows_own],
        );
        rows.push(row(
            b,
            tr("Chipset"),
            tr("With Windows"),
            &caption,
            "Microsoft",
        )?);
    }
    if !rows.is_empty() {
        group(b, parent, tr("Chipset"), rows)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver(provider: &str, version: &str, date: Option<Day>) -> Driver {
        Driver {
            kind: Kind::Graphics,
            device: "Card".into(),
            provider: provider.into(),
            version: version.into(),
            date,
        }
    }

    const DAY: Day = Day {
        year: 2019,
        month: 10,
        day: 24,
    };

    #[test]
    fn a_driver_in_words() {
        crate::i18n::set_language("en");
        // A graphics card's: its version, NVIDIA's as NVIDIA numbers it.
        assert_eq!(
            words(&driver("NVIDIA", "26.21.14.4112", Some(DAY))),
            (
                "441.12".to_owned(),
                "Dated 24 October 2019; Device Manager calls it version 26.21.14.4112.".to_owned()
            )
        );
        assert_eq!(
            words(&driver("Intel Corporation", "27.20.100.8984", Some(DAY))),
            (
                "27.20.100.8984".to_owned(),
                "Dated 24 October 2019, from Intel.".to_owned()
            )
        );
        assert_eq!(
            words(&driver("Intel Corporation", "27.20.100.8984", None)).1,
            "Not dated, from Intel."
        );
        assert_eq!(
            words(&driver("VMware, Inc.", "9.17.4.1", None)).1,
            "Not dated, from VMware, Inc."
        );
        // Another's: its date.
        let sound = Driver {
            kind: Kind::Sound,
            ..driver("NVIDIA", "1.3.40.14", Some(DAY))
        };
        assert_eq!(
            words(&sound),
            (
                "24 October 2019".to_owned(),
                "Version 1.3.40.14 from NVIDIA.".to_owned()
            )
        );
        let realtek = Driver {
            kind: Kind::Sound,
            ..driver("Realtek Semiconductor Corp.", "6.0.9143.1", None)
        };
        assert_eq!(
            words(&realtek),
            (
                "Not dated".to_owned(),
                "Version 6.0.9143.1 from Realtek.".to_owned()
            )
        );
        assert_eq!(
            words(&driver("Microsoft", "10.0.26100.1", Some(DAY))),
            (
                "With Windows".to_owned(),
                "Comes with Windows: version 10.0.26100.1.".to_owned()
            )
        );
        let chipset = Driver {
            kind: Kind::Chipset,
            ..driver("INTEL", "10.1.27.2", Some(INTEL_PLACEHOLDER))
        };
        let (value, caption) = words(&chipset);
        assert_eq!(value, "18 July 1968");
        assert!(
            caption.ends_with("so that Windows prefers any newer driver."),
            "{caption}"
        );
    }

    #[test]
    fn check_goes_to_the_maker_or_to_windows_update() {
        crate::i18n::set_language("en");
        assert_eq!(page("NVIDIA"), "https://www.nvidia.com/Download/index.aspx");
        assert_eq!(page("AMD"), "https://www.amd.com/en/support");
        assert!(page("Intel").starts_with("https://www.intel.com/"));
        assert_eq!(page("Realtek"), OPTIONAL_UPDATES);
        assert_eq!(page("Microsoft"), OPTIONAL_UPDATES);
        assert_eq!(check("Intel").1, "Opens Intel's driver page.");
        assert_eq!(
            check("Realtek").1,
            "Opens Windows Update's optional updates, where Windows offers drivers."
        );
        for link in ["NVIDIA", "AMD", "Intel"].map(page) {
            assert!(link.starts_with("https://"), "{link}");
        }
    }

    #[test]
    fn a_maker_s_chipset_in_words() {
        crate::i18n::set_language("en");
        let c = Chipset {
            vendor: "Intel".into(),
            devices: 17,
            newest: driver("Intel", "2406.5.5.0", Some(DAY)),
        };
        assert_eq!(
            chipset_words(&c),
            (
                "24 October 2019".to_owned(),
                "Drivers on 17 devices; the newest is version 2406.5.5.0.".to_owned()
            )
        );
        let one = Chipset {
            devices: 1,
            ..c.clone()
        };
        assert_eq!(
            chipset_words(&one).1,
            "Driver on 1 device; version 2406.5.5.0."
        );
    }
}
