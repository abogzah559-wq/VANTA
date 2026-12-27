//! The Overlay page (`07` P9): the settings of the performance overlay
//! (`04` S5, [`super::overlay`]) under a stage that shows its own plate
//! over a frame of a game ([`super::overlay_stage`]).
//!
//! The switch; the templates as cards; the readings, each with its colour
//! and its switch, put in order by dragging ([`OrderGroup`]); where the
//! plate stands; how it looks; the theme it wears
//! ([`super::theme_picker`]); when it shows; and each game's own rule. A
//! rail beside the stage goes to each (`02` §8).
//! A change is saved at once and the overlay follows; what a slider moves
//! is saved when it settles, the stage following it meanwhile.
//!
//! The list keeps every reading: those that are off stay where the user
//! put them while the page is open, and come after the others when it is
//! made again (the settings keep the order of the ones shown).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::conflicts::Feature;
use vanta_core::overlay::{Compat, Metric, Overlay, Place, Template, SCALE_MAX, SCALE_MIN};
use vanta_core::settings::Settings;
use vanta_core::shortcut::Action;
use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Size, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::{SWATCH, SWATCH_GAP, SWATCH_RING, SWATCH_RING_GAP};
use vanta_ui::tokens::{space, Color, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::{ColorButton, ColorSwatchRow};
use vanta_ui::widgets::dialog::Popover;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::order::OrderGroup;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Range, Widget};
use windows::core::Result;

use super::aesthetics_look::{index_of, names, number, swatch_at, swatch_colour, swatches};
use super::aesthetics_look::{COLOURS, GLASSES};
use super::options::Index;
use super::overlay_stage::Shown as Stage;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{arabic, is_arabic, tr, trf};

/// The page's title, as the settings window's index has it.
const PAGE: &str = "Overlay";

/// The templates' names and what each is.
const TEMPLATES: [(Template, &str, &str); 6] = [
    (Template::Notch, "Notch", "Joined to the screen's edge."),
    (Template::Island, "Pill", "A little away from the edge."),
    (Template::Bar, "Strip", "As wide as the screen."),
    (Template::Corner, "Corner card", "Two columns in a corner."),
    (
        Template::Minimal,
        "Minimal",
        "The frame rate alone, while a game fills the screen.",
    ),
    (Template::Vertical, "Vertical", "One reading a row."),
];

/// Where the plate is, across and down, as [`Place::at`] has it.
const ACROSS: [(i32, &str); 3] = [(-1, "Left"), (0, "Centre"), (1, "Right")];
const DOWN: [(i32, &str); 3] = [(-1, "Top"), (0, "Middle"), (1, "Bottom")];

/// The rules over a game.
const COMPATS: [(Compat, &str); 3] = [
    (Compat::Topmost, "Over the game"),
    (Compat::LowImpact, "Low impact"),
    (Compat::Off, "Not shown"),
];

/// How far the plate may be moved from its place, DIP, either way.
const SHIFT: i16 = 200;

const CAPTION_HEIGHT: &str = "How high on the screen it shows. Some templates have fewer places.";
const CAPTION_SIDE: &str = "Which side of the screen it shows at.";
const CAPTION_SCREEN: &str = "The screen it shows on.";
const CAPTION_ONE_SCREEN: &str = "There is one screen.";
/// Where a plate moved by the sliders is: in its place, or to one side of
/// it and to the other.
const MOVED: [[&str; 3]; 2] = [
    ["In its place", "{} to the left", "{} to the right"],
    ["In its place", "{} up", "{} down"],
];
const CAPTION_MATERIAL: &str = "What lies behind the readings.";
/// Under a theme the glass is not seen.
pub(super) const CAPTION_THEMED: &str = "The theme chosen below covers it.";
const CAPTION_WIDE: &str = "Strip is as wide as the screen: it has no room to move.";
const CAPTION_WARNINGS: &str =
    "A reading past its alert's warning level turns amber, past its critical level red.";
const CAPTION_IN_GAMES: &str =
    "Hidden while no game is in front: a program that fills the screen and is no browser or player.";
const CAPTION_CAPTURES: &str = "You see it; screenshots, recordings and streams don't.";
const CAPTION_LEARNED: &str = "Found by the self-test.";
const CAPTION_CHOSEN: &str = "Chosen by you.";
const CAPTION_ADD: &str = "Give one game a rule of its own.";

/// A reading's name in the list, and what it says.
fn words(m: Metric) -> (&'static str, &'static str) {
    match m {
        Metric::Fps => ("Frame rate", "The game's frames a second."),
        Metric::Low => ("1% low frame rate", "The rate its slowest frames ran at."),
        Metric::FrameTime => ("Frame time", "How long a frame takes, in milliseconds."),
        Metric::FrameGraph => ("Frame time graph", "Its frame times over the last minute."),
        Metric::Cpu => ("CPU load", "How busy the processor is."),
        Metric::CpuTemp => ("CPU temperature", "Read by the PawnIO driver."),
        Metric::CpuPower => ("CPU power", "In watts, read by the PawnIO driver."),
        Metric::Gpu => ("GPU load", "How busy the graphics card is."),
        Metric::GpuTemp => ("GPU temperature", "NVIDIA cards only."),
        Metric::GpuPower => ("GPU power", "In watts. NVIDIA cards only."),
        Metric::Vram => ("GPU memory", "How much of it is in use. NVIDIA cards only."),
        Metric::Ram => ("Memory", "How much of it is in use."),
        Metric::Network => ("Network", "Down and up, in megabits a second."),
        Metric::Battery => ("Battery", "Its charge, on a laptop."),
        Metric::Clock => ("Time", "As Windows' clock shows it."),
    }
}

/// What the reading's row says: that the processor's two need a driver
/// this PC does not have, where it is so.
fn caption(m: Metric, driver: bool) -> &'static str {
    match m {
        Metric::CpuTemp | Metric::CpuPower if !driver => {
            "Needs the PawnIO driver: turn on Processor temperature and power in General."
        }
        _ => words(m).1,
    }
}

/// The page's controls, set again from the settings after each change.
struct Controls {
    stage: Stage,
    row: SettingRow,
    on: Toggle,
    cards: Vec<(Template, Tile, Stage)>,
    hint: Value,
    list: OrderGroup,
    /// By the list's rows: the reading, its switch and its colour.
    readings: Vec<(Metric, Toggle, ColorButton)>,
    picker: ColorSwatchRow,
    /// What the colour's popover says, and whose colour it chooses.
    picks: Value,
    picking: Cell<usize>,
    down: Segmented,
    across: Segmented,
    screen: Select,
    screens: usize,
    shift: [(SettingRow, Slider); 2],
    material: (SettingRow, Select),
    size: (SettingRow, Slider),
    warnings: Toggle,
    in_games: Toggle,
    captures: Toggle,
    /// The games with a rule: the program, its row and its rule.
    games: Vec<(String, SettingRow, Select)>,
    ui: Weak<vanta_ui::Ui>,
}

thread_local! {
    /// The page's controls while it is built (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// Saves a change of the overlay; it follows, and the page.
fn save(change: impl FnOnce(&mut Overlay)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s.overlay);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        crate::log::error("overlay page", &e);
    }
    if let Some(app) = super::App::running() {
        app.follow_overlay();
    }
    shown_again();
    super::conflicts::changed();
}

/// The stage follows `change`, not saved yet.
fn preview(change: impl FnOnce(&mut Overlay)) {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    let mut s = saved();
    change(&mut s.overlay);
    if let Err(e) = c.stage.show(&s) {
        crate::log::error("overlay page", &e);
    }
}

/// The page shows what is saved again (its own change, the shortcut's, a
/// kit's).
pub fn shown_again() {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    if let Err(e) = c.show(&saved()) {
        crate::log::error("overlay page", &e);
    }
}

/// The readings' list while the page is built (tests).
pub fn list() -> Option<OrderGroup> {
    SHOWN.with(|s| s.borrow().upgrade().map(|c| c.list.clone()))
}

/// The page's stage while it is built (tests).
pub fn stage() -> Option<Stage> {
    SHOWN.with(|s| s.borrow().upgrade().map(|c| c.stage.clone()))
}

/// The readings in the list's order: the ones shown first, then the
/// others.
fn listed(o: &Overlay) -> Vec<Metric> {
    let mut all: Vec<Metric> = Vec::new();
    for m in o.metrics.iter().copied().chain(Metric::ALL) {
        if !all.contains(&m) {
            all.push(m);
        }
    }
    all
}

/// The place across and down of it that a template's plate is at, moved
/// to (`x`, `y`): none where it may not be.
fn place_at(template: Template, x: i32, y: i32) -> Option<Place> {
    template.places().iter().copied().find(|p| p.at() == (x, y))
}

/// The plate's own colour for its readings (it is dark in both themes).
fn own_colour() -> Color {
    TEXT_PRIMARY.get(Theme::Dark)
}

/// The colours a reading may have beside the plate's own.
fn colours() -> &'static [([u8; 3], &'static str)] {
    // White is the plate's own.
    &COLOURS[1..]
}

/// The colour of `m`, and what it is called.
fn colour_of(o: &Overlay, m: Metric) -> (Color, String) {
    match o.colour(m) {
        None => (own_colour(), tr("The plate's own").to_owned()),
        Some(c) => (
            super::bar_parts::colour(c, 1.0),
            colours()
                .iter()
                .find(|(x, _)| *x == c)
                .map_or_else(String::new, |(_, n)| tr(n).to_owned()),
        ),
    }
}

/// `ACROSS` as it is shown: the screen's left is on the left in Arabic
/// too.
fn across() -> [(i32, &'static str); 3] {
    let mut all = ACROSS;
    if is_arabic() {
        all.reverse();
    }
    all
}

impl Controls {
    fn show(&self, s: &Settings) -> Result<()> {
        let o = &s.overlay;
        self.stage.show(s)?;
        self.row
            .set_text(tr("Performance overlay"), Some(&opens(s)))?;
        self.on.set_on(s.overlay_enabled)?;
        for (t, tile, card) in &self.cards {
            tile.set_chosen(*t == o.template)?;
            card.show(s)?;
        }
        self.show_readings(o)?;
        let (x, y) = o.placed().at();
        for (i, (v, _)) in DOWN.into_iter().enumerate() {
            self.down
                .set_enabled(i, place_at(o.template, x, v).is_some())?;
        }
        self.down.select((y + 1) as usize)?;
        for (i, (v, _)) in across().into_iter().enumerate() {
            self.across
                .set_enabled(i, place_at(o.template, v, y).is_some())?;
        }
        let at = across().into_iter().position(|(v, _)| v == x);
        self.across.select(at.unwrap_or(1))?;
        self.screen
            .set_chosen(Some(usize::from(o.monitor).min(self.screens - 1)))?;
        for (i, (row, slider)) in self.shift.iter().enumerate() {
            slider.set_value(f64::from(o.offset[i]))?;
            let wide = i == 0 && o.template == Template::Bar;
            slider.set_enabled(!wide)?;
            let says = if wide {
                tr(CAPTION_WIDE).to_owned()
            } else {
                moved(i, f64::from(o.offset[i]))
            };
            row.set_text(tr(SHIFTS[i]), Some(&says))?;
        }
        let themed = s.themes.current.is_some();
        let (row, material) = &self.material;
        material.set_chosen(Some(index_of(&GLASSES, o.material)))?;
        material.set_enabled(!themed)?;
        let says = if themed {
            CAPTION_THEMED
        } else {
            CAPTION_MATERIAL
        };
        row.set_text(tr("Material"), Some(tr(says)))?;
        let (row, size) = &self.size;
        size.set_value(f64::from(o.scale))?;
        row.set_text(tr("Size"), Some(&sized(f64::from(o.scale))))?;
        self.warnings.set_on(o.warnings)?;
        self.in_games.set_on(o.in_games_only)?;
        self.captures.set_on(o.hidden_from_capture)?;
        for (exe, row, select) in &self.games {
            let rule = o.games.iter().find(|g| g.exe == *exe);
            let learned = rule.is_some_and(|g| g.learned);
            row.set_text(
                exe,
                Some(tr(if learned {
                    CAPTION_LEARNED
                } else {
                    CAPTION_CHOSEN
                })),
            )?;
            select.set_chosen(Some(index_of(&COMPATS, o.compat(exe))))?;
        }
        Ok(())
    }

    /// The readings' list. It keeps the order it has where that shows what
    /// is saved.
    fn show_readings(&self, o: &Overlay) -> Result<()> {
        let minimal = o.template == Template::Minimal;
        self.hint.set_text(tr(hint(minimal)))?;
        for (m, toggle, colour) in &self.readings {
            toggle.set_on(o.metrics.contains(m))?;
            let (c, name) = colour_of(o, *m);
            colour.set_colour(c, &name)?;
            // Minimal shows the frame rate, whatever the list has.
            let live = !minimal || *m == Metric::Fps;
            colour.set_enabled(live)?;
            toggle.set_enabled(!minimal)?;
        }
        self.list.set_enabled(!minimal)?;
        let now = self.list.order();
        let shown: Vec<Metric> = now
            .iter()
            .map(|&i| self.readings[i].0)
            .filter(|m| o.metrics.contains(m))
            .collect();
        if shown != o.metrics {
            let order: Vec<usize> = listed(o)
                .into_iter()
                .filter_map(|m| self.readings.iter().position(|(x, ..)| *x == m))
                .collect();
            self.list.set_order(&order);
        }
        self.pick(self.picking.get(), o)
    }

    /// The colour's popover shows the colour of row `i`'s reading.
    fn pick(&self, i: usize, o: &Overlay) -> Result<()> {
        self.picking.set(i);
        let m = self.readings[i].0;
        self.picks.set_text(tr(words(m).0))?;
        self.picker.select(swatch_at(colours(), o.colour(m), true))
    }

    /// The readings that are on, in the list's order.
    fn chosen(&self, order: &[usize]) -> Vec<Metric> {
        order
            .iter()
            .map(|&i| &self.readings[i])
            .filter(|(_, toggle, _)| toggle.is_on())
            .map(|(m, ..)| *m)
            .collect()
    }
}

/// What stands over the readings' list.
fn hint(minimal: bool) -> &'static str {
    if minimal {
        "The Minimal template shows the frame rate alone."
    } else {
        "Drag a reading by its grip to move it. The plate shows them in this order."
    }
}

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::overlay();
        let Some(frame) = frames.get(page) else {
            return Ok(());
        };
        build(b, frame, page, index)
    })
}

/// A column of the page under the heading `title`, which the rail goes to.
fn section(b: &mut Builder, spots: &mut Spots, title: &'static str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let column = column(b, spots.frame);
    let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, heading.node());
    spots.sections.push((tr(title), heading.node()));
    b.still(heading);
    column
}

/// A column of the page.
fn column(b: &mut Builder, frame: &Frame) -> NodeId {
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    column
}

/// The window's index and the page's place in it.
struct Spots<'a> {
    page: usize,
    frame: &'a Frame,
    index: &'a mut Index<Spot>,
    /// The sections' names and headings, in the page's order.
    sections: Vec<(&'static str, NodeId)>,
}

impl Spots<'_> {
    fn add(&mut self, name: &str, row: NodeId, control: NodeId) {
        self.index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page: self.page,
                row,
                scroll: Some(self.frame.scroll().clone()),
                control: Some(control),
            },
        );
    }

    /// A row named `name`, in the index, ending in `trailing`, whose
    /// control is `control`.
    fn row(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
        trailing: Trailing,
        control: NodeId,
    ) -> Result<SettingRow> {
        let cx = Rc::clone(b.cx());
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(caption), trailing)?;
        self.add(name, row.node(), control);
        Ok(row)
    }

    /// A row with a switch, on or off.
    fn switch(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
        on: bool,
    ) -> Result<(SettingRow, Toggle)> {
        let cx = Rc::clone(b.cx());
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
        let node = toggle.node();
        let row = self.row(b, name, caption, Trailing::Toggle(toggle.clone()), node)?;
        Ok((row, toggle))
    }
}

/// Shows `rows` as the card `name` in `column`.
fn group(b: &mut Builder, column: NodeId, name: &str, rows: Vec<SettingRow>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let group = SettingGroup::new(&cx, b.tree(), tr(name), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    Ok(())
}

/// What the switch says about its key.
fn opens(s: &Settings) -> String {
    match s.shortcuts.get(Action::Overlay) {
        Some(key) => trf(
            "Your PC's readings over your games. {} shows or hides it (change the key in Shortcuts).",
            &[&key],
        ),
        None => tr("Your PC's readings over your games. Give it a key in Shortcuts to show or hide it.")
            .to_owned(),
    }
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let s = saved();
    let stage = frame.stage(b, tr("Overlay preview"))?;
    let stage = Stage::new(&cx, &stage, None, s.clone())?;
    let mut spots = Spots {
        page,
        frame,
        index,
        sections: Vec::new(),
    };

    // The switch: its own name is heading enough.
    let column = column(b, frame);
    let (row, on) = spots.switch(b, "Performance overlay", &opens(&s), s.overlay_enabled)?;
    let said = row.clone();
    on.on_change(|on| {
        if let Some(app) = super::App::running() {
            if let Err(e) = app.set_overlay(on) {
                crate::log::error("overlay page", &e);
            }
        }
    });
    group(b, column, "Performance overlay", vec![row])?;

    let cards = templates(b, &s, &mut spots)?;
    let readings = readings(b, frame, &s, &mut spots)?;
    let placed = position(b, &s, &mut spots)?;
    let look = look(b, &s, &mut spots)?;

    // What it wears, as every other surface does.
    let column = section(b, &mut spots, "Theme");
    for (name, row, control) in super::theme_picker::build(b, PAGE, column)? {
        spots.add(name, row, control);
    }

    // When it shows.
    let column = section(b, &mut spots, "Behaviour");
    let o = &s.overlay;
    let (first, in_games) =
        spots.switch(b, "Only in games", tr(CAPTION_IN_GAMES), o.in_games_only)?;
    in_games.on_change(|on| save(|o| o.in_games_only = on));
    let (second, captures) = spots.switch(
        b,
        "Hidden from captures",
        tr(CAPTION_CAPTURES),
        o.hidden_from_capture,
    )?;
    captures.on_change(|on| save(|o| o.hidden_from_capture = on));
    group(b, column, "Behaviour", vec![first, second])?;

    let games = games(b, &s, &mut spots)?;
    frame.rail(b, tr("On this page"), &spots.sections)?;

    let controls = Rc::new(Controls {
        stage,
        row: said,
        on,
        cards,
        hint: readings.hint,
        list: readings.list,
        readings: readings.rows,
        picker: readings.picker,
        picks: readings.picks,
        picking: Cell::new(0),
        down: placed.down,
        across: placed.across,
        screen: placed.screen,
        screens: placed.screens,
        shift: placed.shift,
        material: look.0,
        size: look.1,
        warnings: look.2,
        in_games,
        captures,
        games,
        ui: Rc::downgrade(&cx.ui),
    });
    controls.show(&s)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}

/// The templates' cards, three to a row.
fn templates(
    b: &mut Builder,
    s: &Settings,
    spots: &mut Spots,
) -> Result<Vec<(Template, Tile, Stage)>> {
    const COLUMNS: usize = 3;
    let cx = Rc::clone(b.cx());
    let column = section(b, spots, "Template");
    let grid = b.tree().add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(1.0); COLUMNS]).gaps(space::CARD_GAP, space::CARD_GAP),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    spots.add("Template", grid, grid);
    let mut cards = Vec::new();
    for (i, (template, name, about)) in TEMPLATES.into_iter().enumerate() {
        let tile = Tile::new(&cx, b.tree(), tr(name), space::SCALE[2])?.describe(tr(about));
        let props = b.tree().props(tile.node());
        b.tree().set_props(
            tile.node(),
            Props {
                cell: GridCell::at(i / COLUMNS, i % COLUMNS),
                align: Some((Align::Stretch, Align::Stretch)),
                ..props
            },
        );
        b.tree().append(grid, tile.node());
        // Shown before what it holds, which goes in it.
        b.live(tile.clone());
        let stage = PreviewStage::new(&cx, b.tree(), tr(name))?.nested()?;
        b.tree().append(tile.content(), stage.node());
        let card = Stage::new(&cx, &stage, Some(template), s.clone())?;
        b.still(stage);
        for (text, style, colour) in [
            (name, Style::BODY_STRONG, TEXT_PRIMARY),
            (about, Style::CAPTION, TEXT_SECONDARY),
        ] {
            let label = Label::new(&cx, b.tree(), tr(text), style, colour).unread();
            b.tree().append(tile.content(), label.node());
            b.still(label);
        }
        tile.on_invoke(move || save(|o| o.template = template));
        cards.push((template, tile, card));
    }
    Ok(cards)
}

/// The readings' part of the page.
struct Readings {
    hint: Value,
    list: OrderGroup,
    rows: Vec<(Metric, Toggle, ColorButton)>,
    picker: ColorSwatchRow,
    picks: Value,
}

fn readings(b: &mut Builder, frame: &Frame, s: &Settings, spots: &mut Spots) -> Result<Readings> {
    let cx = Rc::clone(b.cx());
    let o = &s.overlay;
    let column = section(b, spots, "Readings");
    let hint = Value::new(
        &cx,
        b.tree(),
        tr(hint(o.template == Template::Minimal)),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, hint.node());
    b.still(hint.clone());

    // Where a reading's colour is chosen: one popover for them all.
    let holds = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3]).align(Align::Start)),
        Props::default(),
    );
    let layer = b.layer().clone();
    let popover = Popover::new(&cx, &layer, b.tree(), holds, tr("Colour"))?;
    b.floating(popover.clone());
    let picks = Value::new(
        &cx,
        b.tree(),
        tr(words(listed(o)[0]).0),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    );
    // As wide as the colours under it, whatever it says.
    let wide = colours().len() as f32 + 1.0;
    let side = SWATCH + 2.0 * (SWATCH_RING + SWATCH_RING_GAP);
    let props = b.tree().props(picks.node());
    b.tree().set_props(
        picks.node(),
        Props {
            max: Size::new(wide * (side + SWATCH_GAP) - SWATCH_GAP, props.max.h),
            ..props
        },
    );
    b.tree().append(holds, picks.node());
    b.still(picks.clone());
    let picker = swatches(
        b,
        "Colour",
        colours(),
        Some((own_colour(), "The plate's own")),
    )?;
    b.tree().append(holds, picker.node());
    b.floating(picker.clone());
    picker.on_change(|i| {
        let picked = SHOWN
            .with(|s| s.borrow().upgrade())
            .map(|c| c.readings[c.picking.get()].0);
        if let Some(m) = picked {
            save(|o| o.set_colour(m, swatch_colour(colours(), i, true)));
        }
    });

    let driver = crate::driver::installed();
    let mut rows = Vec::new();
    let mut made = Vec::new();
    for (i, m) in listed(o).into_iter().enumerate() {
        let (name, _) = words(m);
        let (row, toggle) =
            spots.switch(b, name, tr(caption(m, driver)), o.metrics.contains(&m))?;
        toggle.on_change(|_| reordered(None));
        let (colour, says) = colour_of(o, m);
        let button = ColorButton::new(
            &cx,
            b.tree(),
            &trf("Colour of {}", &[&tr(name)]),
            colour,
            &says,
        )?;
        button.on_press({
            let popover = popover.clone();
            move |(window, at, keyboard)| {
                let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
                    return;
                };
                if let Err(e) = c.pick(i, &saved().overlay) {
                    crate::log::error("overlay page", &e);
                }
                let focus = c
                    .picker
                    .selected()
                    .and_then(|k| c.picker.swatches().get(k).copied());
                popover.open(&window, at, focus, keyboard);
            }
        });
        let row = row.beside(b.tree(), button.node());
        rows.push((row, trf("Place of {}", &[&tr(name)])));
        made.push((m, toggle, button));
    }
    let list = OrderGroup::new(
        &cx,
        b.tree(),
        tr("Readings"),
        rows,
        |i, n| trf("{} of {}", &[&i, &n]),
        Some(frame.scroll()),
    )?;
    list.on_order(|order| reordered(Some(order)));
    b.tree().append(column, list.node());
    b.live(list.clone());
    for (_, _, button) in &made {
        b.live(button.clone());
    }
    Ok(Readings {
        hint,
        list,
        rows: made,
        picker,
        picks,
    })
}

/// The readings that are on, saved in the list's order (`order`, or the
/// one it has).
fn reordered(order: Option<Vec<usize>>) {
    let Some(c) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    let metrics = c.chosen(&order.unwrap_or_else(|| c.list.order()));
    save(|o| o.metrics = metrics);
}

/// The position's part of the page.
struct Placed {
    down: Segmented,
    across: Segmented,
    screen: Select,
    screens: usize,
    shift: [(SettingRow, Slider); 2],
}

/// The sliders that move the plate from its place, across and down.
const SHIFTS: [&str; 2] = ["Move left or right", "Move up or down"];

/// How far the plate is moved `v` across (`i` 0) or down (1), in words.
fn moved(i: usize, v: f64) -> String {
    let v = v.round();
    let words = MOVED[i];
    let far = format!("{:.0}", v.abs());
    if v == 0.0 {
        tr(words[0]).to_owned()
    } else {
        trf(words[if v < 0.0 { 1 } else { 2 }], &[&far])
    }
}

/// The row named `name` says `says` under it from now on.
fn said(row: &SettingRow, name: &str, says: &str) {
    if let Err(e) = row.set_text(tr(name), Some(says)) {
        crate::log::error("overlay page", &e);
    }
}

/// How large the plate is, in words.
fn sized(v: f64) -> String {
    trf("{} % of its usual size", &[&format!("{v:.0}")])
}

fn position(b: &mut Builder, s: &Settings, spots: &mut Spots) -> Result<Placed> {
    let cx = Rc::clone(b.cx());
    let o = &s.overlay;
    let column = section(b, spots, "Position");
    let mut rows = Vec::new();

    let words = DOWN.map(|(_, n)| tr(n));
    let down = Segmented::new(&cx, b.tree(), tr("Height"), &words, 0)?;
    down.on_change(|i| {
        save(|o| {
            let (x, _) = o.placed().at();
            if let Some(p) = place_at(o.template, x, DOWN[i].0) {
                o.place = p;
            }
        });
    });
    let node = down.node();
    let row = spots.row(
        b,
        "Height",
        tr(CAPTION_HEIGHT),
        Trailing::Control(node),
        node,
    )?;
    rows.push(super::conflicts::row(
        b,
        row,
        Feature::OverlayPlace,
        PAGE,
        "Height",
    )?);

    let words = across().map(|(_, n)| tr(n));
    let side = Segmented::new(&cx, b.tree(), tr("Side"), &words, 0)?;
    side.on_change(|i| {
        save(|o| {
            let (_, y) = o.placed().at();
            if let Some(p) = place_at(o.template, across()[i].0, y) {
                o.place = p;
            }
        });
    });
    let node = side.node();
    rows.push(spots.row(b, "Side", tr(CAPTION_SIDE), Trailing::Control(node), node)?);

    // The main screen, then every screen from the left (0.1.0's list).
    let count = super::bar::monitors().len();
    let mut screens = vec![tr("Main screen").to_owned()];
    if count > 1 {
        screens.extend((1..=count).map(|n| trf("Screen {}", &[&n])));
    }
    let layer = b.layer().clone();
    let screen = Select::new(&cx, &layer, b.tree(), tr("Screen"), &screens, None)?;
    screen.on_change(|i| save(|o| o.monitor = u8::try_from(i).unwrap_or(0)));
    screen.set_enabled(count > 1)?;
    let node = screen.node();
    let says = if count > 1 {
        CAPTION_SCREEN
    } else {
        CAPTION_ONE_SCREEN
    };
    rows.push(spots.row(b, "Screen", tr(says), Trailing::Control(node), node)?);

    let range = |v: i16| Range {
        min: f64::from(-SHIFT),
        max: f64::from(SHIFT),
        value: f64::from(v),
        step: 2.0,
    };
    let mut shift = Vec::new();
    for (i, name) in SHIFTS.into_iter().enumerate() {
        // The screen's left is on the left in Arabic too.
        let slider = Slider::new(&cx, b.tree(), tr(name), range(o.offset[i]))?
            .default_value(0.0)
            .origin(0.0)
            .left_to_right()
            .format(move |v| moved(i, v));
        let node = slider.node();
        let says = moved(i, f64::from(o.offset[i]));
        let row = spots.row(b, name, &says, Trailing::Control(node), node)?;
        slider.on_change({
            let row = row.clone();
            move |v| {
                said(&row, name, &moved(i, v));
                preview(|o| o.offset[i] = v.round() as i16);
            }
        });
        slider.on_settle(move |v| save(|o| o.offset[i] = v.round() as i16));
        rows.push(row.clone());
        shift.push((row, slider));
    }
    group(b, column, "Position", rows)?;
    b.live(down.clone());
    b.live(side.clone());
    b.live(screen.clone());
    for (_, s) in &shift {
        b.live(s.clone());
    }
    let shift = <[(SettingRow, Slider); 2]>::try_from(shift)
        .unwrap_or_else(|_| unreachable!("two sliders were made"));
    Ok(Placed {
        down,
        across: side,
        screen,
        screens: screens.len(),
        shift,
    })
}

/// The rows of [`look`] the page comes back to: material, size, warnings.
type Looks = ((SettingRow, Select), (SettingRow, Slider), Toggle);

/// How the plate looks: its material, its size and the warning colours.
fn look(b: &mut Builder, s: &Settings, spots: &mut Spots) -> Result<Looks> {
    let cx = Rc::clone(b.cx());
    let o = &s.overlay;
    let column = section(b, spots, "Look");
    let layer = b.layer().clone();
    let material = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Material"),
        &names(&GLASSES),
        None,
    )?;
    material.on_change(|i| save(|o| o.material = GLASSES[i.min(GLASSES.len() - 1)].0));
    let node = material.node();
    let first = spots.row(
        b,
        "Material",
        tr(CAPTION_MATERIAL),
        Trailing::Control(node),
        node,
    )?;
    let material_row = first.clone();
    let size = Slider::new(
        &cx,
        b.tree(),
        tr("Size"),
        Range {
            min: f64::from(SCALE_MIN),
            max: f64::from(SCALE_MAX),
            value: f64::from(o.scale),
            step: 5.0,
        },
    )?
    .default_value(100.0)
    .format(|v| trf("{} %", &[&format!("{v:.0}")]));
    let node = size.node();
    let says = sized(f64::from(o.scale));
    let second = spots.row(b, "Size", &says, Trailing::Control(node), node)?;
    size.on_change({
        let row = second.clone();
        move |v| {
            said(&row, "Size", &sized(v));
            preview(|o| o.scale = number(v));
        }
    });
    size.on_settle(|v| save(|o| o.scale = number(v)));
    let (third, warnings) = spots.switch(b, "Warning colours", tr(CAPTION_WARNINGS), o.warnings)?;
    warnings.on_change(|on| save(|o| o.warnings = on));
    group(b, column, "Look", vec![first, second.clone(), third])?;
    b.live(material.clone());
    b.live(size.clone());
    Ok(((material_row, material), (second, size), warnings))
}

/// Each game's rule, and the way to give one to another game.
fn games(
    b: &mut Builder,
    s: &Settings,
    spots: &mut Spots,
) -> Result<Vec<(String, SettingRow, Select)>> {
    let cx = Rc::clone(b.cx());
    let column = section(b, spots, "Games");
    let about = Label::new(
        &cx,
        b.tree(),
        tr("Low impact hides it while the game holds the mouse; its key shows it for three seconds."),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, about.node());
    b.still(about);
    let layer = b.layer().clone();
    let mut rows = Vec::new();
    let mut shown = Vec::new();
    let mut removes = Vec::new();
    for g in &s.overlay.games {
        let name = trf("Overlay over {}", &[&g.exe]);
        let select = Select::new(&cx, &layer, b.tree(), &name, &names(&COMPATS), None)?;
        select.on_change({
            let exe = g.exe.clone();
            move |i| save(|o| o.set_compat(&exe, COMPATS[i.min(COMPATS.len() - 1)].0))
        });
        let remove = Button::new(&cx, b.tree(), tr("Remove"), Variant::Secondary)?
            .named(&trf("{}, {}", &[&tr("Remove"), &g.exe]));
        remove.on_invoke({
            let exe = g.exe.clone();
            move || {
                let exe = exe.clone();
                later(move || {
                    save(|o| o.forget(&exe));
                    built_again();
                });
            }
        });
        let line = b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::default(),
        );
        b.tree().append(line, select.node());
        b.tree().append(line, remove.node());
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            &g.exe,
            Some(tr(CAPTION_CHOSEN)),
            Trailing::Control(line),
        )?
        .told();
        rows.push(row.clone());
        shown.push((g.exe.clone(), row, select));
        removes.push(remove);
    }
    let add = Button::new(&cx, b.tree(), tr("Choose…"), Variant::Secondary)?
        .named(&trf("{}, {}", &[&tr("Choose…"), &tr("Add a game")]))
        .describe(tr(CAPTION_ADD));
    add.on_invoke(ask_game);
    let node = add.node();
    rows.push(spots.row(
        b,
        "Add a game",
        tr(CAPTION_ADD),
        Trailing::Control(node),
        node,
    )?);
    group(b, column, "Games", rows)?;
    for (_, _, select) in &shown {
        b.live(select.clone());
    }
    for r in removes {
        b.live(r);
    }
    b.live(add);
    Ok(shown)
}

/// Runs `f` once what runs now is done.
fn later(f: impl FnOnce() + 'static) {
    let ui = SHOWN.with(|s| s.borrow().upgrade().and_then(|c| c.ui.upgrade()));
    if let Some(ui) = ui {
        if let Err(e) = ui.after(Duration::ZERO, f) {
            crate::log::error("overlay page", &e);
        }
    }
}

/// The page built again: a game added or taken away shows.
fn built_again() {
    if let Some(window) = super::App::running().and_then(|a| a.settings()) {
        window.again(PAGE);
    }
}

/// Asks for a game's program, on a thread of its own (the dialog waits
/// until it is closed).
fn ask_game() {
    let ui = SHOWN.with(|s| s.borrow().upgrade().and_then(|c| c.ui.upgrade()));
    let Some(poster) = ui.and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("game-file".into())
        .spawn(move || {
            let ask = |d: FileDialog| -> Option<PathBuf> {
                d.set_title(tr("Add a game"))
                    .add_filter(file_dialog::kind(tr("Programs")), &["exe"])
                    .pick_file()
            };
            if let Some(path) = file_dialog::over(owner, ask) {
                poster.post(move || add_game(&path));
            }
        });
    if let Err(e) = started {
        crate::log::error("overlay page", &e);
    }
}

/// Gives the game whose program is `path` a rule of its own, the default
/// until another is chosen; one that has a rule keeps it.
pub fn add_game(path: &Path) {
    let Some(exe) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return;
    };
    let has = saved()
        .overlay
        .games
        .iter()
        .any(|g| g.exe.eq_ignore_ascii_case(&exe));
    if !has {
        save(|o| o.set_compat(&exe, Compat::Topmost));
        built_again();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_every_reading_once_the_shown_ones_first() {
        let o = Overlay {
            metrics: vec![Metric::Ram, Metric::Fps],
            ..Overlay::default()
        };
        let all = listed(&o);
        assert_eq!(
            all[..4],
            [Metric::Ram, Metric::Fps, Metric::Low, Metric::FrameTime]
        );
        assert_eq!(all.len(), Metric::ALL.len());
        for m in Metric::ALL {
            assert_eq!(all.iter().filter(|x| **x == m).count(), 1, "{m:?}");
        }
    }

    #[test]
    fn every_template_has_a_card_and_only_its_places_are_offered() {
        let cards: Vec<Template> = TEMPLATES.iter().map(|(t, ..)| *t).collect();
        assert_eq!(cards, Template::ALL);
        // A corner card has no middle; a notch no side.
        assert_eq!(place_at(Template::Corner, 0, -1), None);
        assert_eq!(place_at(Template::Corner, 1, -1), Some(Place::TopRight));
        assert_eq!(place_at(Template::Notch, -1, -1), None);
        assert_eq!(place_at(Template::Notch, 0, 1), Some(Place::Bottom));
        // The middle of the screen is no place.
        assert_eq!(place_at(Template::Vertical, 0, 0), None);
        // From every place a template may be at, another is one step away.
        for t in Template::ALL {
            for p in t.places() {
                let (x, y) = p.at();
                let steps = [-1, 0, 1].into_iter().filter(|v| {
                    (*v != x && place_at(t, *v, y).is_some())
                        || (*v != y && place_at(t, x, *v).is_some())
                });
                assert!(steps.count() > 0, "{t:?} {p:?}");
            }
        }
    }

    #[test]
    fn the_processors_heat_says_what_it_needs() {
        assert!(caption(Metric::CpuTemp, false).starts_with("Needs the PawnIO driver"));
        assert_eq!(caption(Metric::CpuTemp, true), "Read by the PawnIO driver.");
        assert_eq!(caption(Metric::Ram, false), words(Metric::Ram).1);
    }
}
