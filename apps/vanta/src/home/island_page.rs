//! The Island page (`07` P9): the settings of the island (`04` S4,
//! [`super::island`]) under a stage that shows its open panel over a frame
//! of a game ([`super::island_stage`]).
//!
//! The switch; its pages, their order and the one it opens on; what opens
//! it; how it looks; the Discord it speaks with
//! ([`super::island_discord`]); the theme it wears
//! ([`super::theme_picker`]). A rail beside the stage goes to each (`02`
//! §8). A change is saved at once and the island follows.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_core::island::{Island, Language, Page, Size, Trigger};
use vanta_core::settings::Settings;
use vanta_core::shortcut::Action;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use super::aesthetics_look::{index_of, names, GLASSES};
use super::island_discord::Controls as Discord;
use super::island_pages::page_name;
use super::island_stage::Shown as Stage;
use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trf};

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

/// Each language by its own name, in either one.
const LANGUAGES: [(Language, &str); 2] = [
    (Language::English, "English"),
    (Language::Arabic, "العربية"),
];

const CAPTION_MATERIAL: &str = "What lies behind its pages.";

/// The page's controls, set again from the settings after each change.
struct Controls {
    stage: Stage,
    row: SettingRow,
    on: Toggle,
    pages: [Toggle; 2],
    order: Segmented,
    first: Segmented,
    trigger: Segmented,
    hide_idle: Toggle,
    in_games: Toggle,
    size: Segmented,
    material: (SettingRow, Select),
    language: Segmented,
    discord: Discord,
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

pub(super) fn saved() -> Settings {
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

pub(super) fn save(change: impl FnOnce(&mut Island)) {
    save_all(|s| change(&mut s.island));
}

/// The page shows what is saved again (its own change, a kit's).
pub fn shown_again() {
    if let Some(c) = shown() {
        if let Err(e) = c.show(&saved()) {
            log(&e);
        }
    }
}

/// The page shows how the island stands with Discord now.
pub fn discord_changed() {
    if let Some(c) = shown() {
        if let Err(e) = c.discord.show(&saved()) {
            log(&e);
        }
    }
}

/// Runs `f` on the page's Discord while it is built.
pub(super) fn with_discord(f: impl FnOnce(&Discord)) {
    if let Some(c) = shown() {
        f(&c.discord);
    }
}

/// The page's stage while it is built (tests).
pub fn stage() -> Option<Stage> {
    shown().map(|c| c.stage.clone())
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
        self.row.set_text(tr(PAGE), Some(&about(s)))?;

        let all = island.mended();
        let several = island.shown().len() > 1;
        for (toggle, page) in self.pages.iter().zip(Page::ALL) {
            let on = all.iter().any(|c| c.page == page && c.on);
            toggle.set_on(on)?;
            // The last one shown stays.
            toggle.set_enabled(several || !on)?;
        }
        self.order.select(at(all[0].page))?;
        self.first.select(at(island.opens_on()))?;
        for i in 0..Page::ALL.len() {
            self.order.set_enabled(i, several)?;
            self.first.set_enabled(i, several)?;
        }

        self.trigger.select(index_of(&TRIGGERS, island.trigger))?;
        self.hide_idle.set_on(island.hide_idle)?;
        self.in_games.set_on(island.in_games)?;

        self.size.select(index_of(&SIZES, island.size))?;
        let themed = s.themes.current.is_some();
        let (row, material) = &self.material;
        material.set_chosen(Some(index_of(&GLASSES, island.glass)))?;
        material.set_enabled(!themed)?;
        let says = if themed {
            super::overlay_page::CAPTION_THEMED
        } else {
            CAPTION_MATERIAL
        };
        row.set_text(tr("Material"), Some(tr(says)))?;
        self.language
            .select(index_of(&LANGUAGES, island.language))?;
        self.discord.show(s)
    }
}

/// Where `page` is among the pages there are.
fn at(page: Page) -> usize {
    Page::ALL.iter().position(|p| *p == page).unwrap_or(0)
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
pub(super) struct Spots<'a> {
    page: usize,
    frame: &'a Frame,
    index: &'a mut Index<Spot>,
    /// The sections' names and headings, in the page's order.
    sections: Vec<(&'static str, NodeId)>,
}

impl Spots<'_> {
    pub(super) fn add(&mut self, name: &str, row: NodeId, control: NodeId) {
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
    pub(super) fn control(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
        control: NodeId,
    ) -> Result<SettingRow> {
        self.row(b, name, caption, Trailing::Control(control), control)
    }

    /// A row with a switch, on or off.
    pub(super) fn switch(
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

    /// A row with a choice among `words`, each already in the user's
    /// language.
    fn choice(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
        words: &[&str],
        on_change: impl Fn(usize) + 'static,
    ) -> Result<(SettingRow, Segmented)> {
        let cx = Rc::clone(b.cx());
        let choice = Segmented::new(&cx, b.tree(), tr(name), words, 0)?;
        choice.on_change(on_change);
        let row = self.control(b, name, caption, choice.node())?;
        b.live(choice.clone());
        Ok((row, choice))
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
    pub(super) fn section(&mut self, b: &mut Builder, title: &'static str) -> NodeId {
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
pub(super) fn group(
    b: &mut Builder,
    column: NodeId,
    name: &str,
    rows: Vec<SettingRow>,
) -> Result<()> {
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
    let (row, on) = spots.switch(b, PAGE, &about(&s), s.island_enabled)?;
    on.on_change(|on| save_all(|s| s.island_enabled = on));
    group(b, column, PAGE, vec![row.clone()])?;

    // Its pages.
    let column = spots.section(b, "Pages");
    let (music, music_on) = spots.switch(b, "Music", tr("What plays, and its buttons."), true)?;
    let (talk, talk_on) = spots.switch(
        b,
        "Discord",
        tr("Your call and your direct messages."),
        true,
    )?;
    let pages = [music_on, talk_on];
    for (toggle, page) in pages.iter().zip(Page::ALL) {
        toggle.on_change(move |on| save(|i| i.set_on(page, on)));
    }
    let words = Page::ALL.map(|p| tr(page_name(p)));
    let (order_row, order) = spots.choice(
        b,
        "First in the row",
        tr("The order of its tabs."),
        &words,
        |i| save(|x| x.move_page(Page::ALL[i], 0)),
    )?;
    let (first_row, first) = spots.choice(
        b,
        "Opens on",
        tr("The page in front when it opens, if it has something to show."),
        &words,
        |i| save(|x| x.first = Page::ALL[i]),
    )?;
    group(b, column, "Pages", vec![music, talk, order_row, first_row])?;

    // What opens it, and when it is there.
    let column = spots.section(b, "Behaviour");
    let words = TRIGGERS.map(|(_, n)| tr(n));
    let (trigger_row, trigger) = spots.choice(
        b,
        "How it opens",
        tr("At the top of the main screen, or with its key."),
        &words,
        |i| save(|x| x.trigger = TRIGGERS[i].0),
    )?;
    let (idle_row, hide_idle) = spots.switch(
        b,
        "Hide when idle",
        tr("Not there while it has only the time to show."),
        false,
    )?;
    hide_idle.on_change(|on| save(|i| i.hide_idle = on));
    let (games_row, in_games) = spots.switch(
        b,
        "Show in games",
        tr("When off, only its key opens it over a game."),
        false,
    )?;
    in_games.on_change(|on| save(|i| i.in_games = on));
    group(
        b,
        column,
        "Behaviour",
        vec![trigger_row, idle_row, games_row],
    )?;

    // How it looks, and the language it speaks.
    let column = spots.section(b, "Look");
    let words = SIZES.map(|(_, n)| tr(n));
    let (size_row, size) = spots.choice(b, "Size", tr("How large it is."), &words, |i| {
        save(|x| x.size = SIZES[i].0);
    })?;
    let layer = b.layer().clone();
    let material = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Material"),
        &names(&GLASSES),
        None,
    )?;
    material.on_change(|i| save(|x| x.glass = GLASSES[i.min(GLASSES.len() - 1)].0));
    let material_row = spots.control(b, "Material", tr(CAPTION_MATERIAL), material.node())?;
    b.live(material.clone());
    let words = LANGUAGES.map(|(_, n)| n);
    let (language_row, language) = spots.choice(
        b,
        "Island language",
        tr("Its own, whatever VANTA's is."),
        &words,
        |i| save(|x| x.language = LANGUAGES[i].0),
    )?;
    group(
        b,
        column,
        "Look",
        vec![size_row, material_row.clone(), language_row],
    )?;

    let discord = Discord::build(b, &mut spots, &s)?;

    // What it wears, as every other surface does.
    let column = spots.section(b, "Theme");
    for (name, row, control) in super::theme_picker::build(b, PAGE, column)? {
        spots.add(name, row, control);
    }
    frame.rail(b, tr("On this page"), &spots.sections)?;

    let controls = Rc::new(Controls {
        stage,
        row,
        on,
        pages,
        order,
        first,
        trigger,
        hide_idle,
        in_games,
        size,
        material: (material_row, material),
        language,
        discord,
    });
    controls.show(&s)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}
