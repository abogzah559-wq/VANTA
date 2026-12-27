//! The Island page (`07` P9): the settings of the island (`04` S4,
//! [`super::island`]) under a stage that shows its open panel over a frame
//! of a game ([`super::island_stage`]).
//!
//! The switch; the panel's pages, put in order by dragging
//! ([`OrderGroup`]), and the one it opens on; what opens it; how it looks;
//! the focus timer's times; the theme it wears ([`super::theme_picker`]).
//! While the overlay is off, whose plate the island opens from, a banner
//! over them turns it on. A rail beside the stage goes to each (`02` §8).
//! A change is saved at once and the island follows. The stage turns to
//! the page a change is about.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::island::{Island, Page, Size, Trigger, FOCUS_MAX, RADII};
use vanta_core::overlay::Template;
use vanta_core::settings::Settings;
use vanta_core::shortcut::Action;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::order::OrderGroup;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::{Range, Widget};
use windows::core::Result;

use super::aesthetics_look::{index_of, names, number, GLASSES};
use super::island_pages::page_name;
use super::island_stage::Shown as Stage;
use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trf, trn};

/// The page's title, as the settings window's index has it.
pub const PAGE: &str = "Island";

const TRIGGERS: [(Trigger, &str); 3] = [
    (Trigger::Hover, "Pointing"),
    (Trigger::Click, "Clicking"),
    (Trigger::Shortcut, "Key only"),
];

const SIZES: [(Size, &str); 3] = [
    (Size::Small, "Small"),
    (Size::Medium, "Medium"),
    (Size::Large, "Large"),
];

const CAPTION_LAST: &str = "The island shows one page at least.";
const CAPTION_FIRST: &str = "What you see first.";
const CAPTION_FIRST_OFF: &str = "Choosing a page that is off turns it on.";
const CAPTION_TRIGGER: &str = "On the overlay, or with its key.";
const CAPTION_IN_GAMES: &str = "When off, only its key opens it over a game.";
const CAPTION_KEY_ONLY: &str = "Its key opens it in games too.";
const CAPTION_SIZE: &str = "How large it opens.";
const CAPTION_MATERIAL: &str = "What lies behind its pages.";
const CAPTION_CORNERS: &str = "How round its corners are.";

/// The focus timer's two times: its row's name, and the longest offered,
/// minutes (a longer one saved stays); as the widgets panel's settings
/// offer them ([`super::aesthetics_widgets`]).
const TIMES: [(&str, u8); 2] = [("Focus", FOCUS_MAX), ("Break", 30)];
const TIME_STEP: f64 = 5.0;

/// A page's name in the index, and what it is.
fn words(page: Page) -> (&'static str, &'static str) {
    match page {
        Page::NowPlaying => ("Now playing", "What is playing, and its controls."),
        Page::Volume => ("Sound", "The volume, the sound devices and the microphone."),
        Page::Mixer => ("App mixer", "Each app's own volume."),
        Page::Todo => ("To-do", "A short list, kept on this PC."),
        Page::Focus => ("Focus timer", "Time to work, then time to rest."),
        Page::Devices => ("Devices", "The batteries of your wireless accessories."),
        Page::Actions => ("Quick actions", "Do not disturb, and hiding the overlay."),
        Page::System => (
            "System",
            "The overlay's readings, large, with their last minute.",
        ),
    }
}

/// The page's controls, set again from the settings after each change.
struct Controls {
    stage: Stage,
    /// Whether the page was made with the overlay on: without the banner.
    overlay_on: bool,
    row: SettingRow,
    on: Toggle,
    list: OrderGroup,
    /// By the list's rows: the page, its row and its switch.
    pages: Vec<(Page, SettingRow, Toggle)>,
    first: (SettingRow, Select),
    trigger: Segmented,
    in_games: (SettingRow, Toggle),
    size: Segmented,
    material: (SettingRow, Select),
    corners: Segmented,
    times: [(SettingRow, Slider); 2],
    ui: Weak<vanta_ui::Ui>,
}

thread_local! {
    /// The page's controls while it is built (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
}

fn log(e: &dyn std::fmt::Display) {
    crate::log::error("island page", e);
}

fn shown() -> Option<Rc<Controls>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// Saves a change of the settings; the island follows, and the page.
fn save_all(change: impl FnOnce(&mut Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        log(&e);
    }
    if let Some(app) = super::App::running() {
        app.follow_overlay();
    }
    shown_again();
}

fn save(change: impl FnOnce(&mut Island)) {
    save_all(|s| change(&mut s.island));
}

/// The stage turns to `page`, which a change is about.
fn turn_to(page: Page) {
    if let Some(Err(e)) = shown().map(|c| c.stage.turn_to(page)) {
        log(&e);
    }
}

/// The page shows what is saved again (its own change, the overlay's, a
/// kit's).
pub fn shown_again() {
    let Some(c) = shown() else {
        return;
    };
    let s = saved();
    if let Err(e) = c.show(&s) {
        log(&e);
    }
    // The banner comes and goes with the overlay.
    if c.overlay_on != s.overlay_enabled {
        later(|| {
            if let Some(window) = super::App::running().and_then(|a| a.settings()) {
                window.again(PAGE);
            }
        });
    }
}

/// Runs `f` once what runs now is done.
fn later(f: impl FnOnce() + 'static) {
    if let Some(ui) = shown().and_then(|c| c.ui.upgrade()) {
        if let Err(e) = ui.after(Duration::ZERO, f) {
            log(&e);
        }
    }
}

/// The pages' list while the page is built (tests).
pub fn list() -> Option<OrderGroup> {
    shown().map(|c| c.list.clone())
}

/// The page's stage while it is built (tests).
pub fn stage() -> Option<Stage> {
    shown().map(|c| c.stage.clone())
}

/// `n` minutes, in words.
fn minutes(n: f64) -> String {
    let n = n.round() as u64;
    trn("{} minutes", n, &[&n])
}

/// What the switch says: the island's key.
fn about(s: &Settings) -> String {
    match s.shortcuts.get(Action::Island) {
        Some(key) => trf(
            "{} opens and closes it (change the key in Shortcuts).",
            &[&key],
        ),
        None => tr("Give it a key in Shortcuts to open it from the keyboard.").to_owned(),
    }
}

impl Controls {
    fn show(&self, s: &Settings) -> Result<()> {
        let island = &s.island;
        self.stage.show(s)?;
        self.on.set_on(s.island_enabled)?;
        self.on.set_enabled(s.overlay_enabled)?;
        self.row.set_text(tr(PAGE), Some(&about(s)))?;

        let choices = island.mended();
        let shown = island.shown();
        for (page, row, toggle) in &self.pages {
            let on = shown.contains(page);
            // The last one stays: a panel of no page is none.
            let last = on && shown.len() == 1;
            toggle.set_on(on)?;
            toggle.set_enabled(!last)?;
            let (name, what) = words(*page);
            row.set_text(tr(name), Some(tr(if last { CAPTION_LAST } else { what })))?;
        }
        let order: Vec<usize> = choices
            .iter()
            .filter_map(|c| self.pages.iter().position(|(p, ..)| *p == c.page))
            .collect();
        if self.list.order() != order {
            self.list.set_order(&order);
        }
        let (row, first) = &self.first;
        let page = island.opens_on();
        first.set_chosen(Page::ALL.iter().position(|p| *p == page))?;
        let says = if shown.len() == Page::ALL.len() {
            CAPTION_FIRST
        } else {
            CAPTION_FIRST_OFF
        };
        row.set_text(tr("Page it opens on"), Some(tr(says)))?;

        self.trigger.select(index_of(&TRIGGERS, island.trigger))?;
        let keyed = island.trigger == Trigger::Shortcut;
        let (row, toggle) = &self.in_games;
        toggle.set_on(island.in_games)?;
        toggle.set_enabled(!keyed)?;
        let says = if keyed {
            CAPTION_KEY_ONLY
        } else {
            CAPTION_IN_GAMES
        };
        row.set_text(tr("Opens in games"), Some(tr(says)))?;

        self.size.select(index_of(&SIZES, island.size))?;
        let themed = s.themes.current.is_some();
        let (row, material) = &self.material;
        material.set_chosen(Some(index_of(&GLASSES, island.material)))?;
        material.set_enabled(!themed)?;
        let says = if themed {
            super::overlay_page::CAPTION_THEMED
        } else {
            CAPTION_MATERIAL
        };
        row.set_text(tr("Material"), Some(tr(says)))?;
        self.corners.select(corner(island))?;
        for ((name, _), ((row, slider), n)) in TIMES.into_iter().zip(
            self.times
                .iter()
                .zip([island.focus.focus, island.focus.rest]),
        ) {
            slider.set_value(f64::from(n))?;
            row.set_text(tr(name), Some(&minutes(f64::from(n))))?;
        }
        Ok(())
    }
}

/// Which of [`RADII`] the island has.
fn corner(island: &Island) -> usize {
    RADII
        .iter()
        .position(|r| f32::from(*r) == island.radius())
        .unwrap_or(RADII.len() - 1)
}

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::island();
        let Some(frame) = frames.get(page) else {
            return Ok(());
        };
        build(b, frame, page, index)
    })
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

    /// A row that ends in `control`.
    fn control(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
        control: NodeId,
    ) -> Result<SettingRow> {
        self.row(b, name, caption, Trailing::Control(control), control)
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

    /// A column of the page.
    fn column(&self, b: &mut Builder) -> NodeId {
        let column = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(self.frame.groups(), column);
        column
    }

    /// A column of the page under the heading `title`, which the rail goes
    /// to.
    fn section(&mut self, b: &mut Builder, title: &'static str) -> NodeId {
        let cx = Rc::clone(b.cx());
        let column = self.column(b);
        let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(column, heading.node());
        self.sections.push((tr(title), heading.node()));
        b.still(heading);
        column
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

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let s = saved();
    let stage = frame.stage(b, tr("Island preview"))?;
    let stage = Stage::new(&cx, &stage, s.clone())?;
    let mut spots = Spots {
        page,
        frame,
        index,
        sections: Vec::new(),
    };

    // The switch: its own name is heading enough.
    let column = spots.column(b);
    if !s.overlay_enabled {
        let banner = Banner::new(
            &cx,
            b.tree(),
            Tone::Info,
            tr("The island opens from the overlay, which is off now."),
            Some(tr("Turn on the overlay")),
        )?;
        if let Some(action) = banner.action() {
            action.on_invoke(turn_on);
        }
        b.tree().append(column, banner.node());
        b.live(banner);
    } else if let Some(why) = only_in_games(&s) {
        let banner = Banner::new(&cx, b.tree(), Tone::Info, tr(why), None)?;
        b.tree().append(column, banner.node());
        b.still(banner);
    }
    let (row, on) = spots.switch(b, PAGE, &about(&s), s.island_enabled)?;
    on.on_change(|on| save_all(|s| s.island_enabled = on));
    group(b, column, PAGE, vec![row.clone()])?;

    let (list, rows, first) = panel_pages(b, &s, &mut spots)?;
    let (trigger, in_games) = opening(b, &s, &mut spots)?;
    let (size, material, corners) = look(b, &s, &mut spots)?;
    let times = timer(b, &s, &mut spots)?;

    // What it wears, as every other surface does.
    let column = spots.section(b, "Theme");
    for (name, row, control) in super::theme_picker::build(b, PAGE, column)? {
        spots.add(name, row, control);
    }
    frame.rail(b, tr("On this page"), &spots.sections)?;

    let controls = Rc::new(Controls {
        stage,
        overlay_on: s.overlay_enabled,
        row,
        on,
        list,
        pages: rows,
        first,
        trigger,
        in_games,
        size,
        material,
        corners,
        times,
        ui: Rc::downgrade(&cx.ui),
    });
    controls.show(&s)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}

/// Why the island opens only over a game now: it grows from the overlay,
/// which shows only then.
fn only_in_games(s: &Settings) -> Option<&'static str> {
    if s.overlay.in_games_only {
        Some("The island opens from the overlay, which is set to show only in games.")
    } else if s.overlay.template == Template::Minimal {
        Some("The island opens from the overlay, whose Minimal template shows only in games.")
    } else {
        None
    }
}

/// Turns the overlay on, which the island needs.
fn turn_on() {
    if let Some(app) = super::App::running() {
        if let Err(e) = app.set_overlay(true) {
            log(&e);
        }
    }
}

/// The pages' list, a row's parts by page, and the page it opens on.
type PanelPages = (
    OrderGroup,
    Vec<(Page, SettingRow, Toggle)>,
    (SettingRow, Select),
);

fn panel_pages(b: &mut Builder, s: &Settings, spots: &mut Spots) -> Result<PanelPages> {
    let cx = Rc::clone(b.cx());
    let column = spots.section(b, "Pages");
    let hint = Label::new(
        &cx,
        b.tree(),
        tr("Drag a page by its grip to move it. The island shows them in this order."),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, hint.node());
    b.still(hint);

    let mut rows = Vec::new();
    let mut made = Vec::new();
    for c in s.island.mended() {
        let page = c.page;
        let (name, what) = words(page);
        let (row, toggle) = spots.switch(b, name, tr(what), c.on)?;
        toggle.on_change(move |on| {
            save(|i| i.set_on(page, on));
            if on {
                turn_to(page);
            }
        });
        rows.push((row.clone(), trf("Place of {}", &[&tr(name)])));
        made.push((page, row, toggle));
    }
    let list = OrderGroup::new(
        &cx,
        b.tree(),
        tr("Pages"),
        rows,
        |i, n| trf("{} of {}", &[&i, &n]),
        Some(spots.frame.scroll()),
    )?;
    list.on_order(|order| {
        let Some(c) = shown() else {
            return;
        };
        let pages: Vec<Page> = order.iter().map(|&i| c.pages[i].0).collect();
        save(|i| {
            for (to, page) in pages.into_iter().enumerate() {
                i.move_page(page, to);
            }
        });
    });
    b.tree().append(column, list.node());
    b.live(list.clone());

    let layer = b.layer().clone();
    let names: Vec<String> = Page::ALL.map(|p| page_name(p).to_owned()).to_vec();
    let first = Select::new(&cx, &layer, b.tree(), tr("Page it opens on"), &names, None)?;
    first.on_change(|i| {
        let page = Page::ALL[i.min(Page::ALL.len() - 1)];
        save(|i| {
            i.set_on(page, true);
            i.first = page;
        });
        turn_to(page);
    });
    let node = first.node();
    let row = spots.control(b, "Page it opens on", tr(CAPTION_FIRST), node)?;
    group(b, column, "Pages", vec![row.clone()])?;
    b.live(first.clone());
    Ok((list, made, (row, first)))
}

/// What opens it, and whether it does in games.
fn opening(
    b: &mut Builder,
    s: &Settings,
    spots: &mut Spots,
) -> Result<(Segmented, (SettingRow, Toggle))> {
    let cx = Rc::clone(b.cx());
    let column = spots.section(b, "Behaviour");
    let words = TRIGGERS.map(|(_, n)| tr(n));
    let trigger = Segmented::new(&cx, b.tree(), tr("How it opens"), &words, 0)?;
    trigger.on_change(|i| save(|x| x.trigger = TRIGGERS[i].0));
    let node = trigger.node();
    let first = spots.control(b, "How it opens", tr(CAPTION_TRIGGER), node)?;
    let (second, in_games) =
        spots.switch(b, "Opens in games", tr(CAPTION_IN_GAMES), s.island.in_games)?;
    in_games.on_change(|on| save(|i| i.in_games = on));
    group(b, column, "Behaviour", vec![first, second.clone()])?;
    b.live(trigger.clone());
    Ok((trigger, (second, in_games)))
}

/// How it looks: its size, its material and its corners.
fn look(
    b: &mut Builder,
    s: &Settings,
    spots: &mut Spots,
) -> Result<(Segmented, (SettingRow, Select), Segmented)> {
    let cx = Rc::clone(b.cx());
    let column = spots.section(b, "Look");
    let words = SIZES.map(|(_, n)| tr(n));
    let size = Segmented::new(&cx, b.tree(), tr("Size"), &words, 1)?;
    size.on_change(|i| save(|x| x.size = SIZES[i].0));
    let node = size.node();
    let first = spots.control(b, "Size", tr(CAPTION_SIZE), node)?;
    let layer = b.layer().clone();
    let material = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Material"),
        &names(&GLASSES),
        None,
    )?;
    material.on_change(|i| save(|x| x.material = GLASSES[i.min(GLASSES.len() - 1)].0));
    let node = material.node();
    let second = spots.control(b, "Material", tr(CAPTION_MATERIAL), node)?;
    let material_row = second.clone();
    let radii = RADII.map(|r| r.to_string());
    let words: Vec<&str> = radii.iter().map(String::as_str).collect();
    let corners = Segmented::new(&cx, b.tree(), tr("Corners"), &words, corner(&s.island))?;
    corners.on_change(|i| save(|x| x.radius = RADII[i]));
    let node = corners.node();
    let third = spots.control(b, "Corners", tr(CAPTION_CORNERS), node)?;
    group(b, column, "Look", vec![first, second, third])?;
    b.live(size.clone());
    b.live(material.clone());
    b.live(corners.clone());
    Ok((size, (material_row, material), corners))
}

/// The focus timer's times, minutes.
fn timer(b: &mut Builder, s: &Settings, spots: &mut Spots) -> Result<[(SettingRow, Slider); 2]> {
    let cx = Rc::clone(b.cx());
    let column = spots.section(b, "Focus timer");
    let now = [s.island.focus.focus, s.island.focus.rest];
    let mut time = |i: usize| -> Result<(SettingRow, Slider)> {
        let (name, most) = TIMES[i];
        let slider = Slider::new(
            &cx,
            b.tree(),
            tr(name),
            Range {
                min: TIME_STEP,
                max: f64::from(most.max(now[i])),
                value: f64::from(now[i]),
                step: TIME_STEP,
            },
        )?
        .format(minutes);
        let node = slider.node();
        let row = spots.control(b, name, &minutes(f64::from(now[i])), node)?;
        slider.on_change({
            let row = row.clone();
            move |v| {
                if let Err(e) = row.set_text(tr(name), Some(&minutes(v))) {
                    log(&e);
                }
            }
        });
        slider.on_settle(move |v| {
            save(|x| {
                let to = if i == 0 {
                    &mut x.focus.focus
                } else {
                    &mut x.focus.rest
                };
                *to = number(v);
            });
            super::island::timer_changed();
            // The widgets panel's settings offer the same two.
            super::aesthetics_widgets::shown_again();
            turn_to(Page::Focus);
        });
        Ok((row, slider))
    };
    let made = [time(0)?, time(1)?];
    let rows = made.iter().map(|(row, _)| row.clone()).collect();
    group(b, column, "Focus timer", rows)?;
    for (_, slider) in &made {
        b.live(slider.clone());
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_said_as_the_panel_names_it() {
        for page in Page::ALL {
            let (name, what) = words(page);
            assert_eq!(tr(name), page_name(page));
            assert!(what.ends_with('.'), "{what}");
        }
    }

    #[test]
    fn the_corners_shown_are_the_islands_own() {
        for (i, r) in RADII.into_iter().enumerate() {
            let island = Island {
                radius: r,
                ..Island::default()
            };
            assert_eq!(corner(&island), i);
        }
        // One written by hand is the nearest offered.
        let odd = Island {
            radius: 18,
            ..Island::default()
        };
        assert_eq!(RADII[corner(&odd)], 20);
    }
}
