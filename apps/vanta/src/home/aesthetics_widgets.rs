//! The Aesthetics page's Widgets section (`04` S7): 0.1.0's settings for
//! the widgets panel ([`crate::widgets`], `widgets.json`, kept): the
//! panel's switch, a switch for each piece offered here, and what the
//! pieces need to be told (a calendar, the prayer times' method, the
//! world clocks' cities, the focus timer's lengths, screen time's days).
//!
//! The focus timer is the island's (`04` S4): its lengths are the
//! island's. A piece that cannot be tried on this PC is not offered: the
//! tray's hidden icons need Windows 11; the radios' and the drives' pieces
//! wait for the PC whose hardware tries them (`_dev/decisions.md`). A
//! group whose piece is off is greyed out.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use vanta_core::conflicts::Feature;

use vanta_ui::layout::{Align, Kind as Layout, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::aesthetics_look::{number, slider};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::file_dialog::{self, Owner};
use crate::i18n::{arabic, tr, trf};
use crate::widgets::{self, prayer, world, Kind, Saved};

/// Whether a piece is offered here (`04` S7: what cannot be tried stays
/// hidden).
pub fn offered(kind: Kind) -> bool {
    match kind {
        // Windows 10 keeps the tray's icons elsewhere, with no switch for
        // each.
        Kind::Tray => crate::tweaks::is_windows_11(),
        // Tried on hardware that has them first (`04` S7): the drives and
        // the screens' brightness wait for a PC with a removable drive and
        // a screen that answers DDC/CI. The radios were switched off and
        // on here (`tests/radios.rs`).
        Kind::Usb | Kind::Brightness => false,
        // A PC with neither Wi-Fi nor Bluetooth has nothing to switch.
        Kind::Toggles => crate::widgets::radios::last().any(),
        _ => true,
    }
}

/// What the panel's switch says about its key.
fn opens() -> String {
    let key = vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .and_then(|s| s.shortcuts.get(vanta_core::shortcut::Action::Widgets))
        .map(|c| c.to_string());
    match key {
        Some(key) => trf(
            "A panel of small tools at the screen's edge. {} opens it (change the key in Shortcuts).",
            &[&key],
        ),
        None => tr("A panel of small tools at the screen's edge. Give it a key in Shortcuts to open it.")
            .to_owned(),
    }
}

/// The prayer times' place, as their group says it.
fn prayer_place() -> String {
    let place = vanta_core::paths::data_dir()
        .and_then(|d| vanta_core::settings::load_settings(&d).weather.place);
    said_place(place.as_ref())
}

fn said_place(place: Option<&vanta_core::weather::Place>) -> String {
    match place {
        Some(p) => trf(
            "For {}, the weather's city.",
            &[&super::weather::place_name(p)],
        ),
        None => tr("Choose the weather's city (Weather, above): the times are for it.").to_owned(),
    }
}

/// What the screen time's row says of the count.
fn counted() -> &'static str {
    if widgets::watch::empty() {
        tr("Nothing counted yet.")
    } else {
        tr("A week of days, kept on this PC only")
    }
}

/// The calendar's link as it was written, kept.
fn keep_calendar(text: String) {
    if widgets::current().calendar != text.trim() {
        save(|s| s.calendar = text.trim().to_owned());
    }
}

/// The section's controls while it shows.
struct Controls {
    row: SettingRow,
    panel: Toggle,
    pieces: Vec<(Kind, Toggle)>,
    calendar: TextField,
    /// The link the field was last given.
    calendar_was: RefCell<String>,
    choose: Button,
    place: SettingRow,
    method: Select,
    asr: Segmented,
    cx: Rc<Context>,
    cities: SettingGroup,
    removes: Vec<Button>,
    add: Select,
    focus: Slider,
    rest: Slider,
    counted: SettingRow,
    forget: Button,
}

thread_local! {
    /// The section's controls while it shows (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

/// Saves `change` to the panel's choices; what listens follows, and the
/// app holds the panel's key while it is on.
fn save(change: impl FnOnce(&mut Saved)) {
    let mut saved = widgets::current();
    change(&mut saved);
    if widgets::save(&saved) {
        super::widgets_panel::hold();
    }
    shown_again();
    super::conflicts::changed();
}

/// Saves the island's focus timer lengths; the island follows.
fn save_focus(change: impl FnOnce(&mut vanta_core::island::FocusTimes)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s.island.focus);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("aesthetics", &e);
    }
    if let Some(app) = super::App::running() {
        app.follow_overlay();
    }
    super::island::timer_changed();
}

/// The controls show what is saved again.
pub fn shown_again() {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    if let Err(e) = c.show() {
        crate::log::error("aesthetics", &e);
    }
}

impl Controls {
    fn show(&self) -> Result<()> {
        let saved = widgets::current();
        let on = |k: Kind| saved.on && saved.pieces.contains(&k);
        self.row.set_text(tr("Widgets panel"), Some(&opens()))?;
        self.panel.set_on(saved.on)?;
        for (kind, toggle) in &self.pieces {
            toggle.set_on(saved.pieces.contains(kind))?;
            toggle.set_enabled(saved.on)?;
        }
        // A link being written stays: only another one saved takes its
        // place.
        let was = self.calendar_was.replace(saved.calendar.clone());
        if was != saved.calendar && self.calendar.text() != saved.calendar {
            self.calendar.set_text(&saved.calendar)?;
        }
        self.calendar.set_enabled(on(Kind::Calendar))?;
        self.choose.set_enabled(on(Kind::Calendar))?;
        self.place
            .set_text(tr("Calculation"), Some(&prayer_place()))?;
        self.method
            .set_chosen(prayer::Method::ALL.iter().position(|m| *m == saved.prayer))?;
        self.method.set_enabled(on(Kind::Prayer))?;
        self.asr.select(usize::from(saved.hanafi))?;
        for i in 0..2 {
            self.asr.set_enabled(i, on(Kind::Prayer))?;
        }
        // The row to add one, then a row for each city chosen.
        for (i, row) in self.cities.rows().iter().skip(1).enumerate() {
            if let Some(city) = saved.cities.get(i) {
                row.set_text(tr(city), None)?;
            }
        }
        let (group, n) = (self.cities.clone(), saved.cities.len());
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_first(tree, 1 + n) {
                crate::log::error("aesthetics", &e);
            }
        });
        for b in &self.removes {
            b.set_enabled(on(Kind::World))?;
        }
        self.add
            .set_enabled(on(Kind::World) && saved.cities.len() < widgets::CITIES_MAX)?;
        self.add.set_chosen(None)?;
        let times = vanta_core::paths::data_dir()
            .map(|d| vanta_core::settings::load_settings(&d).island.focus)
            .unwrap_or_default();
        self.focus.set_value(f64::from(times.focus))?;
        self.rest.set_value(f64::from(times.rest))?;
        self.counted
            .set_text(tr("What was counted"), Some(counted()))?;
        // What was counted can be forgotten when the piece is off too.
        self.forget
            .set_enabled(on(Kind::ScreenTime) || !widgets::watch::empty())?;
        Ok(())
    }
}

/// Lays the rows `made` out as the group `title`, indexed. The first
/// group sits under the section's title (`column`); each other one is a
/// card of the page with its own title, as the clock's and the weather's.
fn group(
    b: &mut Builder,
    frame: &Frame,
    column: vanta_ui::layout::NodeId,
    page: usize,
    index: &mut Index<Spot>,
    title: &str,
    made: Vec<(SettingRow, Option<(&'static str, vanta_ui::layout::NodeId)>)>,
) -> Result<SettingGroup> {
    let cx = Rc::clone(b.cx());
    let mut rows = Vec::new();
    for (row, spot) in made {
        if let Some((name, control)) = spot {
            index.add(
                name,
                arabic(name),
                ("Aesthetics", arabic("Aesthetics")),
                Spot {
                    page,
                    row: row.node(),
                    scroll: Some(frame.scroll().clone()),
                    control: Some(control),
                },
            );
        }
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(title), rows)?;
    let column = if title == "Widgets" {
        column
    } else {
        let own = b.tree().add(
            Layout::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(frame.groups(), own);
        let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(own, heading.node());
        b.still(heading);
        own
    };
    b.tree().append(column, group.node());
    b.live(group.clone());
    Ok(group)
}

/// Builds the section into the page's groups.
#[allow(clippy::too_many_lines)]
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Layout::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Widgets"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    let saved = widgets::current();
    let layer = b.layer().clone();

    // The panel.
    let panel = Toggle::new(&cx, b.tree(), "")?.on(saved.on);
    panel.on_change(|on| save(|s| s.on = on));
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Widgets panel"),
        Some(&opens()),
        Trailing::Toggle(panel.clone()),
    )?;
    let said = row.clone();
    let row = super::conflicts::row(b, row, Feature::WidgetsPanel, "Aesthetics", "Widgets panel")?;
    group(
        b,
        frame,
        column,
        page,
        index,
        "Widgets",
        vec![(row, Some(("Widgets panel", panel.node())))],
    )?;

    // Its pieces.
    let mut pieces = Vec::new();
    let mut made = Vec::new();
    for kind in Kind::ALL.into_iter().filter(|k| offered(*k)) {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(saved.pieces.contains(&kind));
        toggle.on_change(move |on| save(|s| s.put(kind, on)));
        let about = if kind.listens() {
            format!("{} \u{00b7} {}", tr(kind.about()), tr("Listens while on"))
        } else {
            tr(kind.about()).to_owned()
        };
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(kind.name()),
            Some(&about),
            Trailing::Toggle(toggle.clone()),
        )?;
        made.push((row, Some((kind.name(), toggle.node()))));
        pieces.push((kind, toggle));
    }
    group(b, frame, column, page, index, "Pieces", made)?;

    // The calendar.
    let calendar = TextField::new(
        &cx,
        b.tree(),
        tr("Calendar file or link"),
        tr("https://… or a file"),
    )?;
    calendar.set_text(&saved.calendar)?;
    calendar.on_submit(keep_calendar);
    calendar.on_leave(keep_calendar);
    let choose = Button::new(&cx, b.tree(), tr("Choose a file…"), Variant::Secondary)?;
    choose.on_invoke(pick_calendar);
    let line = b.tree().add(
        Layout::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(line, choose.node());
    b.tree().append(line, calendar.node());
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Calendar file or link"),
        Some(tr(
            "An .ics file, or your calendar's private link (https or webcal).",
        )),
        Trailing::Control(line),
    )?;
    group(
        b,
        frame,
        column,
        page,
        index,
        "Calendar",
        vec![(row, Some(("Calendar file or link", calendar.node())))],
    )?;
    // What the link is used for, in full under the row (a row's caption
    // is one line).
    let used = Label::new(
        &cx,
        b.tree(),
        tr("The link is asked for the calendar when the panel opens; nothing else is sent."),
        Style::CAPTION,
        vanta_ui::tokens::TEXT_SECONDARY,
    );
    let calendar_card = b.tree().children(frame.groups()).last().copied();
    if let Some(card) = calendar_card {
        b.tree().append(card, used.node());
    }
    b.still(used);
    b.live(calendar.clone());
    b.live(choose.clone());

    // The prayer times.
    let methods: Vec<String> = prayer::Method::ALL
        .iter()
        .map(|m| tr(m.name()).to_owned())
        .collect();
    let method = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Calculation"),
        &methods,
        prayer::Method::ALL.iter().position(|m| *m == saved.prayer),
    )?;
    method.on_change(|i| {
        let m = prayer::Method::ALL[i.min(prayer::Method::ALL.len() - 1)];
        save(|s| s.prayer = m);
    });
    let asr = Segmented::new(
        &cx,
        b.tree(),
        tr("Asr"),
        &[tr("Majority"), tr("Hanafi")],
        usize::from(saved.hanafi),
    )?;
    asr.on_change(|i| save(|s| s.hanafi = i == 1));
    let place = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Calculation"),
        Some(&prayer_place()),
        Trailing::Control(method.node()),
    )?;
    let made = vec![
        (place.clone(), Some(("Calculation", method.node()))),
        (
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Asr"),
                None,
                Trailing::Control(asr.node()),
            )?,
            Some(("Asr", asr.node())),
        ),
    ];
    group(b, frame, column, page, index, "Prayer times", made)?;
    b.live(method.clone());
    b.live(asr.clone());

    // The world clocks: a row to add one, then a row for each city (up to
    // six; those past the cities chosen are left out).
    let cities: Vec<String> = world::CITIES
        .iter()
        .map(|c| tr(c.name).to_owned())
        .collect();
    let add = Select::new(&cx, &layer, b.tree(), tr("Add a city"), &cities, None)?;
    add.set_placeholder(tr("Choose…"))?;
    add.on_change(|i| {
        if let Some(city) = world::CITIES.get(i) {
            save(|s| {
                if !s.cities.iter().any(|c| c == city.name) && s.cities.len() < widgets::CITIES_MAX
                {
                    s.cities.push(city.name.to_owned());
                }
            });
        }
    });
    let mut made = vec![(
        SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Add a city"),
            None,
            Trailing::Control(add.node()),
        )?,
        Some(("Add a city", add.node())),
    )];
    let mut removes = Vec::new();
    for i in 0..widgets::CITIES_MAX {
        let remove = Button::new(&cx, b.tree(), tr("Remove"), Variant::Secondary)?;
        remove.on_invoke(move || {
            save(|s| {
                if i < s.cities.len() {
                    s.cities.remove(i);
                }
            });
        });
        let name = saved.cities.get(i).map_or("", |c| tr(c));
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            name,
            None,
            Trailing::Control(remove.node()),
        )?;
        made.push((row, None));
        b.live(remove.clone());
        removes.push(remove);
    }
    let city_group = group(b, frame, column, page, index, "World clocks", made)?;
    b.live(add.clone());

    // The focus timer: the island's.
    let times = vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d).island.focus)
        .unwrap_or_default();
    let minutes = |v: f64| format!("{} {}", v.round(), tr("min"));
    let focus = slider(b, "Focus", &(5..=120), 5.0)?.format(minutes);
    focus.set_value(f64::from(times.focus))?;
    focus.on_settle(|v| save_focus(|t| t.focus = number(v)));
    let rest = slider(b, "Break", &(5..=30), 5.0)?.format(minutes);
    rest.set_value(f64::from(times.rest))?;
    rest.on_settle(|v| save_focus(|t| t.rest = number(v)));
    let made = vec![
        (
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Focus"),
                None,
                Trailing::Control(focus.node()),
            )?,
            Some(("Focus", focus.node())),
        ),
        (
            SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Break"),
                None,
                Trailing::Control(rest.node()),
            )?,
            Some(("Break", rest.node())),
        ),
    ];
    group(b, frame, column, page, index, "Focus timer", made)?;
    b.live(focus.clone());
    b.live(rest.clone());

    // Screen time.
    let forget = Button::new(&cx, b.tree(), tr("Hold to forget"), Variant::Secondary)?.hold();
    forget.on_invoke(|| {
        widgets::watch::clear();
        shown_again();
    });
    let counted = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("What was counted"),
        Some(counted()),
        Trailing::Control(forget.node()),
    )?;
    group(
        b,
        frame,
        column,
        page,
        index,
        "Screen time",
        vec![(counted.clone(), Some(("What was counted", forget.node())))],
    )?;
    b.live(forget.clone());

    let controls = Rc::new(Controls {
        cx: Rc::clone(&cx),
        row: said,
        panel,
        pieces,
        calendar,
        calendar_was: RefCell::new(saved.calendar.clone()),
        choose,
        place,
        method,
        asr,
        cities: city_group,
        removes,
        add,
        focus,
        rest,
        counted,
        forget,
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    controls
        .cities
        .show_first(b.tree(), 1 + saved.cities.len())?;
    controls.show()?;
    b.keep(controls);
    Ok(())
}

/// Asks for a calendar file.
fn pick_calendar() {
    let Some(poster) = super::App::running()
        .and_then(|a| a.ui())
        .and_then(|ui| ui.poster().ok())
    else {
        return;
    };
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("calendar-file".into())
        .spawn(move || {
            let picked = file_dialog::over(owner, |d| {
                d.add_filter(file_dialog::kind(tr("Calendar")), &["ics"])
                    .pick_file()
            });
            if let Some(path) = picked {
                let path = path.display().to_string();
                poster.post(move || save(|s| s.calendar = path));
            }
        });
    if let Err(e) = started {
        crate::log::error("aesthetics", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::weather::Place;

    /// The prayer times' place: the PC's own has no name, and is said as
    /// the weather says it.
    #[test]
    fn the_prayer_times_say_where_they_are_for() {
        crate::i18n::set_language("en");
        let mut place = Place {
            name: String::new(),
            region: String::new(),
            latitude: 21.42,
            longitude: 39.83,
            mine: true,
        };
        assert!(said_place(Some(&place)).contains("My location"));
        place.name = "Makkah".into();
        place.mine = false;
        assert!(said_place(Some(&place)).contains("Makkah"));
        assert!(said_place(None).starts_with("Choose the weather's city"));
    }
}
