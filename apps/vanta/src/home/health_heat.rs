//! The Device health page's Temperatures & fans card (`07` P7): each
//! temperature VANTA can read, with its line over the session, the fan it
//! can read, and whether anything was slowed for heat.
//!
//! From the sensor bus ([`crate::sensors`]), once a second while the page
//! is seen and not otherwise (`01` §5): the processor's package (the
//! PawnIO driver), the NVIDIA card's temperature and fan (its driver's
//! library), and the hottest of Windows' thermal zones (the firmware's
//! own, no driver needed). The lines and the highest of each are kept for
//! VANTA's session, gathered while the page was open.
//!
//! Slowed for heat: the processor's own thermal monitor (Intel, through
//! PawnIO), the card driver's thermal slowdown (NVIDIA), or a thermal zone
//! holding back what it cools (its passive limit under 100 %).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};

use vanta_ui::layout::{Align, Kind as Layout, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::chart::Sparkline;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use crate::i18n::{tr, trf};
use crate::sensors::{self, Hardware, Needs, Sensors, Watch};

/// The most of a line kept: an hour of the page open, a reading a second.
pub const SESSION: usize = 3_600;

/// What a temperature is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Processor,
    Graphics,
    /// The hottest of Windows' thermal zones.
    Zone,
}

impl Part {
    const ALL: [Part; 3] = [Part::Processor, Part::Graphics, Part::Zone];

    /// Its name in the report's JSON.
    pub fn key(self) -> &'static str {
        match self {
            Part::Processor => "processor",
            Part::Graphics => "graphics_card",
            Part::Zone => "thermal_zone",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Part::Processor => tr("Processor"),
            Part::Graphics => tr("Graphics card"),
            Part::Zone => tr("Thermal zone"),
        }
    }
}

/// One reading, as the card takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heat {
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub zone: Option<f64>,
    /// The NVIDIA card's fan, % of its top speed.
    pub fan: Option<f64>,
    pub cpu_hot: Option<bool>,
    pub gpu_hot: Option<bool>,
    /// The lowest passive limit of the thermal zones, %.
    pub zone_limit: Option<f64>,
}

impl Heat {
    pub fn of(h: &Hardware) -> Heat {
        Heat {
            cpu: h.cpu_temp,
            gpu: h.gpu_temp,
            zone: h.zone_temp,
            fan: h.gpu_fan,
            cpu_hot: h.cpu_hot,
            gpu_hot: h.gpu_hot,
            zone_limit: h.zone_limit,
        }
    }

    fn temp(&self, part: Part) -> Option<f64> {
        match part {
            Part::Processor => self.cpu,
            Part::Graphics => self.gpu,
            Part::Zone => self.zone,
        }
    }

    /// What is slowed for heat now.
    pub fn slowed(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        if self.cpu_hot == Some(true) {
            parts.push(Part::Processor);
        }
        if self.gpu_hot == Some(true) {
            parts.push(Part::Graphics);
        }
        if self.zone_limit.is_some_and(vanta_health::thermal::slows) {
            parts.push(Part::Zone);
        }
        parts
    }

    /// Whether anything here can say it is slowed for heat.
    pub fn tells_slowing(&self) -> bool {
        self.cpu_hot.is_some() || self.gpu_hot.is_some() || self.zone_limit.is_some()
    }
}

/// A temperature's line over the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub values: VecDeque<f64>,
    pub highest: f64,
}

/// What the session kept, while the page was open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub lines: BTreeMap<Part, Line>,
    pub fan: Option<f64>,
    pub tells_slowing: bool,
    pub slowed_now: Vec<Part>,
    /// Readings that found something slowed for heat.
    pub slowed_seconds: u64,
    /// The last time something was slowed for heat (seconds since 1970).
    pub last_slowed: Option<i64>,
    pub readings: u64,
}

/// How long the score counts a slowdown for heat, seconds.
pub const HOT_FOR: i64 = 60;

/// Now, seconds since 1970.
pub(super) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Which rows the card has: they change only when a reading brings a new
/// one (the page is then built again).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rows {
    parts: Vec<Part>,
    fan: bool,
    read: bool,
}

impl Session {
    /// Takes a reading made at `at` (seconds since 1970).
    pub fn take(&mut self, h: Heat, at: i64) {
        self.readings += 1;
        for part in Part::ALL {
            let Some(v) = h.temp(part) else {
                continue;
            };
            let line = self.lines.entry(part).or_insert_with(|| Line {
                values: VecDeque::new(),
                highest: v,
            });
            if line.values.len() == SESSION {
                line.values.pop_front();
            }
            line.values.push_back(v);
            line.highest = line.highest.max(v);
        }
        if h.fan.is_some() {
            self.fan = h.fan;
        }
        self.tells_slowing |= h.tells_slowing();
        self.slowed_now = h.slowed();
        if !self.slowed_now.is_empty() {
            self.slowed_seconds += 1;
            self.last_slowed = Some(at);
        }
    }

    fn rows(&self) -> Rows {
        Rows {
            parts: self.lines.keys().copied().collect(),
            fan: self.fan.is_some(),
            read: self.readings > 0,
        }
    }

    /// Whether something was slowed for heat within [`HOT_FOR`] of `at`:
    /// a card slowed on and off does not make the score come and go.
    pub fn hot(&self, at: i64) -> bool {
        self.last_slowed.is_some_and(|t| at - t < HOT_FOR)
    }

    /// Each temperature: the latest and the highest.
    pub fn now(&self) -> Vec<(Part, f64, f64)> {
        self.lines
            .iter()
            .filter_map(|(part, l)| Some((*part, *l.values.back()?, l.highest)))
            .collect()
    }

    /// The latest of `part`'s line.
    fn latest(&self, part: Part) -> Option<f64> {
        self.lines.get(&part)?.values.back().copied()
    }
}

/// The most points a line is drawn with: about one a pixel.
pub const LINE: usize = 120;

/// The session's values in at most `n` points, each the mean of its share
/// (the highest is in the caption).
pub fn squeeze(values: &VecDeque<f64>, n: usize) -> Vec<f64> {
    let len = values.len();
    if len <= n {
        return values.iter().copied().collect();
    }
    (0..n)
        .map(|i| {
            let (from, to) = (i * len / n, (i + 1) * len / n);
            let share = values.range(from..to);
            share.clone().sum::<f64>() / share.count() as f64
        })
        .collect()
}

/// What the Fans row says when no fan is read.
pub fn fans_caption(s: &Session) -> &'static str {
    if s.lines.contains_key(&Part::Graphics) {
        // An NVIDIA card is read (the only card read), and gives no fan.
        tr("This graphics card's driver gives no fan speed; the computer's own fans answer to its firmware.")
    } else {
        tr("Only an NVIDIA graphics card's fan tells VANTA its speed; the computer's own fans answer to its firmware.")
    }
}

/// "62°C".
pub fn degrees(v: f64) -> String {
    trf("{}°C", &[&format!("{v:.0}")])
}

/// What a temperature's row says under its title.
pub fn temp_caption(part: Part, highest: f64) -> String {
    let highest = trf("Highest {} while this page was open.", &[&degrees(highest)]);
    match part {
        Part::Zone => format!("{} {highest}", tr("As the computer's firmware reads it.")),
        _ => highest,
    }
}

/// The slowed-for-heat row's value and caption.
pub fn slowed(s: &Session) -> (String, String) {
    if !s.slowed_now.is_empty() {
        let why: Vec<&str> = s
            .slowed_now
            .iter()
            .map(|p| match p {
                Part::Processor => tr("The processor slows itself to cool down."),
                Part::Graphics => tr("The graphics card's driver holds it back to cool it."),
                Part::Zone => tr("The computer's firmware holds the processor back to cool it."),
            })
            .collect();
        return (tr("Now").to_owned(), why.join(" "));
    }
    if let Some(at) = s.last_slowed {
        let time = chrono::DateTime::from_timestamp(at, 0)
            .map(|t| {
                use chrono::Timelike;
                let t = t.with_timezone(&chrono::Local);
                super::alerts::time_name(t.hour(), t.minute())
            })
            .unwrap_or_default();
        return (
            tr("Earlier").to_owned(),
            trf(
                "For {} s in all while this page was open, the last time at {}.",
                &[&s.slowed_seconds, &time],
            ),
        );
    }
    if s.tells_slowing {
        return (
            tr("No").to_owned(),
            tr("Nothing was slowed for heat while this page was open.").to_owned(),
        );
    }
    (
        tr("Unknown").to_owned(),
        tr("VANTA reads it from an Intel processor through the PawnIO driver, an NVIDIA card's driver or Windows' thermal zones; this computer gives none of them.").to_owned(),
    )
}

/// The rows a reading changes, as the last build made them.
struct Shown {
    temps: Vec<(Part, SettingRow, Value, Sparkline)>,
    fan: Option<(SettingRow, Value)>,
    flag: (SettingRow, Value),
}

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    watch: Option<Watch>,
    /// Readings come from a test, not the sensor bus.
    fake: bool,
    session: Session,
    /// The score counts a slowdown for heat.
    hot: bool,
    /// The page keeps them.
    shown: Weak<Shown>,
    /// The rows the last build made.
    built: Option<Rows>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Tests: readings come only from [`take`], never the sensor bus; the
/// card forgets its session.
pub fn use_fake(fake: bool) {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            fake,
            ..State::default()
        }
    });
}

/// What the card asks of the sensor bus.
pub fn needs() -> Needs {
    Needs {
        hardware: Sensors {
            cpu: true,
            gpu: vanta_core::nvml::Wanted {
                temp: true,
                fan: true,
                slowdown: true,
                ..Default::default()
            },
            battery: false,
            zones: true,
        },
        ..Needs::default()
    }
}

/// Reads while the page is seen, and not otherwise.
pub fn set_watching(on: bool) {
    let (fake, watching, ui) = STATE.with(|s| {
        let s = s.borrow();
        (s.fake, s.watch.is_some(), s.ui.clone())
    });
    if !on {
        STATE.with(|s| s.borrow_mut().watch = None);
        return;
    }
    if fake || watching {
        return;
    }
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let watch = sensors::watch_with(needs(), move |r| {
        let heat = Heat::of(&r.hardware.unwrap_or_default());
        // A reading a second: the rows tell assistive technology their
        // figures when it asks, with no event for each.
        poster.post_quiet(move || take(heat));
    });
    STATE.with(|s| s.borrow_mut().watch = Some(watch));
}

/// Whether the card reads now.
pub fn watching() -> bool {
    STATE.with(|s| s.borrow().watch.is_some())
}

/// What the session kept (tests).
pub fn session() -> Session {
    STATE.with(|s| s.borrow().session.clone())
}

/// A reading taken: the rows show it, or the page is built again when it
/// brings a row the card does not have yet.
pub fn take(heat: Heat) {
    let now = now();
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.session.take(heat, now);
        // The score changes with it.
        let hot = s.session.hot(now);
        let turned = std::mem::replace(&mut s.hot, hot) != hot;
        turned || s.built.as_ref() != Some(&s.session.rows())
    });
    if changed {
        super::health::rebuild_later();
        return;
    }
    if let Err(e) = show() {
        crate::log::error("health", &e);
    }
}

/// The rows show the session as it is now.
fn show() -> Result<()> {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(shown) = s.shown.upgrade() else {
            return Ok(());
        };
        let session = &s.session;
        for (part, row, value, line) in &shown.temps {
            let Some(l) = session.lines.get(part) else {
                continue;
            };
            let latest = session.latest(*part).map(degrees).unwrap_or_default();
            value.set_text(&latest)?;
            row.set_fact(&latest);
            row.set_text(part.title(), Some(&temp_caption(*part, l.highest)))?;
            line.set_values(&squeeze(&l.values, LINE))?;
            line.set_description(&latest);
        }
        if let (Some((row, value)), Some(fan)) = (&shown.fan, session.fan) {
            let text = trf("{}%", &[&format!("{fan:.0}")]);
            value.set_text(&text)?;
            row.set_fact(&text);
        }
        let (row, value) = &shown.flag;
        let (text, caption) = slowed(session);
        value.set_text(&text)?;
        row.set_fact(&text);
        row.set_text(tr("Slowed for heat"), Some(&caption))?;
        Ok(())
    })
}

/// A figure at a row's end, as wide as the widest it will show, read
/// with its row.
fn figure(b: &mut Builder, widest: &[&str]) -> Value {
    let cx = Rc::clone(b.cx());
    let wide = widest
        .iter()
        .copied()
        .max_by(|a, c| {
            cx.measure(a, Style::BODY)
                .total_cmp(&cx.measure(c, Style::BODY))
        })
        .unwrap_or_default();
    Value::new(&cx, b.tree(), wide, Style::BODY, TEXT_SECONDARY)
        .at_end()
        .unread()
}

/// A row with a figure at its end, and what else goes there before it.
fn figure_row(
    b: &mut Builder,
    title: &str,
    caption: &str,
    value: &Value,
    before: Option<NodeId>,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let ends = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props::default(),
    );
    if let Some(node) = before {
        b.tree().append(ends, node);
    }
    b.tree().append(ends, value.node());
    b.still(value.clone());
    Ok(SettingRow::new(
        &cx,
        b.tree(),
        None,
        title,
        Some(caption),
        Trailing::Control(ends),
    )?
    .wrap(b.tree())
    .fact(""))
}

/// The Temperatures & fans card under `parent`.
pub fn build(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let session = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ui = Rc::downgrade(&cx.ui);
        s.shown = Weak::new();
        s.built = Some(s.session.rows());
        s.session.clone()
    });
    if session.readings == 0 {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading the temperatures…"),
            Some(tr("Once a second while this page is open.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Temperatures & fans"), vec![row])?;
        b.tree().append(parent, group.node());
        b.live(group);
        return Ok(());
    }
    let mut rows = Vec::new();
    let mut temps = Vec::new();
    let hottest = degrees(100.0);
    if !session.lines.contains_key(&Part::Processor) {
        // Turned on in General's Optional components (`07` P8).
        let (why, leads) = if crate::sensors::driver_used() {
            (
                tr("The PawnIO driver gives no temperature for this processor."),
                Trailing::Nothing,
            )
        } else {
            (tr("Windows gives no program the processor's temperature; VANTA reads it through the PawnIO driver, once you turn it on in General."), Trailing::Chevron)
        };
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            Part::Processor.title(),
            Some(why),
            leads,
        )?;
        row.on_invoke(|| {
            super::conflicts::reach(super::general_parts::PAGE, super::general_parts::PROCESSOR);
        });
        rows.push(row);
    }
    for (part, line) in &session.lines {
        let value = figure(b, &[&hottest]);
        // On the whole scale, as the Overview's shares: a degree's wobble
        // looks calm.
        let spark = Sparkline::new(&cx, b.tree(), part.title())?.range(0.0, 100.0);
        let node = spark.node();
        b.still(spark.clone());
        let row = figure_row(
            b,
            part.title(),
            &temp_caption(*part, line.highest),
            &value,
            Some(node),
        )?;
        rows.push(row.clone());
        temps.push((*part, row, value, spark));
    }
    let fan = match session.fan {
        Some(_) => {
            let value = figure(b, &["100%"]);
            let row = figure_row(
                b,
                tr("Graphics card fan"),
                tr("Of its top speed, as its driver gives it."),
                &value,
                None,
            )?;
            rows.push(row.clone());
            Some((row, value))
        }
        None => {
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Fans"),
                Some(fans_caption(&session)),
                Trailing::Nothing,
            )?);
            None
        }
    };
    let value = figure(b, &[tr("No"), tr("Now"), tr("Earlier"), tr("Unknown")]);
    let flag = figure_row(b, tr("Slowed for heat"), "", &value, None)?;
    rows.push(flag.clone());
    let group = SettingGroup::new(&cx, b.tree(), tr("Temperatures & fans"), rows)?;
    b.tree().append(parent, group.node());
    b.live(group);
    let shown = Rc::new(Shown {
        temps,
        fan,
        flag: (flag, value),
    });
    STATE.with(|s| s.borrow_mut().shown = Rc::downgrade(&shown));
    b.keep(shown);
    show()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heat(cpu: Option<f64>, zone: Option<f64>) -> Heat {
        Heat {
            cpu,
            zone,
            zone_limit: zone.map(|_| 100.0),
            ..Heat::default()
        }
    }

    #[test]
    fn the_session_keeps_each_line_and_its_highest() {
        let mut s = Session::default();
        s.take(heat(Some(50.0), Some(45.0)), 10);
        s.take(heat(Some(78.0), Some(47.0)), 11);
        s.take(heat(Some(61.0), None), 12);
        assert_eq!(s.readings, 3);
        let cpu = &s.lines[&Part::Processor];
        assert_eq!(cpu.values, [50.0, 78.0, 61.0]);
        assert_eq!(cpu.highest, 78.0);
        assert_eq!(s.lines[&Part::Zone].values, [45.0, 47.0]);
        assert!(!s.lines.contains_key(&Part::Graphics));
        // A line keeps the last hour of readings.
        for i in 0..SESSION {
            s.take(heat(Some(40.0 + (i % 10) as f64), None), 20);
        }
        let cpu = &s.lines[&Part::Processor];
        assert_eq!(cpu.values.len(), SESSION);
        assert_eq!(cpu.highest, 78.0, "the highest of the whole session");
    }

    #[test]
    fn slowed_for_heat_now_earlier_never_or_unknown() {
        crate::i18n::set_language("en");
        let mut s = Session::default();
        s.take(Heat::default(), 0);
        assert_eq!(slowed(&s).0, "Unknown");
        s.take(heat(Some(60.0), Some(50.0)), 1);
        assert_eq!(
            slowed(&s),
            (
                "No".to_owned(),
                "Nothing was slowed for heat while this page was open.".to_owned()
            )
        );
        let hot = Heat {
            cpu_hot: Some(true),
            zone_limit: Some(80.0),
            ..Heat::default()
        };
        assert_eq!(hot.slowed(), [Part::Processor, Part::Zone]);
        s.take(hot, 2);
        let (now, why) = slowed(&s);
        assert_eq!(now, "Now");
        assert!(why.starts_with("The processor slows itself to cool down."));
        s.take(heat(Some(60.0), Some(50.0)), 3);
        let (earlier, when) = slowed(&s);
        assert_eq!(earlier, "Earlier");
        assert!(
            when.starts_with("For 1 s in all while this page was open"),
            "{when}"
        );
        // A limit of 100 % holds nothing back.
        assert!(heat(None, Some(50.0)).slowed().is_empty());
    }

    #[test]
    fn the_rows_change_only_with_a_new_part_or_the_fan() {
        let mut s = Session::default();
        let first = s.rows();
        s.take(heat(Some(60.0), None), 0);
        let one = s.rows();
        assert_ne!(first, one);
        s.take(heat(Some(61.0), None), 1);
        assert_eq!(s.rows(), one);
        s.take(
            Heat {
                fan: Some(40.0),
                ..heat(Some(61.0), None)
            },
            2,
        );
        assert_ne!(s.rows(), one);
    }

    #[test]
    fn captions() {
        crate::i18n::set_language("en");
        assert_eq!(degrees(61.6), "62°C");
        assert_eq!(
            temp_caption(Part::Processor, 78.0),
            "Highest 78°C while this page was open."
        );
        assert_eq!(
            temp_caption(Part::Zone, 78.0),
            "As the computer's firmware reads it. Highest 78°C while this page was open."
        );
    }

    #[test]
    fn a_long_session_is_drawn_in_the_lines_width() {
        let short: VecDeque<f64> = [1.0, 2.0, 3.0].into();
        assert_eq!(squeeze(&short, LINE), [1.0, 2.0, 3.0]);
        // An hour: 120 points, each the mean of its 30 seconds.
        let hour: VecDeque<f64> = (0..SESSION).map(|i| (i / 30) as f64).collect();
        let line = squeeze(&hour, LINE);
        assert_eq!(line.len(), LINE);
        assert_eq!(line[0], 0.0);
        assert_eq!(line[119], 119.0);
        let odd: VecDeque<f64> = (0..250).map(f64::from).collect();
        assert_eq!(squeeze(&odd, LINE).len(), LINE);
    }

    #[test]
    fn an_nvidia_card_without_a_fan_is_not_told_to_be_one() {
        crate::i18n::set_language("en");
        let mut s = Session::default();
        s.take(heat(Some(60.0), None), 0);
        assert!(fans_caption(&s).starts_with("Only an NVIDIA graphics card's fan"));
        s.take(
            Heat {
                gpu: Some(50.0),
                ..heat(Some(60.0), None)
            },
            1,
        );
        assert!(fans_caption(&s).starts_with("This graphics card's driver gives no fan speed"));
    }
}
