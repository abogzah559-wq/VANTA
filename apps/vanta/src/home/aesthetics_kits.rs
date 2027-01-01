//! The Aesthetics page's Kits section (`04` S7, [`super::kits`]): a card
//! for each kit of the user's, two to a row (a line that says how to have
//! one, while there is none), each with the desktop that kit makes,
//! drawn live by the desktop preview's own painters
//! ([`Preview::card`]), a light following the pointer over it. Pressing
//! one puts the kit on, the desktop's surfaces fading from the old look to
//! the new ([`super::fade`]); a toast offers to undo it for ten seconds.
//! The kit worn is chosen. Under the cards, a kit is taken from a
//! `.vantakit` file, what is on saved as one, and one taken from a file
//! removed.
//!
//! What a card does runs after its press is handled: a kit with an accent
//! of its own builds the page again ([`super::App::set_accent`]).

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vanta_core::kit::{Kit, Refused, Worn};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Grid, GridCell, Kind, Props, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, ACCENT_DEFAULT, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::{Message, Toaster};
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::bar_preview::Preview;
use super::kits::{self, NotAdded};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{arabic, tr, trf};

/// How long the toast offers to undo a kit (`04` S7).
pub const UNDO_FOR: Duration = Duration::from_secs(10);

/// What importing does.
const IMPORT_CAPTION: &str = "Adds a kit from a .vantakit file, up to six.";

/// What the section says while there is no kit.
const NONE_YET: &str = "No kits yet. Export saves your look as one, and Import adds it here.";

/// What exporting does.
const EXPORT_CAPTION: &str = "Saves what is on now as a kit in a .vantakit file.";

/// What removing does.
const REMOVE_CAPTION: &str = "Takes the kit you wear off the list. Your look stays.";

/// The section as built; it lasts as long as its window.
struct Shown {
    ui: std::rc::Weak<vanta_ui::Ui>,
    kits: Vec<Kit>,
    tiles: Vec<Tile>,
    toaster: Toaster,
    remove: Button,
    /// The toast whose Undo puts back what the last kit changed.
    undo: RefCell<Option<(u64, Worn)>>,
}

thread_local! {
    /// The section while it shows (its view keeps it).
    static SHOWN: RefCell<std::rc::Weak<Shown>> = RefCell::default();
}

/// The settings as saved.
fn saved() -> vanta_core::settings::Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// The section's kits (tests).
pub fn shown_kits() -> Vec<Kit> {
    shown().map(|s| s.kits.clone()).unwrap_or_default()
}

/// The section's cards (tests).
pub fn tiles() -> Vec<Tile> {
    shown().map(|s| s.tiles.clone()).unwrap_or_default()
}

/// The toast offering to undo the last kit, if one shows (tests).
pub fn undo_toast() -> Option<u64> {
    shown().and_then(|s| s.undo.borrow().as_ref().map(|u| u.0))
}

/// The section's toasts (tests).
pub fn toaster() -> Option<Toaster> {
    shown().map(|s| s.toaster.clone())
}

/// Builds the section into the page's groups.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Kits"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);

    let grid = b.tree().add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); 2]).gaps(space::CARD_GAP, space::CARD_GAP)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    let s = saved();
    let kits = kits::all();
    let worn = kits.iter().position(|k| k.worn(&s));
    if kits.is_empty() {
        let none = Label::new(&cx, b.tree(), tr(NONE_YET), Style::BODY, TEXT_SECONDARY);
        b.tree().append(grid, none.node());
        let props = b.tree().props(none.node());
        b.tree().set_props(
            none.node(),
            Props {
                cell: GridCell {
                    column_span: 2,
                    ..GridCell::at(0, 0)
                },
                ..props
            },
        );
        b.still(none);
    }
    let mut tiles = Vec::new();
    let mut previews = Vec::new();
    for (i, k) in kits.iter().enumerate() {
        let (name, about) = (&k.name, &k.about);
        let tile = Tile::new(&cx, b.tree(), name, space::SCALE[2])?.describe(about);
        let props = b.tree().props(tile.node());
        b.tree().set_props(
            tile.node(),
            Props {
                cell: GridCell::at(i / 2, i % 2),
                align: Some((Align::Stretch, Align::Stretch)),
                ..props
            },
        );
        b.tree().append(grid, tile.node());
        // Shown before what it holds, which goes in it.
        b.live(tile.clone());
        // The card's desktop in the kit's accent, VANTA's violet without.
        let accent = k
            .accent
            .map_or(ACCENT_DEFAULT, |c| super::bar_parts::colour(c, 1.0));
        let kit_cx = Context::tinted(&cx.ui, cx.theme, cx.direction, cx.scale, accent)?;
        let stage = PreviewStage::new(&kit_cx, b.tree(), name)?.nested()?;
        b.tree().append(tile.content(), stage.node());
        previews.push(Preview::card(&kit_cx, &stage, k.put_on(&s))?);
        b.still(stage);
        let label = Label::new(&cx, b.tree(), name, Style::BODY_STRONG, TEXT_PRIMARY);
        b.tree().append(tile.content(), label.node());
        b.still(label);
        if !about.is_empty() {
            let line = Label::new(&cx, b.tree(), about, Style::CAPTION, TEXT_SECONDARY);
            b.tree().append(tile.content(), line.node());
            b.still(line);
        }
        tile.set_chosen(worn == Some(i))?;
        tile.on_invoke(move || later(move || put_on(i)));
        tiles.push(tile);
    }
    b.keep(Rc::new(previews));

    // The kits' files.
    let import =
        Button::new(&cx, b.tree(), tr("Import…"), Variant::Secondary)?.describe(tr(IMPORT_CAPTION));
    import.on_invoke(ask_import);
    let export =
        Button::new(&cx, b.tree(), tr("Export…"), Variant::Secondary)?.describe(tr(EXPORT_CAPTION));
    export.on_invoke(ask_export);
    let remove =
        Button::new(&cx, b.tree(), tr("Remove"), Variant::Secondary)?.describe(tr(REMOVE_CAPTION));
    remove.set_enabled(worn.is_some())?;
    remove.on_invoke(|| later(remove_worn));
    let mut rows = Vec::new();
    let mut spots = vec![("Kits", grid, grid)];
    for (name, caption, button) in [
        ("Import a kit", IMPORT_CAPTION, &import),
        ("Export a kit", EXPORT_CAPTION, &export),
        ("Remove this kit", REMOVE_CAPTION, &remove),
    ] {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(name),
            Some(tr(caption)),
            Trailing::Control(button.node()),
        )?;
        spots.push((name, row.node(), button.node()));
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("Kit files"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    b.live(import);
    b.live(export);
    b.live(remove.clone());
    for (name, row, control) in spots {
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

    let layer = b.layer().clone();
    let toaster = Toaster::new(&cx, &layer, b.tree())?;
    toaster.on_action(|id| {
        let worn = shown().and_then(|s| {
            let mut undo = s.undo.borrow_mut();
            match &*undo {
                Some((shown, _)) if *shown == id => undo.take().map(|u| u.1),
                _ => None,
            }
        });
        if let Some(worn) = worn {
            later(move || {
                if let Some(ui) = ui() {
                    kits::put_back(&ui, &worn);
                }
                chosen_again();
            });
        }
    });
    b.floating(toaster.clone());
    let section = Rc::new(Shown {
        ui: Rc::downgrade(&cx.ui),
        kits,
        tiles,
        toaster,
        remove,
        undo: RefCell::default(),
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&section));
    b.keep(section);
    Ok(())
}

/// The section, while its window lasts.
fn shown() -> Option<Rc<Shown>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// The section's UI.
fn ui() -> Option<Rc<vanta_ui::Ui>> {
    shown().and_then(|s| s.ui.upgrade())
}

/// Runs `f` once what runs now is done.
fn later(f: impl FnOnce() + 'static) {
    let Some(ui) = ui() else {
        return;
    };
    if let Err(e) = ui.after(Duration::ZERO, f) {
        crate::log::error("kits", &e);
    }
}

/// Puts the section's kit `i` on, offering to undo it.
fn put_on(i: usize) {
    let Some(k) = shown().and_then(|s| s.kits.get(i).cloned()) else {
        return;
    };
    let Some(ui) = ui() else {
        return;
    };
    let worn = kits::put_on(&ui, &k);
    chosen_again();
    let Some(worn) = worn else {
        return;
    };
    // Most of a kit is the bar's: with the bar off it would seem to have
    // done nothing.
    let says = if super::bar::on() {
        trf("{} is on.", &[&k.name])
    } else {
        trf(
            "{} is on. Its taskbar, clock and weather show once the VANTA bar is on.",
            &[&k.name],
        )
    };
    let message = Message::new(Icon::CircleCheck, tr("Kit applied"), says)
        .tone(Tone::Ok)
        .action(tr("Undo"))
        .lasts(UNDO_FOR);
    if let Some(s) = shown() {
        // The last kit's Undo goes with its toast.
        let old = s.undo.borrow_mut().take();
        if let Some((old, _)) = old {
            let _ = s.toaster.dismiss(old);
        }
        let id = s.toaster.push(message);
        *s.undo.borrow_mut() = Some((id, worn));
    }
}

/// The cards and the Remove button follow the kit worn now: after a kit's
/// own doings, and after a change by hand of anything a kit has.
pub fn chosen_again() {
    let Some(shown) = shown() else {
        return;
    };
    let s = saved();
    let worn = shown.kits.iter().position(|k| k.worn(&s));
    for (i, tile) in shown.tiles.iter().enumerate() {
        if let Err(e) = tile.set_chosen(worn == Some(i)) {
            crate::log::error("kits", &e);
        }
    }
    if let Err(e) = shown.remove.set_enabled(worn.is_some()) {
        crate::log::error("kits", &e);
    }
}

/// Says `line` in a toast.
fn say(line: &str, tone: Tone) {
    if let Some(s) = shown() {
        let icon = if tone == Tone::Ok {
            Icon::CircleCheck
        } else {
            Icon::CircleExclamationPoint
        };
        s.toaster
            .push(Message::new(icon, tr("Kits"), line.to_owned()).tone(tone));
    }
}

/// The page built again: a kit added or taken away shows.
fn built_again() {
    if let Some(app) = super::App::running() {
        if let Err(e) = app.rebuild() {
            crate::log::error("kits", &e);
        }
    }
}

/// Takes the kit worn off the list.
fn remove_worn() {
    let s = saved();
    if let Some(k) = kits::all().iter().find(|k| k.worn(&s)) {
        if kits::remove(&k.id) {
            built_again();
        }
    }
}

/// Runs `pick` (a dialog: it waits until closed) on a thread of its own,
/// then `then` on the UI thread with what was chosen.
fn on_dialog(pick: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static, then: fn(PathBuf)) {
    let Some(poster) = ui().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("kit-file".into())
        .spawn(move || {
            let ask = |d: FileDialog| {
                pick(d.add_filter(file_dialog::kind(tr("VANTA kit")), &["vantakit"]))
            };
            if let Some(path) = file_dialog::over(owner, ask) {
                poster.post(move || then(path));
            }
        });
    if let Err(e) = started {
        crate::log::error("kits", &e);
    }
}

/// Asks for a kit file to add.
fn ask_import() {
    on_dialog(|d| d.set_title(tr("Import a kit")).pick_file(), imported);
}

/// Adds the kit in `path`.
fn imported(path: PathBuf) {
    match kits::import(&path) {
        Ok(_) => {
            built_again();
            say(tr("Kit added. Click it to put it on."), Tone::Ok);
        }
        Err(NotAdded::Full) => say(
            tr("You have six kits. Remove one to add another."),
            Tone::Warn,
        ),
        Err(NotAdded::Refused(Refused::Older)) => say(
            tr("That kit is from an older VANTA and can't be read."),
            Tone::Warn,
        ),
        Err(NotAdded::Refused(Refused::Newer)) => say(
            tr("That kit is from a newer VANTA. Update VANTA to use it."),
            Tone::Warn,
        ),
        Err(_) => say(tr("That file isn't a kit you don't have yet."), Tone::Warn),
    }
}

/// Asks where to save what is on now as a kit.
fn ask_export() {
    let file = format!("{}.vantakit", tr("My kit"));
    on_dialog(
        move |d| {
            d.set_title(tr("Export a kit"))
                .set_file_name(&file)
                .save_file()
        },
        exported,
    );
}

/// Saves what is on now as a kit in `path`, named as the file.
fn exported(path: PathBuf) {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| tr("My kit").to_owned());
    match kits::export(&name, &path) {
        Ok(()) => say(tr("Kit saved to a file."), Tone::Ok),
        Err(e) => {
            crate::log::error("kits", &e);
            say(tr("The file couldn't be written."), Tone::Warn);
        }
    }
}
