//! The Device health page's Battery card (`07` P7), on a computer with a
//! battery: what it holds full of what it held new (its wear), its charge
//! cycles, what it is doing now, and Windows' battery report in short: how
//! long a full charge lasted on battery, and what it held when Windows
//! first recorded it.
//!
//! Read when the page is seen, on a thread of its own, and not otherwise
//! ([`vanta_health::battery`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta_health::battery::{Battery, Chemistry, Day, Power, Report};
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::chart::BarMeter;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::health::separator;
use crate::i18n::{tr, trf};

/// What the card shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub batteries: Vec<Battery>,
    pub report: Option<Report>,
}

/// What reads the battery (tests: a stand-in).
pub type Reader = Arc<dyn Fn() -> Seen + Send + Sync>;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    seen: Option<Seen>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The stand-ins: whether the computer has a battery, and its reader.
static PRESENT: Mutex<Option<bool>> = Mutex::new(None);
static READER: Mutex<Option<Reader>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Tests: whether there is a battery and what reads it (none: the
/// machine's); the card forgets what it read.
pub fn use_fakes(present: Option<bool>, reader: Option<Reader>) {
    *lock(&PRESENT) = present;
    *lock(&READER) = reader;
    STATE.with(|s| *s.borrow_mut() = State::default());
    super::health::forget(READ);
}

/// Whether the computer has a battery (Windows' power status: one call).
pub fn present() -> bool {
    let fake = *lock(&PRESENT);
    fake.unwrap_or_else(vanta_core::hardware::system_battery_present)
}

/// The batteries, once read; none in a computer without one.
pub(super) fn batteries() -> Option<Vec<Battery>> {
    if !present() {
        return Some(Vec::new());
    }
    STATE.with(|s| s.borrow().seen.as_ref().map(|seen| seen.batteries.clone()))
}

/// The batteries and Windows' report, as they are now.
fn read_here() -> Seen {
    let batteries = vanta_health::battery::read();
    let report = if batteries.is_empty() {
        None
    } else {
        vanta_health::battery::report()
    };
    Seen { batteries, report }
}

/// The read, by its thread's name.
const READ: &str = "vanta-battery-read";

/// The battery read on a thread of its own; the card shows it.
pub fn read() {
    if !present() {
        return;
    }
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let reader = lock(&READER).clone();
    let work = move || reader.map_or_else(read_here, |f| f());
    super::health::read_card(&ui, READ, read, work, |seen| {
        STATE.with(|s| s.borrow_mut().seen = Some(seen));
    });
}

/// Milliwatt-hours as watt-hours: "50.9 Wh".
pub fn energy(mwh: u32) -> String {
    trf("{} Wh", &[&format!("{:.1}", f64::from(mwh) / 1000.0)])
}

/// Milliwatts as watts: "25.3 W".
pub fn power(mw: i32) -> String {
    trf(
        "{} W",
        &[&format!("{:.1}", f64::from(mw.unsigned_abs()) / 1000.0)],
    )
}

/// A charge's time in use: "6 h 05 min", "45 min".
pub fn life(d: Duration) -> String {
    let minutes = (d.as_secs() + 30) / 60;
    let (h, m) = (minutes / 60, minutes % 60);
    if h == 0 {
        trf("{} min", &[&m])
    } else {
        trf("{} h {} min", &[&h, &format!("{m:02}")])
    }
}

/// "March 2022".
pub fn month_year(day: Day) -> String {
    let months = super::clock::words().months;
    let month = months[usize::from(day.month.clamp(1, 12)) - 1];
    format!("{month} {}", day.year)
}

/// "21 December", with its year when it is not `this_year`'s.
pub fn day_month(day: Day, this_year: i32) -> String {
    let months = super::clock::words().months;
    let month = months[usize::from(day.month.clamp(1, 12)) - 1];
    if i32::from(day.year) == this_year {
        format!("{} {month}", day.day)
    } else {
        format!("{} {month} {}", day.day, day.year)
    }
}

/// The share of what it held new that it holds now, and what it has
/// worn, to the tenth: the two add up to 100.
pub fn kept_and_worn(b: &Battery) -> Option<(f64, f64)> {
    let worn = (b.wear()? * 10.0).round() / 10.0;
    Some(((100.0 - worn).max(0.0), worn))
}

fn chemistry(c: &Chemistry) -> String {
    match c {
        Chemistry::LithiumIon => tr("Lithium-ion").to_owned(),
        Chemistry::LithiumPolymer => tr("Lithium polymer").to_owned(),
        Chemistry::NickelMetalHydride => tr("Nickel–metal hydride").to_owned(),
        Chemistry::NickelCadmium => tr("Nickel–cadmium").to_owned(),
        Chemistry::LeadAcid => tr("Lead–acid").to_owned(),
        Chemistry::Other(code) => code.clone(),
    }
}

/// The battery's own row: its maker, what it is made of, its voltage.
pub fn about(b: &Battery) -> String {
    let mut parts = Vec::new();
    if !b.maker.is_empty() {
        parts.push(b.maker.clone());
    }
    if let Some(c) = &b.chemistry {
        parts.push(chemistry(c));
    }
    if let Some(mv) = b.voltage {
        parts.push(trf("{} V", &[&format!("{:.1}", f64::from(mv) / 1000.0)]));
    }
    parts.join(separator(crate::i18n::is_arabic()))
}

/// What the capacity row says: what it holds full, of what it held new.
pub fn capacity_caption(b: &Battery) -> String {
    let worn = kept_and_worn(b)
        .map(|(_, w)| format!("{w:.1}"))
        .unwrap_or_default();
    if b.in_mwh {
        trf(
            "Holds {} when full, of {} when new: it has worn {}%.",
            &[&energy(b.full), &energy(b.design), &worn],
        )
    } else {
        trf("It has worn {}% of what it held when new.", &[&worn])
    }
}

/// What the charge row says it is doing now.
pub fn doing(b: &Battery) -> String {
    let rate = b.rate.filter(|r| *r != 0).map(power);
    let full = b.charge().is_some_and(|c| c >= 99.5);
    if full && matches!(b.power, Power::Charging | Power::PluggedIn) {
        return tr("Fully charged.").to_owned();
    }
    match (b.power, rate) {
        (Power::Charging, Some(r)) => trf("Charging at {}.", &[&r]),
        (Power::Charging, None) => tr("Charging.").to_owned(),
        (Power::Discharging, Some(r)) => trf("On battery, using {}.", &[&r]),
        (Power::Discharging, None) => tr("On battery.").to_owned(),
        (Power::PluggedIn, _) => tr("Plugged in, not charging.").to_owned(),
        (Power::Unknown, _) => String::new(),
    }
}

/// A row stating one fact: its title, the value at its end, its caption.
fn fact(b: &mut Builder, title: &str, caption: Option<&str>, text: &str) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), text, Style::BODY, TEXT_SECONDARY).unread();
    let end = label.node();
    b.still(label);
    Ok(
        SettingRow::new(&cx, b.tree(), None, title, caption, Trailing::Control(end))?
            .wrap(b.tree())
            .fact(text),
    )
}

/// A row that says only what it says.
fn line(b: &mut Builder, title: &str, caption: &str) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    SettingRow::new(&cx, b.tree(), None, title, Some(caption), Trailing::Nothing)
}

/// One battery's rows.
fn rows(b: &mut Builder, battery: &Battery, report: Option<&Report>) -> Result<Vec<SettingRow>> {
    let cx = Rc::clone(b.cx());
    let mut rows = Vec::new();
    let name = if battery.name.is_empty() {
        tr("Battery")
    } else {
        battery.name.as_str()
    };
    let about = about(battery);
    rows.push(SettingRow::new(
        &cx,
        b.tree(),
        None,
        name,
        (!about.is_empty()).then_some(about.as_str()),
        Trailing::Nothing,
    )?);

    // What it holds full, of new, on a meter.
    if let Some((kept, _)) = kept_and_worn(battery) {
        let ends = b.tree().add(
            Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::default(),
        );
        let figure = trf("{}%", &[&format!("{kept:.1}")]);
        let meter = BarMeter::new(&cx, b.tree(), tr("Capacity"), kept / 100.0)?;
        meter.set_text(&figure);
        b.tree().append(ends, meter.node());
        b.live(meter);
        let label = Label::new(&cx, b.tree(), &figure, Style::BODY, TEXT_SECONDARY).unread();
        b.tree().append(ends, label.node());
        b.still(label);
        let caption = capacity_caption(battery);
        rows.push(
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Capacity"),
                Some(caption.as_str()),
                Trailing::Control(ends),
            )?
            .wrap(b.tree())
            .fact(&figure),
        );
    }
    if let Some(cycles) = battery.cycles {
        rows.push(fact(
            b,
            tr("Charge cycles"),
            Some(tr(
                "Each is a full charge's worth used, over its whole life.",
            )),
            &cycles.to_string(),
        )?);
    }
    if let Some(charge) = battery.charge() {
        let caption = doing(battery);
        rows.push(fact(
            b,
            tr("Charge"),
            (!caption.is_empty()).then_some(caption.as_str()),
            &trf("{}%", &[&format!("{charge:.0}")]),
        )?);
    }
    if let Some(life_) = report.and_then(|r| r.life) {
        let caption = trf(
            "On a full charge, as Windows measured it up to {}; {} when it was new.",
            &[
                &day_month(life_.until, chrono::Datelike::year(&chrono::Local::now())),
                &life(life_.design),
            ],
        );
        rows.push(fact(
            b,
            tr("Battery life"),
            Some(caption.as_str()),
            &life(life_.full),
        )?);
    }
    if let (Some((day, full)), true) = (report.and_then(|r| r.first), battery.in_mwh) {
        let caption = trf(
            "What it held when full in {}, where Windows' battery report begins.",
            &[&month_year(day)],
        );
        rows.push(fact(
            b,
            tr("First recorded capacity"),
            Some(caption.as_str()),
            &energy(full),
        )?);
    }
    Ok(rows)
}

/// The Battery card under `parent`: nothing on a computer without one.
pub fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let seen = STATE.with(|s| s.borrow().seen.clone());
    let mut groups = Vec::new();
    match seen {
        None => groups.push(vec![line(
            b,
            tr("Reading the battery…"),
            tr("What it holds and how it is wearing, read now."),
        )?]),
        Some(s) if s.batteries.is_empty() => groups.push(vec![line(
            b,
            tr("No battery to show"),
            tr("Windows gives VANTA none of this battery's figures."),
        )?]),
        Some(s) => {
            for battery in &s.batteries {
                groups.push(rows(b, battery, s.report.as_ref())?);
            }
        }
    }
    let several = groups.len() > 1;
    for (i, rows) in groups.into_iter().enumerate() {
        // Several are told apart as Windows' report tells them: Battery 1, 2.
        let name = if several {
            trf("Battery {}", &[&(i + 1)])
        } else {
            tr("Battery").to_owned()
        };
        let group = SettingGroup::new(&cx, b.tree(), &name, rows)?;
        b.tree().append(parent, group.node());
        b.live(group);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery() -> Battery {
        Battery {
            name: "Cell 1".into(),
            maker: "Maker".into(),
            chemistry: Some(Chemistry::LithiumIon),
            in_mwh: true,
            design: 55_237,
            full: 50_867,
            cycles: Some(416),
            now: Some(49_538),
            rate: Some(25_300),
            voltage: Some(17_238),
            power: Power::Charging,
        }
    }

    #[test]
    fn the_figures_in_words() {
        crate::i18n::set_language("en");
        let b = battery();
        assert_eq!(energy(50_867), "50.9 Wh");
        assert_eq!(power(-8_140), "8.1 W");
        assert_eq!(
            life(Duration::from_secs(6 * 3600 + 5 * 60 + 10)),
            "6 h 05 min"
        );
        assert_eq!(life(Duration::from_secs(45 * 60)), "45 min");
        assert_eq!(
            capacity_caption(&b),
            "Holds 50.9 Wh when full, of 55.2 Wh when new: it has worn 7.9%."
        );
        assert_eq!(about(&b), "Maker · Lithium-ion · 17.2 V");
        assert_eq!(doing(&b), "Charging at 25.3 W.");
        let mut down = b.clone();
        down.power = Power::Discharging;
        down.rate = Some(-8_140);
        assert_eq!(doing(&down), "On battery, using 8.1 W.");
        down.power = Power::PluggedIn;
        down.rate = Some(0);
        assert_eq!(doing(&down), "Plugged in, not charging.");
        let day = Day {
            year: 2022,
            month: 3,
            day: 21,
        };
        assert_eq!(month_year(day), "March 2022");
        assert_eq!(day_month(day, 2022), "21 March");
        assert_eq!(day_month(day, 2023), "21 March 2022");
        // The meter's figure and the wear add up to 100.
        assert_eq!(kept_and_worn(&b), Some((92.1, 7.9)));
        let mut full = b.clone();
        full.now = Some(full.full);
        full.rate = Some(0);
        assert_eq!(doing(&full), "Fully charged.");
        full.power = Power::PluggedIn;
        assert_eq!(doing(&full), "Fully charged.");
        full.power = Power::Discharging;
        assert_eq!(doing(&full), "On battery.");
        // Relative units: only the share can be said.
        let mut relative = b;
        relative.in_mwh = false;
        assert_eq!(
            capacity_caption(&relative),
            "It has worn 7.9% of what it held when new."
        );
    }
}
