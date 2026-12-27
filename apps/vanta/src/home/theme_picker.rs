//! The theme picker (`07` P9, `04` S6) of the Overlay page and the Island
//! page: a card for each theme, showing it as the open island does, and
//! one for none; whether the bar takes it too; and the user's own themes:
//! made from a picture or a video, taken from a file, framed again,
//! exported, removed (with an Undo).
//!
//! One theme is worn by every surface, so both pages show the same
//! choice, and what one changes the other follows. Files are read and
//! written on a thread of their own; a long video says how far it is and
//! can be stopped.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use vanta_core::settings::Settings;
use vanta_core::theme::{Kind, Themes, EXTENSION};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Grid, GridCell, Kind as Lay, NodeId, Props, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::{Message, Toaster};
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::aesthetics_kits::UNDO_FOR;
use super::theme::{self, Found, Place, Refused, Removed, Still, STILL_CARD};
use super::theme_crop::{self, Draft};
use super::theme_media::{self, Fault, Made};
use super::theme_sample::{Sample, Spot, Writing};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{tr, trf};

/// The pages that have a picker.
const PAGES: [&str; 2] = ["Overlay", "Island"];
/// The cards in a row.
const COLUMNS: usize = 3;

const HINT: &str = "One theme for the island, the overlay and the clock. Pictures and videos of your own can be themes too.";
const CAPTION_NONE: &str = "The glass you chose.";
const CAPTION_BAR: &str = "Its background wears the theme too, while that bar is on.";
const CAPTION_ADD: &str = "A picture or a video of yours, or a theme file.";
const CAPTION_EDIT: &str = "Its name and the part of it you see.";
const CAPTION_EXPORT: &str = "Save it to a file, to keep or to give away.";
const CAPTION_REMOVE: &str = "Take it off the list.";
/// Why the three rows of a theme are off.
const CAPTION_YOURS: &str = "Only for themes you added.";

/// A theme's card.
struct Card {
    /// The theme; none: no theme.
    id: Option<String>,
    tile: Tile,
    face: Rc<Face>,
}

/// What a card's stage shows.
struct Face {
    cx: Rc<Context>,
    stage: PreviewStage,
    glass: vanta_ui::glass::Kind,
    /// Its still, once read (none: still being read).
    still: RefCell<Option<Option<Still>>>,
    sample: RefCell<Option<Sample>>,
}

impl Face {
    /// Draws the card at its stage's size.
    fn draw(&self) -> Result<()> {
        let size = self.stage.size();
        let still = self.still.borrow();
        let Some(still) = still.as_ref().filter(|_| size.0 > 0.0 && size.1 > 0.0) else {
            return Ok(());
        };
        let spot = Spot {
            at: (0.0, 0.0),
            size,
            // The stage's own corners cut it.
            radius: 0.0,
            scale: self.cx.scale,
            place: Place::Island,
            glass: self.glass,
            writing: Writing::Media,
        };
        let sample = Sample::new(&self.cx, self.stage.content(), spot, still.as_ref())?;
        // The one it had goes with this.
        *self.sample.borrow_mut() = Some(sample);
        Ok(())
    }
}

/// A page's picker, while the page is built.
struct Shown {
    /// The page it is on, and its number among those built.
    page: &'static str,
    number: u64,
    ui: Weak<Ui>,
    cards: Vec<Card>,
    on_bar: Toggle,
    add_row: SettingRow,
    add: Button,
    /// The rows of the theme that is on: each with its name, its caption
    /// and its button.
    of_theme: Vec<(SettingRow, &'static str, &'static str, Button)>,
    toaster: Toaster,
    /// The toast offering to put the last theme removed back.
    undo: RefCell<Option<(u64, Undo)>>,
}

/// The theme that was worn and is removed, to put back.
struct Undo {
    id: String,
    removed: Removed,
}

/// The file being read for a theme.
struct Reading {
    stop: Arc<AtomicBool>,
    /// How far it is, in hundredths.
    far: u32,
}

thread_local! {
    static SHOWN: RefCell<Vec<Weak<Shown>>> = const { RefCell::new(Vec::new()) };
    static NUMBER: Cell<u64> = const { Cell::new(0) };
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
}

fn shown() -> Vec<Rc<Shown>> {
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|w| w.strong_count() > 0);
        s.iter().filter_map(Weak::upgrade).collect()
    })
}

/// The picker of `page`, while it is built.
fn on(page: &str) -> Option<Rc<Shown>> {
    shown().into_iter().rev().find(|s| s.page == page)
}

fn log(e: &dyn std::fmt::Display) {
    crate::log::error("theme picker", &e.to_string());
}

fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// Saves a change of the themes; every surface follows, and the pages.
fn save(change: impl FnOnce(&mut Themes)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s.themes);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("theme picker", &e);
        return;
    }
    if let Some(app) = super::App::running() {
        if let Some(ui) = app.ui() {
            if let Err(e) = theme::follow(&ui, &s.themes) {
                log(&e);
            }
        }
        app.follow_overlay();
    }
    shown_again();
    // What a theme covers of the bar is not to be chosen meanwhile.
    super::aesthetics_look::shown_again();
}

/// The pickers show what is chosen now.
pub fn shown_again() {
    let s = saved();
    for p in shown() {
        if let Err(e) = p.show(&s) {
            log(&e);
        }
    }
}

/// The cards of `page`'s picker: each theme and its card (tests).
pub fn cards(page: &str) -> Vec<(Option<String>, Tile)> {
    on(page).map_or_else(Vec::new, |s| {
        s.cards
            .iter()
            .map(|c| (c.id.clone(), c.tile.clone()))
            .collect()
    })
}

/// Whether every card of `page` shows its theme (tests: they are read on
/// a thread).
pub fn pictured(page: &str) -> bool {
    on(page).is_some_and(|s| s.cards.iter().all(|c| c.face.sample.borrow().is_some()))
}

/// Whether a file is being read for a theme (tests).
pub fn reading() -> bool {
    READING.with(|r| r.borrow().is_some())
}

/// `page`'s toasts (tests).
pub fn toaster(page: &str) -> Option<Toaster> {
    on(page).map(|s| s.toaster.clone())
}

impl Shown {
    fn show(&self, s: &Settings) -> Result<()> {
        for c in &self.cards {
            c.tile.set_chosen(c.id == s.themes.current)?;
        }
        self.on_bar.set_on(s.themes.on_bar)?;
        self.on_bar.set_enabled(s.themes.current.is_some())?;
        let mine = s.themes.current.as_deref().is_some_and(is_users);
        for (row, name, caption, button) in &self.of_theme {
            let caption = tr(if mine { caption } else { CAPTION_YOURS });
            row.set_text(tr(name), Some(caption))?;
            button.set_description(caption);
            button.set_enabled(mine)?;
        }
        self.show_reading()
    }

    /// The row that adds a theme says how far the file being read is, and
    /// its button stops it.
    fn show_reading(&self) -> Result<()> {
        let far = READING.with(|r| r.borrow().as_ref().map(|r| r.far));
        let says = match far {
            Some(far) => trf("Reading it: {} %", &[&far]),
            None => tr(CAPTION_ADD).to_owned(),
        };
        self.add_row.set_text(tr("Add a theme"), Some(&says))?;
        let word = tr(if far.is_some() { "Cancel" } else { "Choose…" });
        self.add.set_label(word)
    }

    /// The still of the theme on card `i` was read.
    fn read(&self, i: usize, still: Option<Still>) -> Result<()> {
        let Some(card) = self.cards.get(i) else {
            return Ok(());
        };
        *card.face.still.borrow_mut() = Some(still);
        card.face.draw()
    }
}

/// Whether theme `id` is one the user added.
fn is_users(id: &str) -> bool {
    theme::find(id).is_some_and(|f| !f.own)
}

/// What a theme's card says under its name.
fn about(found: &Found) -> &'static str {
    match (found.own, found.theme.media.kind) {
        (true, Kind::Image) => "A picture",
        (true, Kind::Video) => "A video",
        (false, Kind::Image) => "Your picture",
        (false, Kind::Video) => "Your video",
    }
}

/// Rows the settings window's index finds: a name, its row, its control.
pub type Rows = Vec<(&'static str, NodeId, NodeId)>;

/// Builds `page`'s picker into `column`, under its heading.
pub fn build(b: &mut Builder, page: &'static str, column: NodeId) -> Result<Rows> {
    let cx = Rc::clone(b.cx());
    let s = saved();
    let hint = Label::new(&cx, b.tree(), tr(HINT), Style::BODY, TEXT_SECONDARY);
    b.tree().append(column, hint.node());
    b.still(hint);

    let grid = b.tree().add(
        Lay::Grid(
            Grid::new(vec![Track::Flex(1.0); COLUMNS]).gaps(space::CARD_GAP, space::CARD_GAP),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    let found = theme::all();
    let glass = super::bar_parts::kind(s.overlay.material);
    let mut cards = vec![card(b, grid, 0, None, glass)?];
    for (i, f) in found.iter().enumerate() {
        cards.push(card(b, grid, i + 1, Some(f), glass)?);
    }

    let mut rows = Vec::new();
    let mut spots: Rows = vec![("Theme", grid, grid)];
    let row = |b: &mut Builder, name: &'static str, caption: &str, trailing: Trailing| {
        SettingRow::new(&cx, b.tree(), None, tr(name), Some(tr(caption)), trailing)
    };
    let on_bar = Toggle::new(&cx, b.tree(), "")?.on(s.themes.on_bar);
    on_bar.on_change(|on| save(|t| t.on_bar = on));
    let bar = row(
        b,
        "Also on the VANTA bar",
        CAPTION_BAR,
        Trailing::Toggle(on_bar.clone()),
    )?;
    spots.push(("Also on the VANTA bar", bar.node(), on_bar.node()));
    rows.push(bar);
    let button = |b: &mut Builder, word: &str, name: &str, caption: &str| {
        Ok::<_, windows::core::Error>(
            Button::new(&cx, b.tree(), tr(word), Variant::Secondary)?
                .named(&trf("{}, {}", &[&tr(word), &tr(name)]))
                .describe(tr(caption)),
        )
    };
    let add =
        Button::new(&cx, b.tree(), tr("Choose…"), Variant::Secondary)?.describe(tr("Add a theme"));
    add.on_invoke(move || add_or_stop(page));
    let edit = button(b, "Edit…", "Edit this theme", CAPTION_EDIT)?;
    edit.on_invoke(move || edit_worn(page));
    let export = button(b, "Export…", "Export this theme", CAPTION_EXPORT)?;
    export.on_invoke(move || ask_export(page));
    let remove = button(b, "Remove", "Remove this theme", CAPTION_REMOVE)?;
    remove.on_invoke(move || later(page, move || remove_worn(page)));
    let mut add_row = None;
    let mut of_theme = Vec::new();
    for (name, caption, button) in [
        ("Add a theme", CAPTION_ADD, &add),
        ("Edit this theme", CAPTION_EDIT, &edit),
        ("Export this theme", CAPTION_EXPORT, &export),
        ("Remove this theme", CAPTION_REMOVE, &remove),
    ] {
        let row = row(b, name, caption, Trailing::Control(button.node()))?;
        spots.push((name, row.node(), button.node()));
        if add_row.is_none() {
            add_row = Some(row.clone());
        } else {
            of_theme.push((row.clone(), name, caption, button.clone()));
        }
        rows.push(row);
    }
    let Some(add_row) = add_row else {
        return Ok(spots);
    };
    let group = SettingGroup::new(&cx, b.tree(), tr("Theme"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    for button in [&add, &edit, &export, &remove] {
        b.live(button.clone());
    }
    theme_crop::build(b, page, edit.node())?;

    let layer = b.layer().clone();
    let toaster = Toaster::new(&cx, &layer, b.tree())?;
    toaster.on_action(move |toast| {
        if let Some(undo) = offered(page, toast) {
            later(page, move || put_back(page, undo));
        }
    });
    // Gone without it: the theme is gone for good. A press of its button
    // takes it off first, so this waits for the next turn.
    toaster.on_dismiss(move |toast| later(page, move || drop(offered(page, toast))));
    b.floating(toaster.clone());

    let number = NUMBER.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let picker = Rc::new(Shown {
        page,
        number,
        ui: Rc::downgrade(&cx.ui),
        cards,
        on_bar,
        add_row,
        add,
        of_theme,
        toaster,
        undo: RefCell::default(),
    });
    picker.show(&s)?;
    picker.read_stills(found);
    SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        s.retain(|w| w.strong_count() > 0);
        s.push(Rc::downgrade(&picker));
    });
    b.keep(picker);
    Ok(spots)
}

/// The card of `found` (none: no theme), the `i`th.
fn card(
    b: &mut Builder,
    grid: NodeId,
    i: usize,
    found: Option<&Found>,
    glass: vanta_ui::glass::Kind,
) -> Result<Card> {
    let cx = Rc::clone(b.cx());
    let (name, about) = match found {
        Some(f) => (theme::name_of(&f.theme).to_owned(), tr(about(f))),
        None => (tr("None").to_owned(), tr(CAPTION_NONE)),
    };
    let tile = Tile::new(&cx, b.tree(), &name, space::SCALE[2])?.describe(about);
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
    let stage = PreviewStage::new(&cx, b.tree(), &name)?.nested()?;
    b.tree().append(tile.content(), stage.node());
    let id = found.map(|f| f.theme.id.clone());
    let kept = match &id {
        Some(id) => Still::kept(id, STILL_CARD).map(Some),
        None => {
            // Its own glass, over a game.
            stage.paint(super::game_frame::paint)?;
            Some(None)
        }
    };
    let face = Rc::new(Face {
        cx: Rc::clone(&cx),
        stage: stage.clone(),
        glass,
        still: RefCell::new(kept),
        sample: RefCell::default(),
    });
    // The stage keeps this: it must not keep the stage.
    let weak = Rc::downgrade(&face);
    stage.on_size(move |_| {
        if let Some(Err(e)) = weak.upgrade().map(|f| f.draw()) {
            log(&e);
        }
    });
    b.still(stage);
    for (text, style, colour) in [
        (name.as_str(), Style::BODY_STRONG, TEXT_PRIMARY),
        (about, Style::CAPTION, TEXT_SECONDARY),
    ] {
        let label = Label::new(&cx, b.tree(), text, style, colour).unread();
        b.tree().append(tile.content(), label.node());
        b.still(label);
    }
    tile.on_invoke({
        let id = id.clone();
        move || save(|t| t.current.clone_from(&id))
    });
    Ok(Card { id, tile, face })
}

impl Shown {
    /// Reads the stills of the cards that have none yet, on a thread.
    fn read_stills(&self, found: Vec<Found>) {
        let wanted: Vec<(usize, Found)> = found
            .into_iter()
            .enumerate()
            .map(|(i, f)| (i + 1, f))
            .filter(|(i, _)| {
                self.cards
                    .get(*i)
                    .is_some_and(|c| c.face.still.borrow().is_none())
            })
            .collect();
        let poster = self.ui.upgrade().and_then(|ui| ui.poster().ok());
        let (Some(poster), false) = (poster, wanted.is_empty()) else {
            return;
        };
        let number = self.number;
        let started = std::thread::Builder::new()
            .name("theme-cards".into())
            .spawn(move || {
                for (i, f) in wanted {
                    let pixels = theme::still_pixels(&f, STILL_CARD);
                    if !poster.post_quiet(move || still_read(number, i, f, pixels)) {
                        return;
                    }
                }
            });
        if let Err(e) = started {
            log(&e);
        }
    }
}

/// The still of `found`, card `i` of picker `number`, was read.
fn still_read(number: u64, i: usize, found: Found, pixels: std::result::Result<Pixels, String>) {
    let Some(p) = shown().into_iter().find(|s| s.number == number) else {
        return;
    };
    let Some(ui) = p.ui.upgrade() else {
        return;
    };
    let still = match pixels {
        Ok(pixels) => Still::new(&ui, found, pixels, STILL_CARD).map(Some),
        Err(e) => {
            log(&format!("{}: {e}", found.theme.id));
            Ok(None)
        }
    };
    if let Err(e) = still.and_then(|still| p.read(i, still)) {
        log(&e);
    }
}

/// Runs `f` once what runs now is done.
fn later(page: &'static str, f: impl FnOnce() + 'static) {
    if let Some(ui) = on(page).and_then(|s| s.ui.upgrade()) {
        if let Err(e) = ui.after(Duration::ZERO, f) {
            log(&e);
        }
    }
}

/// The pages built again: a theme came, went or changed.
fn built_again() {
    if let Some(window) = super::App::running().and_then(|a| a.settings()) {
        for page in PAGES {
            window.again(page);
        }
    }
}

/// Says `line` in a toast on `page`.
fn say(page: &str, line: &str, tone: Tone) {
    if let Some(s) = on(page) {
        let icon = if tone == Tone::Ok {
            Icon::CircleCheck
        } else {
            Icon::CircleExclamationPoint
        };
        s.toaster
            .push(Message::new(icon, tr("Themes"), line.to_owned()).tone(tone));
    }
}

/// Runs `work` on a thread of its own, then `then` on `page`'s UI thread
/// with what it came to; false when it cannot be begun.
fn on_thread<T: Send + 'static>(
    page: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + Send + 'static,
) -> bool {
    let Some(poster) = on(page)
        .and_then(|s| s.ui.upgrade())
        .and_then(|ui| ui.poster().ok())
    else {
        return false;
    };
    let started = std::thread::Builder::new()
        .name("theme-file".into())
        .spawn(move || {
            let came = work();
            poster.post(move || then(came));
        });
    if let Err(e) = &started {
        log(e);
    }
    started.is_ok()
}

// ------------------------------------------------------- adding a theme

/// The button that adds a theme: asks for a file, or stops the one being
/// read.
fn add_or_stop(page: &'static str) {
    let stopped = READING.with(|r| {
        r.borrow().as_ref().is_some_and(|r| {
            r.stop.store(true, Ordering::Relaxed);
            true
        })
    });
    if stopped {
        return;
    }
    let owner = Owner::clicked();
    on_thread(
        page,
        move || {
            file_dialog::over(owner, |d: FileDialog| {
                let all: Vec<&str> = theme_media::PICTURES
                    .into_iter()
                    .chain(theme_media::videos())
                    .chain([EXTENSION])
                    .collect();
                d.set_title(tr("Add a theme"))
                    .add_filter(file_dialog::kind(tr("Pictures, videos and themes")), &all)
                    .pick_file()
            })
        },
        move |path| {
            if let Some(path) = path {
                add(page, &path);
            }
        },
    );
}

/// Makes a theme of the picture or video in `path`, or takes the themes
/// of a theme file, for `page`'s picker.
pub fn add(page: &'static str, path: &Path) {
    let path = path.to_owned();
    let is_theme = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
    if is_theme {
        on_thread(
            page,
            move || theme::import(&path),
            move |came| imported(page, came),
        );
        return;
    }
    if reading() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    READING.with(|r| {
        *r.borrow_mut() = Some(Reading {
            stop: Arc::clone(&stop),
            far: 0,
        });
    });
    shown_again();
    let poster = on(page)
        .and_then(|s| s.ui.upgrade())
        .and_then(|ui| ui.poster().ok());
    let begun = on_thread(
        page,
        move || {
            let mut said = 0;
            theme_media::read(&path, &mut |far| {
                let far = (far * 100.0) as u32;
                if far > said {
                    said = far;
                    if let Some(p) = &poster {
                        p.post_quiet(move || so_far(far));
                    }
                }
                !stop.load(Ordering::Relaxed)
            })
        },
        move |came| was_read(page, came),
    );
    if !begun {
        READING.with(|r| r.borrow_mut().take());
        shown_again();
    }
}

/// The file being read is `far` hundredths read.
fn so_far(far: u32) {
    let still = READING.with(|r| {
        r.borrow_mut().as_mut().is_some_and(|r| {
            r.far = far;
            true
        })
    });
    if still {
        for p in shown() {
            if let Err(e) = p.show_reading() {
                log(&e);
            }
        }
    }
}

/// A picture or a video was read: it is framed before it is saved.
fn was_read(page: &'static str, came: std::result::Result<Made, Fault>) {
    READING.with(|r| r.borrow_mut().take());
    shown_again();
    match came {
        Ok(made) => {
            let id = made.theme.id.clone();
            if theme::find(&id).is_some() {
                save(|t| t.current = Some(id));
                say(
                    page,
                    tr("You have this theme already. It is on now."),
                    Tone::Ok,
                );
            } else {
                theme_crop::open(page, Draft::made(made));
            }
        }
        Err(Fault::Stopped) => {}
        Err(Fault::TooLarge) => say(
            page,
            &trf(
                "A theme's video can be {} MB at most.",
                &[&(theme_media::VIDEO_MAX >> 20)],
            ),
            Tone::Warn,
        ),
        Err(Fault::Unread) => say(
            page,
            tr("Windows can't open that file as a picture or a video."),
            Tone::Warn,
        ),
    }
}

/// A theme file was read.
fn imported(page: &'static str, came: std::result::Result<Vec<String>, Refused>) {
    match came {
        Ok(ids) => {
            save(|t| t.current = ids.first().cloned());
            built_again();
            say(page, tr("Theme added. It is on now."), Tone::Ok);
        }
        Err(Refused::Known(id)) => {
            save(|t| t.current = Some(id));
            say(
                page,
                tr("You have this theme already. It is on now."),
                Tone::Ok,
            );
        }
        Err(Refused::Unread(e)) => {
            log(&e);
            say(
                page,
                tr("That file isn't a theme VANTA can read."),
                Tone::Warn,
            );
        }
    }
}

/// The editor's theme was saved (or not): it is worn, and the pages show
/// it.
pub(super) fn was_saved(
    page: &'static str,
    id: &str,
    new: bool,
    came: std::result::Result<(), String>,
) {
    if let Err(e) = came {
        log(&e);
        say(page, tr("The theme couldn't be saved."), Tone::Warn);
        return;
    }
    if let Some(ui) = on(page).and_then(|s| s.ui.upgrade()) {
        if let Err(e) = theme::changed(&ui, id) {
            log(&e);
        }
    }
    save(|t| t.current = Some(id.to_owned()));
    built_again();
    let line = if new {
        "Theme added. It is on now."
    } else {
        "Theme saved."
    };
    say(page, tr(line), Tone::Ok);
}

/// Runs `work` for the editor on `page` (see [`on_thread`]).
pub(super) fn work<T: Send + 'static>(
    page: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) + Send + 'static,
) {
    on_thread(page, work, then);
}

// ------------------------------------------------------ the user's themes

/// Opens the editor for the theme worn, one of the user's.
fn edit_worn(page: &'static str) {
    let Some(found) = saved()
        .themes
        .current
        .and_then(|id| theme::find(&id))
        .filter(|f| !f.own)
    else {
        return;
    };
    on_thread(
        page,
        move || {
            let pixels = theme::still_pixels(&found, theme_crop::PICTURE);
            (found, pixels)
        },
        move |(found, pixels)| match pixels {
            Ok(pixels) => theme_crop::open(page, Draft::kept(found.theme, pixels)),
            Err(e) => {
                log(&e);
                say(page, tr("That theme's file can't be read."), Tone::Warn);
            }
        },
    );
}

/// `name` as a file's: what Windows does not take in one is a dash.
fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    format!(
        "{}.{EXTENSION}",
        if name.is_empty() { "theme" } else { name }
    )
}

/// Asks where to save the theme worn.
fn ask_export(page: &'static str) {
    let Some(found) = saved().themes.current.and_then(|id| theme::find(&id)) else {
        return;
    };
    let owner = Owner::clicked();
    let file = file_name(theme::name_of(&found.theme));
    let id = found.theme.id;
    on_thread(
        page,
        move || {
            let path: PathBuf = file_dialog::over(owner, |d: FileDialog| {
                d.set_title(tr("Export this theme"))
                    .add_filter(file_dialog::kind(tr("VANTA theme")), &[EXTENSION])
                    .set_file_name(&file)
                    .save_file()
            })?;
            Some(theme::export(&id, &path))
        },
        move |came| match came {
            None => {}
            Some(Ok(())) => say(page, tr("Theme saved to a file."), Tone::Ok),
            Some(Err(e)) => {
                log(&e);
                say(page, tr("The file couldn't be written."), Tone::Warn);
            }
        },
    );
}

/// Takes the theme worn off the list, if the user added it, offering to
/// undo it.
fn remove_worn(page: &'static str) {
    let Some(id) = saved().themes.current.filter(|id| is_users(id)) else {
        return;
    };
    let name = theme::find(&id)
        .map(|f| theme::name_of(&f.theme).to_owned())
        .unwrap_or_default();
    // The surfaces let go of it first: its video may be playing.
    save(|t| t.current = None);
    let removed = match theme::remove(&id) {
        Ok(removed) => removed,
        Err(e) => {
            log(&e);
            save(|t| t.current = Some(id));
            say(page, tr("The theme couldn't be removed."), Tone::Warn);
            return;
        }
    };
    built_again();
    let Some(s) = on(page) else {
        return;
    };
    let message = Message::new(
        Icon::CircleCheck,
        tr("Theme removed"),
        trf("{} is off the list.", &[&name]),
    )
    .tone(Tone::Ok)
    .action(tr("Undo"))
    .lasts(UNDO_FOR);
    let toast = s.toaster.push(message);
    *s.undo.borrow_mut() = Some((toast, Undo { id, removed }));
}

/// What `toast` offers to put back, taken from it.
fn offered(page: &str, toast: u64) -> Option<Undo> {
    let s = on(page)?;
    let mut undo = s.undo.borrow_mut();
    match &*undo {
        Some((shown, _)) if *shown == toast => undo.take().map(|u| u.1),
        _ => None,
    }
}

/// Puts the theme removed back.
fn put_back(page: &'static str, undo: Undo) {
    if let Err(e) = undo.removed.put_back() {
        log(&e);
        say(page, tr("The theme couldn't be put back."), Tone::Warn);
        return;
    }
    save(|t| t.current = Some(undo.id));
    built_again();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_themes_name_makes_a_file_windows_takes() {
        assert_eq!(file_name("My desk"), "My desk.vantatheme");
        assert_eq!(file_name("a/b: \"c\"?"), "a-b- -c--.vantatheme");
        assert_eq!(file_name("مكتبي"), "مكتبي.vantatheme");
        assert_eq!(file_name(" .. "), "theme.vantatheme");
    }
}
