//! The Alerts page (`07` P6): the master switch, how often the same alert
//! comes again and a test; each reading this machine has, with its switch
//! and its warning and critical levels on one slider; the quiet rules (a
//! game, VANTA recording, a program filling the screen, set hours, and
//! whether critical alerts still show); the alerts given so far.
//!
//! What raises them is [`super::alert_watch`]'s. A change is saved at once
//! (the levels once the slider rests) and the watcher follows it; what a
//! switch turns off greys out what depends on it, in place.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use chrono::{Datelike, Timelike};
use vanta_core::alerts::{self, Given, Kind, Level};
use vanta_core::settings::Settings;
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind as Layout, Leaf, NodeId, Props, Size, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::range::RangeSlider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Range, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::alert_watch;
use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trf};

const PAGE: &str = "Alerts";

/// The choices for the time between repeats, seconds (0.1.0's).
const EVERY: [(u64, &str); 5] = [
    (60, "1 minute"),
    (300, "5 minutes"),
    (900, "15 minutes"),
    (1800, "30 minutes"),
    (3600, "1 hour"),
];

/// How long the levels' slider rests before they are saved.
const SETTLE: Duration = Duration::from_millis(400);

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    rebuild: Option<Rc<dyn Fn()>>,
    /// Each kind's slider, in [`Kind::ALL`]'s order: its changes counted, of
    /// which only the last one is saved, and the levels that wait for it.
    moved: [(u64, Option<(u8, u8)>); 5],
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The settings window gives what builds it again.
pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

/// The levels that are not saved yet.
fn unsaved() -> Vec<(Kind, (u8, u8))> {
    STATE.with(|s| {
        let s = s.borrow();
        let each = Kind::ALL.into_iter().zip(&s.moved);
        each.filter_map(|(kind, m)| Some((kind, m.1?))).collect()
    })
}

/// Saves them: the page they were moved on goes.
fn save_unsaved() {
    for (kind, (warn, crit)) in unsaved() {
        STATE.with(|s| {
            let each = Kind::ALL.into_iter().position(|k| k == kind);
            if let Some(at) = each {
                s.borrow_mut().moved[at].1 = None;
            }
        });
        save(|s| alerts::set_levels(s, kind, warn, crit));
    }
}

/// The page built again once what runs now is done, and the levels' sliders
/// rest: one on its way is not taken from under the hand.
fn rebuild_later() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    poster.post(|| {
        if !unsaved().is_empty() {
            let ui = STATE.with(|s| s.borrow().ui.upgrade());
            if let Some(Err(e)) = ui.map(|ui| ui.after(SETTLE, rebuild_later)) {
                crate::log::error("alerts", &e);
            }
            return;
        }
        let hook = STATE.with(|s| s.borrow().rebuild.clone());
        if let Some(f) = hook {
            f();
        }
    });
}

/// An alert was given: the history shows it.
pub fn history_changed() {
    rebuild_later();
}

fn data_dir() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir()
}

fn stored() -> Settings {
    data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

/// Saves `change` to the settings; the watcher follows.
fn save(change: impl FnOnce(&mut Settings)) {
    let Some(dir) = data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("alerts", &e);
    }
    if let Some(app) = super::App::running() {
        app.follow_alerts();
        // Its warning colours start at the same levels.
        app.follow_overlay();
    }
}

/// What each control's being on depends on, as the switches stand now.
#[derive(Clone, Copy, Default)]
struct Flags {
    master: bool,
    /// Each kind's switch, in `Kind::ALL`'s order.
    kinds: [bool; 5],
    /// A quiet rule is on (critical alerts may still show).
    any_quiet: bool,
    hours: bool,
}

impl Flags {
    fn of(s: &Settings) -> Self {
        Self {
            master: s.notifications,
            kinds: Kind::ALL.map(|k| k.on(s)),
            any_quiet: s.quiet_in_games
                || s.quiet_while_recording
                || s.quiet_fullscreen
                || s.quiet_hours,
            hours: s.quiet_hours,
        }
    }
}

type Apply = Box<dyn Fn(&Flags) -> Result<()>>;

/// The page's controls that grey out, and how.
#[derive(Default)]
struct Greys {
    flags: Cell<Flags>,
    each: RefCell<Vec<Apply>>,
}

impl Greys {
    fn add(&self, f: impl Fn(&Flags) -> Result<()> + 'static) {
        self.each.borrow_mut().push(Box::new(f));
    }

    fn apply(&self) {
        let flags = self.flags.get();
        for f in self.each.borrow().iter() {
            if let Err(e) = f(&flags) {
                crate::log::error("alerts", &e);
            }
        }
    }

    fn change(&self, f: impl FnOnce(&mut Flags)) {
        let mut flags = self.flags.get();
        f(&mut flags);
        self.flags.set(flags);
        self.apply();
    }
}

/// What a switch tells the greys: weakly, as the greys hold the switch.
fn told(greys: &Rc<Greys>, f: impl Fn(&mut Flags, bool) + 'static) -> impl Fn(bool) + 'static {
    let greys = Rc::downgrade(greys);
    move |on| {
        if let Some(g) = greys.upgrade() {
            g.change(|flags| f(flags, on));
        }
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

/// A heading over a group.
fn heading(b: &mut Builder, column: NodeId, text: &str) {
    let cx = Rc::clone(b.cx());
    let title = Label::new(&cx, b.tree(), tr(text), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
}

/// A section: a column holding its heading (if any) and its group.
fn section(b: &mut Builder, parent: NodeId, title: Option<&str>) -> NodeId {
    let column = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(parent, column);
    if let Some(t) = title {
        heading(b, column, t);
    }
    column
}

/// A switch for a setting, saved at once.
fn switch(
    b: &mut Builder,
    on: bool,
    set: impl Fn(&mut Settings, bool) + 'static,
    then: impl Fn(bool) + 'static,
) -> Result<Toggle> {
    let cx = Rc::clone(b.cx());
    let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
    toggle.on_change(move |on| {
        save(|s| set(s, on));
        then(on);
    });
    Ok(toggle)
}

/// Adds `row` to the palette's index under `name`.
fn find(
    index: &mut Index<Spot>,
    frame: &Frame,
    page: usize,
    name: &str,
    row: &SettingRow,
    control: NodeId,
) {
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

/// An hour of the day as Windows' clock writes it: "22:00", "10:00 PM".
fn hour_name(minute: u16) -> String {
    time_name(u32::from(minute / 60), 0)
}

/// A time of day as Windows' clock writes it: "14:32", "2:32 PM".
pub(super) fn time_name(hour: u32, minute: u32) -> String {
    if super::clock::windows_h24() {
        format!("{hour:02}:{minute:02}")
    } else {
        let h = match hour % 12 {
            0 => 12,
            h => h,
        };
        let half = if hour < 12 { tr("AM") } else { tr("PM") };
        format!("{h}:{minute:02} {half}")
    }
}

/// When an alert was given: "Today, 14:32", "Yesterday, 9:10 AM",
/// "12 December, 14:32".
pub(super) fn when(at: i64) -> String {
    let Some(t) = chrono::DateTime::from_timestamp(at, 0).map(|t| t.with_timezone(&chrono::Local))
    else {
        return String::new();
    };
    let time = time_name(t.hour(), t.minute());
    let (day, today) = (t.date_naive(), chrono::Local::now().date_naive());
    if day == today {
        trf("Today, {}", &[&time])
    } else if today.pred_opt() == Some(day) {
        trf("Yesterday, {}", &[&time])
    } else {
        let months = super::clock::words().months;
        let month = months[(day.month0() as usize).min(11)];
        trf("{} {}, {}", &[&day.day(), &month, &time])
    }
}

/// A kind's levels, as its row says them.
fn levels_text(kind: Kind, warn: f64, crit: f64) -> String {
    trf(
        "Warns at {}, critical at {}.",
        &[
            &alert_watch::amount(kind, warn),
            &alert_watch::amount(kind, crit),
        ],
    )
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(&cx.ui));
    let mut s = stored();
    let moved = unsaved();
    if !moved.is_empty() {
        cx.ui.after(Duration::ZERO, save_unsaved)?;
    }
    for (kind, (warn, crit)) in moved {
        alerts::set_levels(&mut s, kind, warn, crit);
    }
    let greys = Rc::new(Greys::default());
    greys.flags.set(Flags::of(&s));
    let column = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[6])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);

    // The master switch, the repeats, the test.
    let top = section(b, column, None);
    let master = switch(
        b,
        s.notifications,
        |s, on| s.notifications = on,
        told(&greys, |f, on| f.master = on),
    )?;
    let master_node = master.node();
    let master_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("VANTA's alerts"),
        Some(tr(
            "A toast when a reading goes past its level. Off, VANTA reads nothing for alerts, and says nothing of updates or the weekly check either.",
        )),
        Trailing::Toggle(master),
    )?
    .wrap(b.tree());
    find(
        index,
        frame,
        page,
        "VANTA's alerts",
        &master_row,
        master_node,
    );

    let layer = b.layer().clone();
    let names: Vec<String> = EVERY.iter().map(|(_, n)| tr(n).to_owned()).collect();
    let chosen = EVERY
        .iter()
        .position(|(secs, _)| *secs == s.alert_cooldown_secs)
        .or(Some(0));
    let every = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Repeat at most every"),
        &names,
        chosen,
    )?;
    every.on_change(|i| save(|s| s.alert_cooldown_secs = EVERY[i.min(EVERY.len() - 1)].0));
    let every_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Repeat at most every"),
        Some(tr(
            "The same alert, at the same level, comes again only after this.",
        )),
        Trailing::Control(every.node()),
    )?;
    find(
        index,
        frame,
        page,
        "Repeat at most every",
        &every_row,
        every.node(),
    );

    let test = Button::new(&cx, b.tree(), tr("Show now"), Variant::Secondary)?
        .describe(tr("Shows how an alert looks, now."));
    {
        let ui = Rc::downgrade(&cx.ui);
        test.on_invoke(move || {
            if let Some(ui) = ui.upgrade() {
                if let Err(e) = alert_watch::test(&ui) {
                    crate::log::error("alerts", &e);
                }
            }
        });
    }
    let test_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Test alert"),
        Some(tr("Shows how an alert looks, now.")),
        Trailing::Control(test.node()),
    )?;
    find(index, frame, page, "Test alert", &test_row, test.node());
    {
        let (every_row, every, test_row, test) = (
            every_row.clone(),
            every.clone(),
            test_row.clone(),
            test.clone(),
        );
        greys.add(move |f| {
            every_row.set_enabled(f.master)?;
            every.set_enabled(f.master)?;
            test_row.set_enabled(f.master)?;
            test.set_enabled(f.master)
        });
    }
    let group = SettingGroup::new(
        &cx,
        b.tree(),
        tr("Alerts"),
        vec![master_row, every_row, test_row],
    )?;
    b.tree().append(top, group.node());
    b.live(group);
    b.live(every);
    b.live(test);

    // What this machine reads.
    let watched = section(b, column, Some("What VANTA watches"));
    let mut rows = Vec::new();
    match alert_watch::present() {
        None => {
            let ui = Rc::downgrade(&cx.ui);
            if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
                alert_watch::probe(move || {
                    poster.post(|| {
                        alert_watch::probed();
                        rebuild_later();
                    });
                });
            }
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Finding what this computer can read…"),
                None,
                Trailing::Nothing,
            )?);
        }
        Some(present) => {
            for kind in Kind::ALL.into_iter().filter(|k| present.contains(k)) {
                rows.push(kind_row(b, frame, page, index, &greys, &s, kind)?);
            }
        }
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("What VANTA watches"), rows)?;
    b.tree().append(watched, group.node());
    b.live(group);

    quiet(b, column, frame, page, index, &greys, &s)?;
    history(b, column)?;
    greys.apply();
    b.keep(greys);
    Ok(())
}

/// `kind`'s row: its switch, and its two levels on one slider.
fn kind_row(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    greys: &Rc<Greys>,
    s: &Settings,
    kind: Kind,
) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let at = Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0);
    let levels = kind.levels(s);
    let (low, high) = kind.span();
    let warn = f64::from(levels.warn.unwrap_or(low));
    let crit = f64::from(levels.crit.unwrap_or(high));
    let slider = RangeSlider::new(
        &cx,
        b.tree(),
        [tr("Warning level"), tr("Critical level")],
        Range {
            min: f64::from(low),
            max: f64::from(high),
            value: warn,
            step: 1.0,
        },
        [warn, crit],
    )?
    .format(move |v| alert_watch::amount(kind, v));
    let toggle = switch(
        b,
        kind.on(s),
        move |s, on| alerts::set_on(s, kind, on),
        told(greys, move |f, on| f.kinds[at] = on),
    )?;
    // Named and described as its row, which it is not the end of.
    toggle.set_name(tr(alert_watch::name(kind)));
    toggle.set_description(&levels_text(kind, warn, crit));
    let controls = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[4]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(controls, slider.node());
    b.tree().append(controls, toggle.node());
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(alert_watch::name(kind)),
        Some(levels_text(kind, warn, crit).as_str()),
        Trailing::Control(controls),
    )?;
    {
        let (row, slider, toggle) = (row.clone(), slider.clone(), toggle.clone());
        greys.add(move |f| {
            row.set_enabled(f.master)?;
            toggle.set_enabled(f.master)?;
            slider.set_enabled(f.master && f.kinds[at])
        });
    }
    {
        let (row, toggle) = (row.clone(), toggle.clone());
        let name = tr(alert_watch::name(kind)).to_owned();
        slider.on_change(move |(warn, crit)| {
            let said = levels_text(kind, warn, crit);
            toggle.set_description(&said);
            if let Err(e) = row.set_text(&name, Some(said.as_str())) {
                crate::log::error("alerts", &e);
            }
            let (count, ui) = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let count = s.moved[at].0 + 1;
                s.moved[at] = (count, Some((warn as u8, crit as u8)));
                (count, s.ui.upgrade())
            });
            if let Some(ui) = ui {
                let _ = ui.after(SETTLE, move || {
                    let levels = STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        let m = &mut s.moved[at];
                        m.1.take_if(|_| m.0 == count)
                    });
                    if let Some((warn, crit)) = levels {
                        save(|s| alerts::set_levels(s, kind, warn, crit));
                    }
                });
            }
        });
    }
    find(
        index,
        frame,
        page,
        alert_watch::name(kind),
        &row,
        toggle.node(),
    );
    b.live(slider);
    b.live(toggle);
    Ok(row)
}

/// The quiet rules.
fn quiet(
    b: &mut Builder,
    column: NodeId,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
    greys: &Rc<Greys>,
    s: &Settings,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let holder = section(b, column, Some("When alerts stay quiet"));
    let quiet_now = |s: &Settings| Flags::of(s).any_quiet;
    let mut rows = Vec::new();
    type Set = fn(&mut Settings, bool);
    let rules: [(&str, &str, bool, Set); 3] = [
        (
            "While a game plays",
            "Alerts go to Recent alerts instead of covering the game.",
            s.quiet_in_games,
            |s, on| s.quiet_in_games = on,
        ),
        (
            "While VANTA records",
            "Nothing of VANTA's lands in the recording.",
            s.quiet_while_recording,
            |s, on| s.quiet_while_recording = on,
        ),
        (
            "While a program fills the screen",
            "A video, a presentation, or a game in a window.",
            s.quiet_fullscreen,
            |s, on| s.quiet_fullscreen = on,
        ),
    ];
    for (title, caption, on, set) in rules {
        let toggle = switch(
            b,
            on,
            set,
            told(greys, move |f, _| f.any_quiet = quiet_now(&stored())),
        )?;
        let node = toggle.node();
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(title),
            Some(tr(caption)),
            Trailing::Toggle(toggle),
        )?;
        find(index, frame, page, title, &row, node);
        let r = row.clone();
        greys.add(move |f| r.set_enabled(f.master));
        rows.push(row);
    }

    // Set hours.
    let hours = switch(
        b,
        s.quiet_hours,
        |s, on| s.quiet_hours = on,
        told(greys, move |f, on| {
            f.hours = on;
            f.any_quiet = quiet_now(&stored());
        }),
    )?;
    let node = hours.node();
    let hours_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Quiet hours"),
        Some(tr(
            "Every day, from the hour it starts to the hour it ends; all day when they are the same.",
        )),
        Trailing::Toggle(hours),
    )?;
    find(index, frame, page, "Quiet hours", &hours_row, node);
    let r = hours_row.clone();
    greys.add(move |f| r.set_enabled(f.master));
    rows.push(hours_row);
    let layer = b.layer().clone();
    let names: Vec<String> = (0..24u16).map(|h| hour_name(h * 60)).collect();
    type Hour = fn(&mut Settings, u16);
    let ends: [(&str, u16, Hour); 2] = [
        ("Starts", s.quiet_from, |s, m| s.quiet_from = m),
        ("Ends", s.quiet_to, |s, m| s.quiet_to = m),
    ];
    for (title, minute, set) in ends {
        let select = Select::new(
            &cx,
            &layer,
            b.tree(),
            tr(title),
            &names,
            Some(usize::from(minute / 60).min(23)),
        )?;
        select.on_change(move |i| save(|s| set(s, i as u16 * 60)));
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(title),
            None,
            Trailing::Control(select.node()),
        )?;
        {
            let (row, select) = (row.clone(), select.clone());
            greys.add(move |f| {
                row.set_enabled(f.master && f.hours)?;
                select.set_enabled(f.master && f.hours)
            });
        }
        rows.push(row);
        b.live(select);
    }

    let critical = switch(
        b,
        s.quiet_but_critical,
        |s, on| s.quiet_but_critical = on,
        |_| {},
    )?;
    let node = critical.node();
    let critical_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Critical alerts still show"),
        Some(tr("A part too hot is worth the interruption.")),
        Trailing::Toggle(critical),
    )?;
    find(
        index,
        frame,
        page,
        "Critical alerts still show",
        &critical_row,
        node,
    );
    let r = critical_row.clone();
    greys.add(move |f| r.set_enabled(f.master && f.any_quiet));
    rows.push(critical_row);

    let group = SettingGroup::new(&cx, b.tree(), tr("When alerts stay quiet"), rows)?;
    b.tree().append(holder, group.node());
    b.live(group);
    Ok(())
}

/// The alerts given, the newest first, and Clear.
fn history(b: &mut Builder, column: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let holder = section(b, column, None);
    // The heading with Clear at its end.
    let line = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(holder, line);
    let title = Label::new(
        &cx,
        b.tree(),
        tr("Recent alerts"),
        Style::TITLE,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(line, title.node());
    b.still(title);
    let gap = b
        .tree()
        .add(Layout::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
    b.tree().append(line, gap);
    let given = data_dir().map(|d| alerts::history(&d)).unwrap_or_default();
    if !given.is_empty() {
        let clear = Button::new(&cx, b.tree(), tr("Clear list"), Variant::Secondary)?
            .describe(tr("Forgets the alerts given so far."));
        clear.on_invoke(|| {
            if let Some(dir) = data_dir() {
                if let Err(e) = alerts::forget(&dir) {
                    crate::log::error("alerts", &e);
                }
            }
            rebuild_later();
        });
        b.tree().append(line, clear.node());
        b.live(clear);
    }
    let rows = if given.is_empty() {
        vec![SettingRow::new(
            &cx,
            b.tree(),
            Some(Icon::Bell),
            tr("No alerts yet"),
            Some(tr("The alerts VANTA gives show here, the newest first.")),
            Trailing::Nothing,
        )?]
    } else {
        given
            .iter()
            .map(|g| given_row(b, g))
            .collect::<Result<Vec<_>>>()?
    };
    let group = SettingGroup::new(&cx, b.tree(), tr("Recent alerts"), rows)?;
    b.tree().append(holder, group.node());
    b.live(group);
    Ok(())
}

/// One alert given: what and how much; its level, when, and why it was
/// kept quiet if it was.
fn given_row(b: &mut Builder, g: &Given) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let kind = Kind::from_key(&g.kind).unwrap_or(Kind::CpuTemp);
    let title = trf(
        "{}: {}",
        &[
            &tr(alert_watch::name(kind)),
            &alert_watch::amount(kind, g.value),
        ],
    );
    let level = match g.level {
        Level::Warning => tr("Warning"),
        Level::Critical => tr("Critical"),
    };
    let mut caption = format!("{level} · {}", when(g.at));
    if let Some(w) = g.quiet {
        caption = format!("{caption} · {}", tr(alert_watch::why(w)));
    }
    SettingRow::new(
        &cx,
        b.tree(),
        Some(if g.level == Level::Critical {
            Icon::CircleExclamationPoint
        } else {
            Icon::TriangleExclamationPoint
        }),
        &title,
        Some(caption.as_str()),
        Trailing::Nothing,
    )
}
