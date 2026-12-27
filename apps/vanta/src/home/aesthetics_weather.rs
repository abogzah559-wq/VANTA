//! The Aesthetics page's weather (`04` S3): its options in three groups
//! after the clock's, as deep as the clock's (0.1.0's words where it had
//! them: "VANTA's weather", "Degrees", "Search for your city"). A change is saved at once
//! and the bar follows ([`super::weather::set`]).
//!
//! Its place is found by name (Muelle's settings: a search field, Enter
//! searches, the places found listed under it, one chosen with a click),
//! or read once from Windows when the user chooses "Use my location": the
//! weather never asks for the location on its own. Under its card,
//! "Location data based on GeoNames", as the place search's terms ask.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use vanta_core::bar_look::Glass;
use vanta_core::weather::{range, Place, Style as Look, Unit, Weather};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::aesthetics_clock::{enable, plates, segmented, Fonts, WEIGHTS};
use super::aesthetics_look::{
    index_of, names, number, slider, swatch_at, swatch_colour, swatches, COLOURS,
};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

const STYLES: [(Look, &str); 4] = [
    (Look::Full, "Full"),
    (Look::Compact, "Compact"),
    (Look::Text, "Text"),
    (Look::Icon, "Icon"),
];

const UNITS: [(Unit, &str); 3] = [
    (Unit::Windows, "As Windows"),
    (Unit::Celsius, "°C"),
    (Unit::Fahrenheit, "°F"),
];

/// How many places a search lists (as many as it asks for).
const FOUND: usize = 8;

const CAPTION_ON: &str = "On the VANTA bar, beside Widgets.";
const CAPTION_NONE: &str = "None yet: search for a city by its name.";
const CAPTION_LOCATE: &str = "Read once from Windows, only when you choose it.";
const CAPTION_LOCATING: &str = "Finding your location…";
const CAPTION_NOT_LOCATED: &str =
    "Windows did not give the location: location may be off in Windows' privacy settings.";
const CAPTION_WITH_TEMPERATURE: &str = "While the temperature shows.";
const CAPTION_WITH_WORDS: &str = "With Full or Text.";
const CAPTION_PLATE: &str = "With a plate.";
const CAPTION_SOLID: &str = "With Solid.";

/// The editor's controls, shown again when the weather changes.
struct Controls {
    cx: Rc<Context>,
    on: Toggle,
    style: Segmented,
    unit: Segmented,
    locate: Button,
    located: SettingRow,
    city: SettingRow,
    search: TextField,
    found: SettingGroup,
    /// The Weather group's column: its heading, its card, the places
    /// found (third), the GeoNames line.
    found_in: NodeId,
    size: Slider,
    font: Select,
    fonts: Fonts,
    weight: Segmented,
    temperature_colour: ColorSwatchRow,
    words_size: Slider,
    words_colour: ColorSwatchRow,
    plate: Select,
    plate_colour: ColorSwatchRow,
    plate_padding: Slider,
    plate_radius: Slider,
}

thread_local! {
    /// The page's controls while it shows (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
    /// The places the last search found, as listed.
    static FOUND_PLACES: RefCell<Vec<Place>> = RefCell::default();
    /// The search answered last: an older one's answer is dropped.
    static SEARCH: Cell<u64> = const { Cell::new(0) };
    /// "Searching…" stands under the city: no answer came yet.
    static SEARCHING: Cell<bool> = const { Cell::new(false) };
}

/// Saves `change` to the weather; the bar and the controls follow.
fn save(change: impl FnOnce(&mut Weather)) {
    super::weather::set(change);
    shown_again();
    // The prayer times are for its city.
    super::aesthetics_widgets::shown_again();
    super::aesthetics_kits::chosen_again();
    super::general_about::follow();
}

/// The preview's weather follows `change` to the saved one, not saved yet.
fn preview_only(change: impl FnOnce(&mut Weather)) {
    let mut w = super::weather::settings();
    change(&mut w);
    super::weather::as_if(&w, super::aesthetics_look::preview_again);
}

/// The controls show the saved weather again.
pub fn shown_again() {
    let Some(controls) = shown() else {
        return;
    };
    if let Err(e) = controls.show(&super::weather::settings()) {
        crate::log::error("aesthetics", &e);
    }
}

fn shown() -> Option<Rc<Controls>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// The place as its row tells it: its name and where it is.
fn place_caption(w: &Weather) -> String {
    match &w.place {
        Some(p) if p.mine => tr("My location").to_owned(),
        Some(p) if p.region.is_empty() => p.name.clone(),
        Some(p) => {
            // The place keeps the language it was found in: its parts
            // joined in that one ("Riyadh, Riyadh Region" read in Arabic
            // had an Arabic comma before a Latin one).
            let arabic = p
                .region
                .chars()
                .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
            let separator = if arabic { "، " } else { ", " };
            format!("{}{separator}{}", p.name, p.region)
        }
        None => tr(CAPTION_NONE).to_owned(),
    }
}

impl Controls {
    /// Every control as `w` has it, and live where it counts.
    fn show(&self, w: &Weather) -> Result<()> {
        self.on.set_on(w.on)?;
        self.style.select(index_of(&STYLES, w.style))?;
        self.unit.select(index_of(&UNITS, w.unit))?;
        self.city.set_text(tr("City"), Some(&place_caption(w)))?;
        let temperature = w.style.has_temperature();
        let words = w.style.has_words();
        self.size.set_value(f64::from(w.size))?;
        self.font.set_chosen(self.fonts.index(&w.font))?;
        self.font.set_enabled(temperature)?;
        self.weight.select(index_of(&WEIGHTS, w.weight))?;
        enable(&self.weight, WEIGHTS.len(), temperature)?;
        self.temperature_colour
            .select(swatch_at(&COLOURS, w.temperature_colour, true))?;
        self.temperature_colour.set_enabled(temperature)?;
        self.words_size.set_value(f64::from(w.words_size))?;
        self.words_size.set_enabled(words)?;
        self.words_colour
            .select(swatch_at(&COLOURS, w.words_colour, true))?;
        self.words_colour.set_enabled(words)?;
        self.plate.set_chosen(Some(index_of(&plates(), w.plate)))?;
        let plated = w.plate != vanta_core::clock::Plate::None;
        self.plate_colour
            .select(swatch_at(&COLOURS, w.plate_colour, true))?;
        self.plate_colour
            .set_enabled(w.plate == vanta_core::clock::Plate::Glass(Glass::Solid))?;
        self.plate_padding.set_value(f64::from(w.plate_padding))?;
        self.plate_padding.set_enabled(plated)?;
        self.plate_radius.set_value(f64::from(w.plate_radius))?;
        self.plate_radius.set_enabled(plated)?;
        Ok(())
    }

    /// Lists `places` under the search (none: the list goes).
    fn list(&self, places: Vec<Place>) -> Result<()> {
        let n = places.len().min(FOUND);
        for (row, p) in self.found.rows().iter().zip(&places) {
            row.set_text(&p.name, Some(&p.region))?;
        }
        FOUND_PLACES.with(|f| *f.borrow_mut() = places);
        let (found, column) = (self.found.clone(), self.found_in);
        self.cx.change_tree(move |tree| {
            if let Err(e) = found.show_first(tree, n) {
                crate::log::error("aesthetics", &e);
            }
            let node = found.node();
            let shown = tree.parent(node).is_some();
            if n > 0 && !shown {
                tree.insert(column, 2, node);
            } else if n == 0 && shown {
                tree.detach(node);
            }
        });
        Ok(())
    }

    /// Tells `caption` under the city, in place of the place.
    fn tell(&self, caption: &str) -> Result<()> {
        self.city.set_text(tr("City"), Some(tr(caption)))
    }
}

/// Lists `places` as a search's answer would (the gate's pictures).
pub fn found(query: &str, places: Vec<Place>) -> Result<()> {
    match shown() {
        Some(controls) => {
            controls.search.set_text(query)?;
            controls.list(places)
        }
        None => Ok(()),
    }
}

/// Searches for `query` (Muelle's: 2 to 100 letters); the places found are
/// listed under the field.
fn search(query: String) {
    let query = query.trim().to_owned();
    let Some(controls) = shown() else {
        return;
    };
    if !(2..=100).contains(&query.chars().count()) {
        return;
    }
    let key = SEARCH.with(|s| {
        s.set(s.get() + 1);
        s.get()
    });
    SEARCHING.with(|s| s.set(true));
    if let Err(e) = controls.tell("Searching…") {
        crate::log::error("aesthetics", &e);
    }
    super::weather::search(&query, move |found| {
        if SEARCH.with(Cell::get) != key {
            return;
        }
        SEARCHING.with(|s| s.set(false));
        let Some(controls) = shown() else {
            return;
        };
        let result = match found {
            Ok(places) if places.is_empty() => controls
                .list(Vec::new())
                .and_then(|()| controls.tell("No city by that name.")),
            Ok(places) => controls
                .show(&super::weather::settings())
                .and_then(|()| controls.list(places)),
            Err(_) => controls
                .list(Vec::new())
                .and_then(|()| controls.tell("Couldn't search. Check the internet connection.")),
        };
        if let Err(e) = result {
            crate::log::error("aesthetics", &e);
        }
    });
}

/// The `i`th place found becomes the weather's.
fn choose(i: usize) {
    let Some(place) = FOUND_PLACES.with(|f| f.borrow().get(i).cloned()) else {
        return;
    };
    SEARCH.with(|s| s.set(s.get() + 1));
    save(|w| w.place = Some(place.rounded()));
    if let Some(controls) = shown() {
        let cleared = controls
            .list(Vec::new())
            .and_then(|()| controls.search.set_text(""));
        if let Err(e) = cleared {
            crate::log::error("aesthetics", &e);
        }
    }
}

/// Reads Windows' location once, as the user chose.
fn locate() {
    let Some(controls) = shown() else {
        return;
    };
    let told = controls
        .located
        .set_text(tr("My location"), Some(tr(CAPTION_LOCATING)))
        .and_then(|()| controls.locate.set_enabled(false));
    if let Err(e) = told {
        crate::log::error("aesthetics", &e);
    }
    super::weather::locate(|place| {
        let caption = match place {
            Some(p) => {
                save(|w| w.place = Some(p));
                CAPTION_LOCATE
            }
            None => CAPTION_NOT_LOCATED,
        };
        let Some(controls) = shown() else {
            return;
        };
        let told = controls
            .located
            .set_text(tr("My location"), Some(tr(caption)))
            .and_then(|()| controls.locate.set_enabled(true));
        if let Err(e) = told {
            crate::log::error("aesthetics", &e);
        }
    });
}

/// The weather's groups, after the clock's, each row in `index`.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let w = super::weather::settings();

    let on = Toggle::new(&cx, b.tree(), "")?.on(w.on);
    on.on_change(|on| save(|w| w.on = on));
    let style = segmented(b, "Style", &STYLES)?;
    style.on_change(|i| save(|w| w.style = STYLES[i.min(STYLES.len() - 1)].0));
    // A unit stays "°C" in an Arabic line, not "C°".
    let units: Vec<String> = UNITS
        .iter()
        .map(|(_, n)| match n.starts_with('°') {
            true => format!("\u{200E}{n}"),
            false => tr(n).to_owned(),
        })
        .collect();
    let units: Vec<&str> = units.iter().map(String::as_str).collect();
    let unit = Segmented::new(&cx, b.tree(), tr("Degrees"), &units, 0)?;
    unit.on_change(|i| save(|w| w.unit = UNITS[i.min(UNITS.len() - 1)].0));
    let locate_button = Button::new(&cx, b.tree(), tr("Use my location"), Variant::Secondary)?;
    locate_button.on_invoke(locate);
    let search_field = TextField::search(&cx, b.tree(), tr("City"), tr("Search for your city"))?;
    search_field.set_max(100);
    search_field.on_submit(search);
    // A new word drops what the last search found (Muelle's), and the one
    // still under way.
    search_field.on_change(|_| {
        SEARCH.with(|s| s.set(s.get() + 1));
        let searching = SEARCHING.with(|s| s.replace(false));
        if !searching && FOUND_PLACES.with(|f| f.borrow().is_empty()) {
            return;
        }
        if let Some(controls) = shown() {
            let shown_again = controls
                .list(Vec::new())
                .and_then(|()| controls.show(&super::weather::settings()));
            if let Err(e) = shown_again {
                crate::log::error("aesthetics", &e);
            }
        }
    });

    let size = slider(b, "Temperature size", &range::SIZE, 5.0)?;
    size.on_change(|v| preview_only(|w| w.size = number(v)));
    size.on_settle(|v| save(|w| w.size = number(v)));
    let fonts = Fonts::read(&cx.text);
    let font = Select::new(&cx, &layer, b.tree(), tr("Font"), &fonts.names(), None)?;
    font.on_change({
        let fonts = fonts.clone();
        move |i| save(|w| w.font = fonts.font(i))
    });
    let weight = segmented(b, "Weight", &WEIGHTS)?;
    weight.on_change(|i| save(|w| w.weight = WEIGHTS[i.min(WEIGHTS.len() - 1)].0));
    let ink = cx.colour(TEXT_PRIMARY);
    let temperature_colour = swatches(
        b,
        "Temperature colour",
        &COLOURS,
        Some((ink, "The text's own")),
    )?;
    temperature_colour
        .on_change(|i| save(|w| w.temperature_colour = swatch_colour(&COLOURS, i, true)));
    let words_size = slider(b, "Condition size", &range::WORDS_SIZE, 5.0)?;
    words_size.on_change(|v| preview_only(|w| w.words_size = number(v)));
    words_size.on_settle(|v| save(|w| w.words_size = number(v)));
    let words_colour = swatches(
        b,
        "Condition colour",
        &COLOURS,
        Some((ink, "The text's own")),
    )?;
    words_colour.on_change(|i| save(|w| w.words_colour = swatch_colour(&COLOURS, i, true)));

    let plate = Select::new(&cx, &layer, b.tree(), tr("Plate"), &names(&plates()), None)?;
    plate.on_change(|i| {
        let all = plates();
        save(|w| w.plate = all[i.min(all.len() - 1)].0);
    });
    let plate_colour = swatches(b, "Plate colour", &COLOURS, Some((ink, "Automatic")))?;
    plate_colour.on_change(|i| save(|w| w.plate_colour = swatch_colour(&COLOURS, i, true)));
    let plate_padding = slider(b, "Padding", &range::PLATE_PADDING, 1.0)?;
    plate_padding.on_change(|v| preview_only(|w| w.plate_padding = number(v)));
    plate_padding.on_settle(|v| save(|w| w.plate_padding = number(v)));
    let plate_radius = slider(b, "Plate corners", &range::PLATE_RADIUS, 1.0)?;
    plate_radius.on_change(|v| preview_only(|w| w.plate_radius = number(v)));
    plate_radius.on_settle(|v| save(|w| w.plate_radius = number(v)));

    // The places found: rows made once, filled by each search.
    let mut found_rows = Vec::new();
    for i in 0..FOUND {
        let row = SettingRow::new(&cx, b.tree(), None, "", Some(""), Trailing::Chevron)?;
        row.on_invoke(move || choose(i));
        found_rows.push(row);
    }
    let found = SettingGroup::new(&cx, b.tree(), tr("Places found"), found_rows)?;

    type Row<'a> = (&'a str, Option<&'a str>, Trailing);
    let located = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("My location"),
        Some(tr(CAPTION_LOCATE)),
        Trailing::Control(locate_button.node()),
    )?;
    let city = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("City"),
        Some(&place_caption(&w)),
        Trailing::Control(search_field.node()),
    )?;
    let groups: [(&str, Vec<Row>); 3] = [
        (
            "Weather",
            vec![
                (
                    "VANTA's weather",
                    Some(CAPTION_ON),
                    Trailing::Toggle(on.clone()),
                ),
                ("Style", None, Trailing::Control(style.node())),
                ("Degrees", None, Trailing::Control(unit.node())),
            ],
        ),
        (
            "Weather text",
            vec![
                ("Temperature size", None, Trailing::Control(size.node())),
                (
                    "Font",
                    Some(CAPTION_WITH_TEMPERATURE),
                    Trailing::Control(font.node()),
                ),
                (
                    "Weight",
                    Some(CAPTION_WITH_TEMPERATURE),
                    Trailing::Control(weight.node()),
                ),
                (
                    "Temperature colour",
                    Some(CAPTION_WITH_TEMPERATURE),
                    Trailing::Control(temperature_colour.node()),
                ),
                (
                    "Condition size",
                    Some(CAPTION_WITH_WORDS),
                    Trailing::Control(words_size.node()),
                ),
                (
                    "Condition colour",
                    Some(CAPTION_WITH_WORDS),
                    Trailing::Control(words_colour.node()),
                ),
            ],
        ),
        (
            "Weather plate",
            vec![
                ("Plate", None, Trailing::Control(plate.node())),
                (
                    "Plate colour",
                    Some(CAPTION_SOLID),
                    Trailing::Control(plate_colour.node()),
                ),
                (
                    "Padding",
                    Some(CAPTION_PLATE),
                    Trailing::Control(plate_padding.node()),
                ),
                (
                    "Plate corners",
                    Some(CAPTION_PLATE),
                    Trailing::Control(plate_radius.node()),
                ),
            ],
        ),
    ];
    let mut found_in = None;
    for (title, rows) in groups {
        let first = title == "Weather";
        let mut made = Vec::new();
        for (name, caption, trailing) in rows {
            let control = match &trailing {
                Trailing::Control(n) => *n,
                Trailing::Toggle(t) => t.node(),
                _ => continue,
            };
            let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?
                .wrap(b.tree());
            add(index, name, page, frame, row.node(), control);
            made.push(row);
        }
        if first {
            // The place last, the places found under it.
            add(
                index,
                "My location",
                page,
                frame,
                located.node(),
                locate_button.node(),
            );
            add(index, "City", page, frame, city.node(), search_field.node());
            made.push(located.clone());
            made.push(city.clone());
        }
        let column = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(frame.groups(), column);
        let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(column, heading.node());
        b.still(heading);
        if title == "Weather" {
            super::aesthetics_off::note(b, column, super::aesthetics_off::Of::Weather)?;
        }
        let group = SettingGroup::new(&cx, b.tree(), tr(title), made)?;
        b.tree().append(column, group.node());
        b.live(group);
        if first {
            found_in = Some(column);
            let geonames = Label::new(
                &cx,
                b.tree(),
                tr(vanta_core::weather::PLACES_ATTRIBUTION),
                Style::CAPTION,
                TEXT_SECONDARY,
            );
            b.tree().append(column, geonames.node());
            b.still(geonames);
        }
    }
    found.show_first(b.tree(), 0)?;
    b.live(found.clone());

    let controls = Rc::new(Controls {
        cx: Rc::clone(&cx),
        on,
        style: style.clone(),
        unit: unit.clone(),
        locate: locate_button.clone(),
        located,
        city,
        search: search_field.clone(),
        found,
        found_in: found_in.unwrap_or(frame.groups()),
        size: size.clone(),
        font: font.clone(),
        fonts,
        weight: weight.clone(),
        temperature_colour: temperature_colour.clone(),
        words_size: words_size.clone(),
        words_colour: words_colour.clone(),
        plate: plate.clone(),
        plate_colour: plate_colour.clone(),
        plate_padding: plate_padding.clone(),
        plate_radius: plate_radius.clone(),
    });
    b.live(style);
    b.live(unit);
    b.live(locate_button);
    b.live(search_field);
    b.live(size);
    b.live(font);
    b.live(weight);
    b.live(temperature_colour);
    b.live(words_size);
    b.live(words_colour);
    b.live(plate);
    b.live(plate_colour);
    b.live(plate_padding);
    b.live(plate_radius);
    controls.show(&w)?;
    FOUND_PLACES.with(|f| f.borrow_mut().clear());
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}

/// Puts the row `name` in the index, under Aesthetics.
fn add(
    index: &mut Index<Spot>,
    name: &str,
    page: usize,
    frame: &Frame,
    row: NodeId,
    control: NodeId,
) {
    index.add(
        name,
        arabic(name),
        ("Aesthetics", arabic("Aesthetics")),
        Spot {
            page,
            row,
            scroll: Some(frame.scroll().clone()),
            control: Some(control),
        },
    );
}
