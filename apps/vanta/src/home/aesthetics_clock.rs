//! The Aesthetics page's clock (`04` S2): its options in five groups
//! under the page's one preview, which shows the clock on the bar
//! ([`super::bar_preview`]). A change is saved at once and every clock
//! follows in the same callback ([`super::clock::set`]); while a slider
//! moves or the date's own format is written, the preview alone.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use vanta_core::conflicts::Feature;

use vanta_core::bar_look::Glass;
use vanta_core::clock::{
    self as model, range, AmPm, BarSide, Calendar, Clock, Corner, DateForm, Digits, Face, Font,
    Hours, Order, Place, Plate, Weight,
};
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::aesthetics_look::{
    index_of, names, number, slider, swatch_at, swatch_colour, swatches, COLOURS, GLASSES,
};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

/// The faces, as the select lists them.
const FACES: [(Face, &str); 7] = [
    (Face::Large, "Large"),
    (Face::Flip, "Flip"),
    (Face::Line, "One line"),
    (Face::Thin, "Thin digital"),
    (Face::Stacked, "Stacked"),
    (Face::Minimal, "Minimal"),
    (Face::Analog, "Analog mini"),
];

const PLACES: [(Place, &str); 2] = [
    (Place::Bar, "In the bar"),
    (Place::Corner, "Docked to a screen corner"),
];

const CORNERS: [(Corner, &str); 2] = [(Corner::Left, "Left"), (Corner::Right, "Right")];

const HOURS: [(Hours, &str); 3] = [
    (Hours::Windows, "As Windows"),
    (Hours::H12, "12 hours"),
    (Hours::H24, "24 hours"),
];

const AMPMS: [(AmPm, &str); 3] = [
    (AmPm::Hidden, "Hidden"),
    (AmPm::Small, "Small"),
    (AmPm::Same, "Same size"),
];

const DIGITS: [(Digits, &str); 2] = [
    (Digits::Latin, "Latin"),
    (Digits::ArabicIndic, "Arabic-Indic"),
];

const CALENDARS: [(Calendar, &str); 3] = [
    (Calendar::Gregorian, "Gregorian"),
    (Calendar::Hijri, "Hijri"),
    (Calendar::Both, "Both"),
];

const DATES: [(DateForm, &str); 5] = [
    (DateForm::Long, "Long"),
    (DateForm::Short, "Short"),
    (DateForm::Numbers, "Numbers"),
    (DateForm::Hidden, "Hidden"),
    (DateForm::Custom, "Custom"),
];

const ORDERS: [(Order, &str); 3] = [
    (Order::Below, "Below"),
    (Order::Above, "Above"),
    (Order::Beside, "Beside"),
];

pub(super) const WEIGHTS: [(Weight, &str); 5] = [
    (Weight::Auto, "Automatic"),
    (Weight::Light, "Thin"),
    (Weight::Regular, "Regular"),
    (Weight::Bold, "Bold"),
    (Weight::Heavy, "Heavy"),
];

const BARS: [(BarSide, &str); 3] = [
    (BarSide::Outer, "By the screen's edge"),
    (BarSide::Inner, "Away from it"),
    (BarSide::Hidden, "Hidden"),
];

const CAPTION_ON: &str = "On the VANTA bar, in place of Windows' clock.";
const CAPTION_PLACE: &str = "Docked: at the bar's end, against the screen's edge.";
const CAPTION_CORNER: &str = "While docked.";
const CAPTION_FREE: &str =
    "While the VANTA bar is off, over Windows' taskbar where its clock is. Turn Windows' clock off in its date and time settings. Not while Windows' taskbar hides itself.";
const CAPTION_AMPM: &str = "With 12 hours.";
const CAPTION_CUSTOM: &str = "Day d to dddd, month M to MMMM, year yy or yyyy; words in 'quotes'.";
const CAPTION_WITH_DATE: &str = "While a date shows.";
const CAPTION_BLOCK: &str = "With Large, Thin digital or Stacked.";
const CAPTION_SPACING: &str =
    "With One line, or with Large, Thin digital or Stacked while the date is not beside the time.";
const CAPTION_BAR: &str = "With Large or Stacked.";
const CAPTION_PLATE: &str = "With a plate.";
const CAPTION_SOLID: &str = "With Solid.";

/// The plates, as the select lists them: none, then the glasses.
pub(super) fn plates() -> Vec<(Plate, &'static str)> {
    std::iter::once((Plate::None, "None"))
        .chain(GLASSES.iter().map(|&(g, n)| (Plate::Glass(g), n)))
        .collect()
}

/// The fonts, as the select lists them: VANTA's own, Thmanyah when it is
/// installed, then every installed family.
#[derive(Clone)]
pub(super) struct Fonts {
    thmanyah: Option<String>,
    installed: Vec<String>,
}

impl Fonts {
    pub(super) fn read(text: &vanta_ui::text::Text) -> Self {
        Self {
            thmanyah: text.fonts().thmanyah(),
            installed: text.fonts().installed(),
        }
    }

    pub(super) fn names(&self) -> Vec<String> {
        let mut all = vec![tr("VANTA's font").to_owned()];
        if self.thmanyah.is_some() {
            all.push(tr("Thmanyah").to_owned());
        }
        all.extend(self.installed.iter().cloned());
        all
    }

    pub(super) fn font(&self, i: usize) -> Font {
        let first = 1 + usize::from(self.thmanyah.is_some());
        match i {
            0 => Font::Bundled,
            1 if self.thmanyah.is_some() => Font::Thmanyah,
            _ => self
                .installed
                .get(i - first)
                .map_or_else(Font::default, |n| Font::Installed(n.clone())),
        }
    }

    pub(super) fn index(&self, font: &Font) -> Option<usize> {
        let first = 1 + usize::from(self.thmanyah.is_some());
        match font {
            Font::Bundled => Some(0),
            Font::Thmanyah => self.thmanyah.as_ref().map(|_| 1),
            Font::Installed(name) => self
                .installed
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .map(|i| i + first),
        }
    }
}

/// The clock's controls, set again from it after each change.
struct Controls {
    on: Toggle,
    face: Select,
    place: Segmented,
    corner: Segmented,
    free: Option<Toggle>,
    hours: Segmented,
    seconds: Toggle,
    ampm: Segmented,
    size: Slider,
    digits: Segmented,
    font: Select,
    fonts: Fonts,
    weight: Segmented,
    time_colour: ColorSwatchRow,
    calendar: Segmented,
    date: Select,
    pattern: TextField,
    date_size: Slider,
    order: Segmented,
    spacing: Slider,
    date_colour: ColorSwatchRow,
    bar: Segmented,
    accent: ColorSwatchRow,
    bar_width: Slider,
    bar_length: Slider,
    bar_radius: Slider,
    plate: Select,
    plate_colour: ColorSwatchRow,
    plate_padding: Slider,
    plate_radius: Slider,
}

thread_local! {
    /// The page's controls while it shows (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

/// Saves `change` to the clock; every clock and the controls follow.
fn save(change: impl FnOnce(&mut Clock)) {
    super::clock::set(change);
    shown_again();
    super::aesthetics_off::follow();
    super::aesthetics_kits::chosen_again();
    super::conflicts::changed();
}

/// The preview's clock follows `change` to the saved one, not saved yet.
fn preview_only(change: impl FnOnce(&mut Clock)) {
    let mut c = super::clock::settings();
    change(&mut c);
    super::clock::as_if(&c, super::aesthetics_look::preview_again);
}

/// The date's own format as it was written, kept.
fn keep_pattern(text: String) {
    if text != super::clock::settings().pattern {
        save(|c| c.pattern = text);
    }
}

/// The controls show the saved clock again.
pub fn shown_again() {
    let Some(controls) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    if let Err(e) = controls.show(&super::clock::settings()) {
        crate::log::error("aesthetics", &e);
    }
}

/// Every option of a segmented control live or not.
pub(super) fn enable(control: &Segmented, count: usize, on: bool) -> Result<()> {
    for i in 0..count {
        control.set_enabled(i, on)?;
    }
    Ok(())
}

/// What of a clock counts for its face (`clock_face`).
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    /// The time in words: its hours and its colour (a dial has neither).
    words: bool,
    /// The room between the time and the date.
    spacing: bool,
    /// The accent: a bar beside the text, the dot of one line, a dial's
    /// hand and middle.
    accent: bool,
}

impl Counts {
    fn of(c: &Clock) -> Self {
        let dated = c.face.has_date() && c.date != DateForm::Hidden;
        Self {
            words: c.face != Face::Analog,
            spacing: dated
                && match c.face {
                    Face::Large | Face::Thin | Face::Stacked => c.order != Order::Beside,
                    Face::Line => true,
                    _ => false,
                },
            accent: match c.face {
                Face::Line => dated,
                Face::Analog => true,
                f => f.has_bar() && c.bar != BarSide::Hidden,
            },
        }
    }
}

impl Controls {
    /// Every control as `c` has it, and live where it counts.
    fn show(&self, c: &Clock) -> Result<()> {
        let counts = Counts::of(c);
        self.on.set_on(c.on)?;
        self.face.set_chosen(Some(index_of(&FACES, c.face)))?;
        self.place.select(index_of(&PLACES, c.place))?;
        self.corner.select(index_of(&CORNERS, c.corner))?;
        enable(&self.corner, CORNERS.len(), c.place == Place::Corner)?;
        if let Some(free) = &self.free {
            free.set_on(c.free)?;
        }
        self.hours.select(index_of(&HOURS, c.hours))?;
        enable(&self.hours, HOURS.len(), counts.words)?;
        self.seconds.set_on(c.seconds)?;
        self.ampm.select(index_of(&AMPMS, c.ampm))?;
        let h24 = c.hour24(super::clock::windows_h24());
        enable(&self.ampm, AMPMS.len(), !h24 && counts.words)?;
        self.size.set_value(f64::from(c.size))?;
        self.digits.select(index_of(&DIGITS, c.digits))?;
        self.font.set_chosen(self.fonts.index(&c.font))?;
        self.weight.select(index_of(&WEIGHTS, c.weight))?;
        self.time_colour
            .select(swatch_at(&COLOURS, c.time_colour, true))?;
        self.time_colour.set_enabled(counts.words)?;
        let dated = c.face.has_date();
        self.calendar.select(index_of(&CALENDARS, c.calendar))?;
        enable(&self.calendar, CALENDARS.len(), dated)?;
        self.date.set_chosen(Some(index_of(&DATES, c.date)))?;
        self.date.set_enabled(dated)?;
        if self.pattern.text() != c.pattern {
            self.pattern.set_text(&c.pattern)?;
        }
        self.pattern
            .set_enabled(dated && c.date == DateForm::Custom)?;
        let shown = dated && c.date != DateForm::Hidden;
        self.date_size.set_value(f64::from(c.date_size))?;
        self.date_size.set_enabled(shown)?;
        self.order.select(index_of(&ORDERS, c.order))?;
        let block = matches!(c.face, Face::Large | Face::Thin | Face::Stacked);
        enable(&self.order, ORDERS.len(), shown && block)?;
        self.spacing.set_value(f64::from(c.spacing))?;
        self.spacing.set_enabled(counts.spacing)?;
        self.date_colour
            .select(swatch_at(&COLOURS, c.date_colour, true))?;
        self.date_colour.set_enabled(shown)?;
        let barred = c.face.has_bar();
        self.bar.select(index_of(&BARS, c.bar))?;
        enable(&self.bar, BARS.len(), barred)?;
        let bar = barred && c.bar != BarSide::Hidden;
        self.accent.select(swatch_at(&COLOURS, c.accent, true))?;
        self.accent.set_enabled(counts.accent)?;
        for (slider, value) in [
            (&self.bar_width, c.bar_width),
            (&self.bar_length, c.bar_length),
            (&self.bar_radius, c.bar_radius),
        ] {
            slider.set_value(f64::from(value))?;
            slider.set_enabled(bar)?;
        }
        self.plate.set_chosen(Some(index_of(&plates(), c.plate)))?;
        let plated = c.plate != Plate::None;
        self.plate_colour
            .select(swatch_at(&COLOURS, c.plate_colour, true))?;
        self.plate_colour
            .set_enabled(c.plate == Plate::Glass(Glass::Solid))?;
        self.plate_padding.set_value(f64::from(c.plate_padding))?;
        self.plate_padding.set_enabled(plated)?;
        self.plate_radius.set_value(f64::from(c.plate_radius))?;
        self.plate_radius.set_enabled(plated)?;
        Ok(())
    }
}

/// A segmented control of `all`'s names.
pub(super) fn segmented<T>(b: &mut Builder, name: &str, all: &[(T, &str)]) -> Result<Segmented> {
    let cx = Rc::clone(b.cx());
    let names: Vec<&str> = all.iter().map(|(_, n)| tr(n)).collect();
    Segmented::new(&cx, b.tree(), tr(name), &names, 0)
}

/// The clock's groups, after the bar's, each row in `index`.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let c = super::clock::settings();

    let on = Toggle::new(&cx, b.tree(), "")?.on(c.on);
    on.on_change(|on| save(|c| c.on = on));
    let face = Select::new(&cx, &layer, b.tree(), tr("Face"), &names(&FACES), None)?;
    face.on_change(|i| save(|c| c.face = FACES[i.min(FACES.len() - 1)].0));
    let place = segmented(b, "Placement", &PLACES)?;
    place.on_change(|i| save(|c| c.place = PLACES[i.min(PLACES.len() - 1)].0));
    let corner = segmented(b, "Corner", &CORNERS)?;
    corner.on_change(|i| save(|c| c.corner = CORNERS[i.min(CORNERS.len() - 1)].0));
    // Only where Windows has its own switch for its clock.
    let free = if super::clock_free::supported() {
        let t = Toggle::new(&cx, b.tree(), "")?.on(c.free);
        t.on_change(|on| {
            save(|c| c.free = on);
            if on && super::clock_free::windows_clock_shown() {
                super::clock_free::open_windows_settings();
            }
        });
        Some(t)
    } else {
        None
    };

    let hours = segmented(b, "Hours", &HOURS)?;
    hours.on_change(|i| save(|c| c.hours = HOURS[i.min(HOURS.len() - 1)].0));
    let seconds = Toggle::new(&cx, b.tree(), "")?.on(c.seconds);
    seconds.on_change(|on| save(|c| c.seconds = on));
    let ampm = segmented(b, "AM and PM", &AMPMS)?;
    ampm.on_change(|i| save(|c| c.ampm = AMPMS[i.min(AMPMS.len() - 1)].0));
    let size = slider(b, "Time size", &range::SIZE, 5.0)?;
    size.on_change(|v| preview_only(|c| c.size = number(v)));
    size.on_settle(|v| save(|c| c.size = number(v)));
    let digits = segmented(b, "Digits", &DIGITS)?;
    digits.on_change(|i| save(|c| c.digits = DIGITS[i.min(DIGITS.len() - 1)].0));
    let fonts = Fonts::read(&cx.text);
    let font = Select::new(&cx, &layer, b.tree(), tr("Font"), &fonts.names(), None)?;
    font.on_change({
        let fonts = fonts.clone();
        move |i| save(|c| c.font = fonts.font(i))
    });
    let weight = segmented(b, "Weight", &WEIGHTS)?;
    weight.on_change(|i| save(|c| c.weight = WEIGHTS[i.min(WEIGHTS.len() - 1)].0));
    let ink = cx.colour(TEXT_PRIMARY);
    let time_colour = swatches(b, "Time colour", &COLOURS, Some((ink, "The text's own")))?;
    time_colour.on_change(|i| save(|c| c.time_colour = swatch_colour(&COLOURS, i, true)));

    let calendar = segmented(b, "Calendar", &CALENDARS)?;
    calendar.on_change(|i| save(|c| c.calendar = CALENDARS[i.min(CALENDARS.len() - 1)].0));
    let date = Select::new(&cx, &layer, b.tree(), tr("Date"), &names(&DATES), None)?;
    date.on_change(|i| save(|c| c.date = DATES[i.min(DATES.len() - 1)].0));
    let pattern = TextField::new(&cx, b.tree(), tr("Custom format"), model::DEFAULT_PATTERN)?;
    pattern.set_text(&c.pattern)?;
    pattern.on_change(|text| preview_only(|c| c.pattern = text));
    pattern.on_submit(keep_pattern);
    pattern.on_leave(keep_pattern);
    let date_size = slider(b, "Date size", &range::DATE_SIZE, 5.0)?;
    date_size.on_change(|v| preview_only(|c| c.date_size = number(v)));
    date_size.on_settle(|v| save(|c| c.date_size = number(v)));
    let order = segmented(b, "Date's place", &ORDERS)?;
    order.on_change(|i| save(|c| c.order = ORDERS[i.min(ORDERS.len() - 1)].0));
    let spacing = slider(b, "Spacing", &range::SPACING, 5.0)?
        .default_value(f64::from(model::SPACING))
        .format(|v| format!("{:.1}", v / 10.0));
    spacing.on_change(|v| preview_only(|c| c.spacing = number(v)));
    spacing.on_settle(|v| save(|c| c.spacing = number(v)));
    let date_colour = swatches(b, "Date colour", &COLOURS, Some((ink, "The text's own")))?;
    date_colour.on_change(|i| save(|c| c.date_colour = swatch_colour(&COLOURS, i, true)));

    let bar = segmented(b, "Side", &BARS)?;
    bar.on_change(|i| save(|c| c.bar = BARS[i.min(BARS.len() - 1)].0));
    let accent = swatches(
        b,
        "Bar colour",
        &COLOURS,
        Some((cx.accent, "Accent colour")),
    )?;
    accent.on_change(|i| save(|c| c.accent = swatch_colour(&COLOURS, i, true)));
    let bar_width = slider(b, "Thickness", &range::BAR_WIDTH, 1.0)?;
    bar_width.on_change(|v| preview_only(|c| c.bar_width = number(v)));
    bar_width.on_settle(|v| save(|c| c.bar_width = number(v)));
    let bar_length = slider(b, "Bar length", &range::BAR_LENGTH, 5.0)?;
    bar_length.on_change(|v| preview_only(|c| c.bar_length = number(v)));
    bar_length.on_settle(|v| save(|c| c.bar_length = number(v)));
    let bar_radius = slider(b, "Rounded ends", &range::BAR_RADIUS, 5.0)?;
    bar_radius.on_change(|v| preview_only(|c| c.bar_radius = number(v)));
    bar_radius.on_settle(|v| save(|c| c.bar_radius = number(v)));

    let plate = Select::new(&cx, &layer, b.tree(), tr("Plate"), &names(&plates()), None)?;
    plate.on_change(|i| {
        let all = plates();
        save(|c| c.plate = all[i.min(all.len() - 1)].0);
    });
    let plate_colour = swatches(b, "Plate colour", &COLOURS, Some((ink, "Automatic")))?;
    plate_colour.on_change(|i| save(|c| c.plate_colour = swatch_colour(&COLOURS, i, true)));
    let plate_padding = slider(b, "Padding", &range::PLATE_PADDING, 1.0)?;
    plate_padding.on_change(|v| preview_only(|c| c.plate_padding = number(v)));
    plate_padding.on_settle(|v| save(|c| c.plate_padding = number(v)));
    let plate_radius = slider(b, "Plate corners", &range::PLATE_RADIUS, 1.0)?;
    plate_radius.on_change(|v| preview_only(|c| c.plate_radius = number(v)));
    plate_radius.on_settle(|v| save(|c| c.plate_radius = number(v)));

    let controls = Rc::new(Controls {
        on: on.clone(),
        face: face.clone(),
        place: place.clone(),
        corner: corner.clone(),
        free: free.clone(),
        hours: hours.clone(),
        seconds: seconds.clone(),
        ampm: ampm.clone(),
        size: size.clone(),
        digits: digits.clone(),
        font: font.clone(),
        fonts,
        weight: weight.clone(),
        time_colour: time_colour.clone(),
        calendar: calendar.clone(),
        date: date.clone(),
        pattern: pattern.clone(),
        date_size: date_size.clone(),
        order: order.clone(),
        spacing: spacing.clone(),
        date_colour: date_colour.clone(),
        bar: bar.clone(),
        accent: accent.clone(),
        bar_width: bar_width.clone(),
        bar_length: bar_length.clone(),
        bar_radius: bar_radius.clone(),
        plate: plate.clone(),
        plate_colour: plate_colour.clone(),
        plate_padding: plate_padding.clone(),
        plate_radius: plate_radius.clone(),
    });

    type Row<'a> = (&'a str, Option<&'a str>, Trailing);
    let mut clock_rows: Vec<Row> = vec![
        (
            "VANTA clock",
            Some(CAPTION_ON),
            Trailing::Toggle(on.clone()),
        ),
        ("Face", None, Trailing::Control(face.node())),
        (
            "Placement",
            Some(CAPTION_PLACE),
            Trailing::Control(place.node()),
        ),
        (
            "Corner",
            Some(CAPTION_CORNER),
            Trailing::Control(corner.node()),
        ),
    ];
    if let Some(free) = &free {
        clock_rows.push((
            "Without the VANTA bar",
            Some(CAPTION_FREE),
            Trailing::Toggle(free.clone()),
        ));
    }
    let groups: [(&str, Vec<Row>); 5] = [
        ("Clock", clock_rows),
        (
            "Time",
            vec![
                ("Hours", None, Trailing::Control(hours.node())),
                ("Seconds", None, Trailing::Toggle(seconds.clone())),
                (
                    "AM and PM",
                    Some(CAPTION_AMPM),
                    Trailing::Control(ampm.node()),
                ),
                ("Time size", None, Trailing::Control(size.node())),
                ("Digits", None, Trailing::Control(digits.node())),
                ("Font", None, Trailing::Control(font.node())),
                ("Weight", None, Trailing::Control(weight.node())),
                ("Time colour", None, Trailing::Control(time_colour.node())),
            ],
        ),
        (
            "Date",
            vec![
                ("Calendar", None, Trailing::Control(calendar.node())),
                ("Date", None, Trailing::Control(date.node())),
                (
                    "Custom format",
                    Some(CAPTION_CUSTOM),
                    Trailing::Control(pattern.node()),
                ),
                (
                    "Date size",
                    Some(CAPTION_WITH_DATE),
                    Trailing::Control(date_size.node()),
                ),
                (
                    "Date's place",
                    Some(CAPTION_BLOCK),
                    Trailing::Control(order.node()),
                ),
                (
                    "Spacing",
                    Some(CAPTION_SPACING),
                    Trailing::Control(spacing.node()),
                ),
                (
                    "Date colour",
                    Some(CAPTION_WITH_DATE),
                    Trailing::Control(date_colour.node()),
                ),
            ],
        ),
        (
            "Accent bar",
            vec![
                ("Side", Some(CAPTION_BAR), Trailing::Control(bar.node())),
                ("Bar colour", None, Trailing::Control(accent.node())),
                (
                    "Thickness",
                    Some(CAPTION_BAR),
                    Trailing::Control(bar_width.node()),
                ),
                (
                    "Bar length",
                    Some(CAPTION_BAR),
                    Trailing::Control(bar_length.node()),
                ),
                (
                    "Rounded ends",
                    Some(CAPTION_BAR),
                    Trailing::Control(bar_radius.node()),
                ),
            ],
        ),
        (
            "Clock plate",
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
    for (title, rows) in groups {
        let mut made = Vec::new();
        for (name, caption, trailing) in rows {
            let control = match &trailing {
                Trailing::Control(n) => *n,
                Trailing::Toggle(t) => t.node(),
                _ => continue,
            };
            let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?
                .wrap(b.tree());
            let row = if name == "Without the VANTA bar" {
                super::conflicts::row(b, row, Feature::FreeClock, "Aesthetics", name)?
            } else {
                row
            };
            // The clock's face is where its right-click opens the page.
            let en = if name == "Face" { "Clock face" } else { name };
            index.add(
                en,
                arabic(en),
                ("Aesthetics", arabic("Aesthetics")),
                Spot {
                    page,
                    row: row.node(),
                    scroll: Some(frame.scroll().clone()),
                    control: Some(control),
                },
            );
            made.push(row);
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
        if title == "Clock" {
            super::aesthetics_off::note(b, column, super::aesthetics_off::Of::Clock)?;
        }
        let group = SettingGroup::new(&cx, b.tree(), tr(title), made)?;
        b.tree().append(column, group.node());
        b.live(group);
    }
    b.live(face);
    b.live(place);
    b.live(corner);
    b.live(hours);
    b.live(ampm);
    b.live(size);
    b.live(digits);
    b.live(font);
    b.live(weight);
    b.live(time_colour);
    b.live(calendar);
    b.live(date);
    b.live(pattern);
    b.live(date_size);
    b.live(order);
    b.live(spacing);
    b.live(date_colour);
    b.live(bar);
    b.live(accent);
    b.live(bar_width);
    b.live(bar_length);
    b.live(bar_radius);
    b.live(plate);
    b.live(plate_colour);
    b.live(plate_padding);
    b.live(plate_radius);
    controls.show(&c)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a control changes nothing of is greyed: a dial has no hours to
    /// count in twelve, one line without its date no dot to colour.
    #[test]
    fn what_a_face_does_not_have_does_not_count() {
        let of = |face: Face, date: DateForm, order: Order| {
            let c = Counts::of(&Clock {
                face,
                date,
                order,
                ..Clock::default()
            });
            (c.words, c.spacing, c.accent)
        };
        let (long, none) = (DateForm::Long, DateForm::Hidden);
        assert_eq!(of(Face::Large, long, Order::Below), (true, true, true));
        assert_eq!(of(Face::Large, long, Order::Beside), (true, false, true));
        assert_eq!(of(Face::Large, none, Order::Below), (true, false, true));
        assert_eq!(of(Face::Line, long, Order::Below), (true, true, true));
        assert_eq!(of(Face::Line, none, Order::Below), (true, false, false));
        assert_eq!(of(Face::Analog, long, Order::Below), (false, false, true));
        let hidden = Counts::of(&Clock {
            bar: BarSide::Hidden,
            ..Clock::default()
        });
        assert!(!hidden.accent, "no bar of colour, nothing to colour");
    }
}
