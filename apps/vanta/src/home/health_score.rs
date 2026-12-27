//! The Device health page's score (`07` P7), over its cards: one ring, 0
//! to 100, what it says, and the three things that took the most off it,
//! each leading to its card. What it is made of is
//! [`vanta_health::score`]'s (`docs/health-score.md`); it is made of what
//! the cards have read, so it comes when the last of them has, and it
//! changes with them.
//!
//! Under it the weekly check's switch ([`super::health_weekly`]) and the
//! report ([`super::health_report`]).

use std::rc::Rc;

use vanta_health::battery::Battery;
use vanta_health::drivers::Driver;
use vanta_health::drives::Drive;
use vanta_health::integrity::Integrity;
use vanta_health::memory::Usage;
use vanta_health::score::{Card as Part, Factor, Facts, Score, Standing};
use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::chart::Gauge;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{Card, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::health_heat::Session;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf, trn};

const PAGE: &str = "Device health";

/// What starts with Windows, as the score and the report count it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Starts {
    pub on: usize,
    pub all: usize,
    /// The names of those on that had a high impact at the last sign-in.
    pub slow: Vec<String>,
}

/// What the cards have read.
#[derive(Debug, Clone, Default)]
pub struct Read {
    pub drives: Vec<Drive>,
    pub memory: Option<Usage>,
    pub startup: Starts,
    pub batteries: Vec<Battery>,
    pub heat: Session,
    pub integrity: Integrity,
    pub drivers: Vec<Driver>,
}

impl Read {
    /// The cards', once each has read what it shows.
    pub fn now() -> Option<Read> {
        Some(Read {
            drives: super::health::drives()?,
            memory: super::health_memory::usage()?,
            startup: super::health_startup::starts()?,
            batteries: super::health_battery::batteries()?,
            heat: super::health_heat::session(),
            integrity: super::health_integrity::seen()?,
            drivers: super::health_drivers::seen()?,
        })
    }

    /// The score they make at `now` (seconds since 1970).
    pub fn score(&self, now: i64) -> Score {
        Score::of(&Facts {
            drives: &self.drives,
            integrity: Some(&self.integrity),
            batteries: &self.batteries,
            memory: self.memory.map(|u| u.load()),
            slow_starts: u32::try_from(self.startup.slow.len()).unwrap_or(u32::MAX),
            hot: self.heat.hot(now),
        })
    }
}

/// What a standing says, and its colour.
pub fn standing(s: Standing) -> (&'static str, Tone) {
    match s {
        Standing::Good => ("Good", Tone::Ok),
        Standing::Look => ("Needs a look", Tone::Warn),
        Standing::Care => ("Needs care", Tone::Danger),
    }
}

/// The section a factor's details are in, as its heading says it.
pub fn section(part: Part) -> &'static str {
    match part {
        Part::Drives => "Drives",
        Part::Memory => "Memory",
        Part::Startup => "Startup",
        Part::Battery => "Battery",
        Part::Heat => "Temperatures & fans",
        Part::Integrity => "System integrity",
    }
}

/// What a factor says.
pub fn words(f: &Factor) -> String {
    let count = |template: &'static str, n: u32| {
        trn(
            template,
            u64::from(n),
            &[&super::health::grouped(u64::from(n))],
        )
    };
    let arabic = crate::i18n::is_arabic();
    match f {
        Factor::Replace(model) => trf(
            "Replace {} soon",
            &[&super::health_integrity::own_direction(model, arabic)],
        ),
        Factor::Watch(model) => trf(
            "Keep an eye on {}",
            &[&super::health_integrity::own_direction(model, arabic)],
        ),
        Factor::Full(letter) => trf(
            "Drive {} is nearly full",
            &[&super::health_memory::drive(*letter, arabic)],
        ),
        Factor::Failing => tr("A drive warned that it will fail").to_owned(),
        Factor::DriveErrors(n) => count("{} drive errors in the last 30 days", *n),
        Factor::DriveRetries(n) => count("{} drive retries in the last 30 days", *n),
        Factor::HardwareErrors(n) => count("{} hardware errors in the last 30 days", *n),
        Factor::CorrectedErrors(n) => count("{} corrected hardware errors in the last 30 days", *n),
        Factor::Devices(n) => count("{} devices do not work", *n),
        Factor::Updates(n) => count("{} updates wait to be installed", *n),
        Factor::Restart => tr("Windows waits for a restart").to_owned(),
        Factor::Battery(lost) => trf("The battery has lost {}% of what it held new", &[lost]),
        Factor::Memory(used) => trf("{}% of the memory is in use", &[used]),
        Factor::Startup(n) => count("{} programs slow the sign-in", *n),
        Factor::Hot => tr("Slowed for heat in the last minute").to_owned(),
    }
}

/// What a factor's row says under it: what it takes off, and where its
/// details are.
fn under(f: &Factor) -> String {
    let points = f.points();
    [
        trn("Takes {} points off", u64::from(points), &[&points]),
        tr(section(f.card())).to_owned(),
    ]
    .join(super::health::separator(crate::i18n::is_arabic()))
}

/// What the score says beside its ring.
pub fn sentence(score: &Score) -> String {
    let n = score.factors.len();
    match n {
        0 => tr("Nothing here needs you.").to_owned(),
        1..=3 => trn("{} things take points off, below.", n as u64, &[&n]),
        _ => trn(
            "{} things take points off; the three that take the most are below.",
            n as u64,
            &[&n],
        ),
    }
}

/// The score's card and what goes with it, at the end of `parent`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    parent: NodeId,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let read = Read::now();
    let score = read.as_ref().map(|r| r.score(super::health_heat::now()));

    let card = Card::new(&cx, b.tree(), space::SCALE[3])?;
    let row = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[5]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(card.content(), row);
    let ring = Gauge::new(
        &cx,
        b.tree(),
        tr("Health score"),
        score.as_ref().map_or(0.0, |s| f64::from(s.score) / 100.0),
    )?;
    b.tree().append(row, ring.node());
    let texts = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[1])),
        Props::flex(1.0),
    );
    b.tree().append(row, texts);
    let (title, says) = match &score {
        Some(s) => {
            let (words, tone) = standing(s.standing());
            ring.set_tone(tone)?;
            ring.set_text(&s.score.to_string(), tr("of 100"))?;
            (tr(words), sentence(s))
        }
        None => {
            ring.set_text("–", tr("of 100"))?;
            (
                tr("Working out the score…"),
                tr("It comes once everything below has been read.").to_owned(),
            )
        }
    };
    b.live(ring);
    let title = Label::new(&cx, b.tree(), title, Style::TITLE, TEXT_PRIMARY);
    b.tree().append(texts, title.node());
    b.still(title);
    let says = Label::new(&cx, b.tree(), says, Style::BODY, TEXT_SECONDARY);
    b.tree().append(texts, says.node());
    b.still(says);
    let node = card.node();
    b.tree().append(parent, node);
    b.live(card);
    index.add(
        "Health score",
        arabic("Health score"),
        (PAGE, arabic(PAGE)),
        Spot {
            page,
            row: node,
            scroll: Some(frame.scroll().clone()),
            control: None,
        },
    );

    // The three that took the most, each a way to its card.
    if let Some(s) = score.as_ref().filter(|s| !s.factors.is_empty()) {
        let mut rows = Vec::new();
        for f in s.worst() {
            let row = SettingRow::new(
                &cx,
                b.tree(),
                None,
                &words(f),
                Some(under(f).as_str()),
                Trailing::Chevron,
            )?;
            let part = f.card();
            row.on_invoke(move || super::health::go(part));
            rows.push(row);
        }
        let group = SettingGroup::new(&cx, b.tree(), tr("What takes points off"), rows)?;
        b.tree().append(parent, group.node());
        b.live(group);
    }

    // The weekly check and the report.
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(super::health_weekly::on());
    toggle.on_change(super::health_weekly::set);
    let control = toggle.node();
    let weekly = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Check every week"),
        Some(super::health_weekly::caption().as_str()),
        Trailing::Toggle(toggle),
    )?
    .wrap(b.tree());
    let caption = tr("One page with the score and what each card found, or its figures as JSON. It names neither you nor this computer.");
    let button = Button::new(&cx, b.tree(), tr("Export…"), Variant::Secondary)?.describe(caption);
    button.set_enabled(read.is_some())?;
    button.on_invoke(super::health_report::export);
    let export = button.node();
    b.live(button);
    let report = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Health report"),
        Some(caption),
        Trailing::Control(export),
    )?
    .wrap(b.tree());
    for (name, row, control) in [
        ("Check every week", &weekly, control),
        ("Health report", &report, export),
    ] {
        index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("Health score"), vec![weekly, report])?;
    b.tree().append(parent, group.node());
    b.live(group);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_factor_says_what_it_is_and_where_its_details_are() {
        crate::i18n::set_language("en");
        let said = |f: &Factor| (words(f), under(f));
        assert_eq!(
            said(&Factor::Watch("Big Disk 2TB".into())),
            (
                "Keep an eye on Big Disk 2TB".into(),
                "Takes 20 points off · Drives".into()
            )
        );
        assert_eq!(words(&Factor::Full('D')), "Drive D: is nearly full");
        assert_eq!(
            said(&Factor::Devices(1)),
            (
                "1 device does not work".into(),
                "Takes 5 points off · System integrity".into()
            )
        );
        assert_eq!(
            words(&Factor::DriveErrors(1200)),
            "1,200 drive errors in the last 30 days"
        );
        assert_eq!(
            said(&Factor::Startup(1)),
            (
                "1 program slows the sign-in".into(),
                "Takes 2 points off · Startup".into()
            )
        );
        assert_eq!(
            words(&Factor::Battery(23)),
            "The battery has lost 23% of what it held new"
        );
    }

    #[test]
    fn the_sentence_counts_what_takes_points_off() {
        crate::i18n::set_language("en");
        let score = |factors: Vec<Factor>| Score { score: 50, factors };
        assert_eq!(sentence(&score(vec![])), "Nothing here needs you.");
        assert_eq!(
            sentence(&score(vec![Factor::Restart])),
            "1 thing takes points off, below."
        );
        assert_eq!(
            sentence(&score(vec![Factor::Restart; 3])),
            "3 things take points off, below."
        );
        assert_eq!(
            sentence(&score(vec![Factor::Restart; 4])),
            "4 things take points off; the three that take the most are below."
        );
    }
}
